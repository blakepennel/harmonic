import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { PluginInfo, SettingField } from '../src/types';
import { flush, info, installHost, renderSettings, resetDom, userClick, type HostModule } from './helpers';

let host: HostModule;
let settings: typeof import('../src/settings');
let requests: Record<string, any>[];

const FIELDS: SettingField[] = [
  { key: 'provider', type: 'select', label: 'Where to transcribe', section: 'Speech', default: 'local', options: [['local', 'On this computer'], ['api', 'Online service', { network: 'api' }]] },
  { key: 'model', type: 'select', label: 'Speech model', section: 'Speech', default: 'small', options: [['tiny', 'Tiny'], ['small', 'Small']], visible_if: { provider: 'local' } },
  { key: 'api_url', type: 'text', label: 'Service address', section: 'Speech', default: '', placeholder: 'https://…', visible_if: { provider: 'api' } },
  { key: 'api_key', type: 'secret', label: 'API key', section: 'Speech', placeholder: 'sk-…', visible_if: { provider: ['api', 'other'] } },
  { key: 'beam', type: 'segmented', label: 'Decoding', section: 'Performance', default: 5, options: [[5, 'Accurate'], [1, 'Fast']] },
  { key: 'threads', type: 'number', label: 'CPU threads', section: 'Performance', default: 0, min: 0, max: 64 },
  { key: 'remember', type: 'toggle', label: 'Remember transcripts', section: 'Privacy', default: true },
  { key: 'clear', type: 'action', label: 'Clear saved transcripts', section: 'Privacy', method: 'clear_cache', button: 'Clear', confirm: 'Delete them?' },
  { key: 'loose', type: 'toggle', label: 'Unsectioned' },
];

function transcribe(over: Partial<PluginInfo> = {}): PluginInfo {
  return info(
    'transcribe',
    { settings: { provider: 'local', model: 'small', api_url: '', beam: 5, threads: 0, remember: true, loose: false }, endpoints: { api: { host: null } }, ...over },
    {
      name: 'Voice Message Transcription',
      version: '0.2.0',
      license: 'AGPL-3.0-only',
      authors: ['Blake Pennel'],
      backend: {},
      settings: FIELDS,
      permissions: {
        messages: ['read'],
        attachments: ['audio'],
        storage: true,
        downloads: ['https://huggingface.co/csukuangfj/', 'https://github.com/k2-fsa/'],
        network: { endpoints: [{ id: 'api', purpose: 'transcribe voice messages online', data: ['the audio', 'your API key'], url_setting: 'api_url' }] },
      },
    },
  );
}

/** A fake host that applies changes the way the real one does and returns fresh plugin info. */
function realisticHost() {
  return installHost(host, req => {
    const p = host.plugins.get(req.plugin);
    switch (req.op) {
      case 'settings.set': {
        const s = { ...p!.settings, [req.key]: req.value };
        const endpoints = req.key === 'api_url' ? { api: { host: req.value ? new URL(req.value).hostname : null } } : p!.endpoints;
        return { ...p, settings: s, endpoints };
      }
      case 'secrets.set':
        return { ...p, secrets_set: req.value ? [req.key] : [] };
      case 'plugin.enable':
        return { ...p, enabled: req.enabled };
      case 'consent.grant':
        return { ...p, consents: [...p!.consents, { plugin: p!.id, endpoint: req.endpoint, host: req.host, granted_at: '' }] };
      case 'consent.revoke':
        return { ...p, consents: p!.consents.filter(c => !(c.endpoint === req.endpoint && c.host === req.host)) };
      case 'backend.call':
        return 'Cleared';
      case 'host.set':
        return null;
    }
    throw new Error(`unexpected ${req.op}`);
  });
}

beforeEach(async () => {
  resetDom();
  vi.resetModules();
  host = await import('../src/host');
  settings = await import('../src/settings');
  Object.assign(host.host, { version: '0.1.0', platform: 'windows', relaunch_after_update: true });
  requests = realisticHost();
});

const page = () => document.querySelector('.hm-page') as HTMLElement | null;
const title = () => page()?.querySelector('h1')?.textContent;
const rowNamed = (label: string) =>
  [...document.querySelectorAll<HTMLElement>('.hm-page [role=listitem]')].find(r => r.querySelector('.axo-item-label-inner')?.textContent === label);
const sectionTitles = () => [...document.querySelectorAll('.hm-page section h2')].map(h => h.textContent);
const navButton = () => document.querySelector<HTMLButtonElement>('.Preferences__scroll-area > [data-harmonic]');

function openPlugin(p: PluginInfo = transcribe()) {
  host.updatePlugin(p);
  renderSettings();
  settings.open({ view: 'plugin', id: p.id });
}

async function choose(label: string, value: string) {
  rowNamed(label)!.querySelector<HTMLElement>('[role=combobox]')!.click();
  document.querySelector<HTMLElement>(`.hm-menu [data-value="${value}"]`)!.click();
  await flush();
}

describe('the Plugins entry in Signal Settings', () => {
  it('is added after Signal’s own pages, once', () => {
    const { nav } = renderSettings(['General', 'Backups']);
    settings.tick();
    settings.tick();
    const buttons = [...nav.children];
    expect(buttons.map(b => b.textContent)).toEqual(['General', 'Backups', 'Plugins']);
    expect(navButton()!.className).toBe('signal-page-button'); // cloned, so it styles like Signal's
    expect(navButton()!.querySelector('svg')).not.toBeNull();
  });

  it('comes back if Signal re-renders the list', () => {
    const { nav } = renderSettings();
    settings.tick();
    navButton()!.remove();
    settings.tick();
    expect(nav.querySelectorAll('[data-harmonic]')).toHaveLength(1);
  });

  it('does nothing outside Settings', () => {
    settings.tick();
    expect(navButton()).toBeNull();
  });

  it('opens the Plugins page in Settings’ pane, marked as current', () => {
    host.updatePlugin(transcribe());
    const { prefs, pane } = renderSettings();
    settings.tick();
    navButton()!.click();
    expect(page()!.parentElement).toBe(pane);
    expect(title()).toBe('Plugins');
    expect(navButton()!.getAttribute('aria-current')).toBe('page');
    expect(prefs.classList.contains('hm-active')).toBe(true);
  });

  it('closes when the user picks one of Signal’s own pages', () => {
    const { prefs, nav } = renderSettings();
    settings.tick();
    navButton()!.click();
    (nav.firstElementChild as HTMLElement).click();
    expect(page()).toBeNull();
    expect(prefs.classList.contains('hm-active')).toBe(false);
    expect(navButton()!.hasAttribute('aria-current')).toBe(false);
  });

  it('forgets the page if Signal replaces the pane', () => {
    const { prefs } = renderSettings();
    settings.tick();
    navButton()!.click();
    prefs.remove();
    settings.tick();
    renderSettings();
    settings.tick();
    expect(page()).toBeNull();
  });

  it('opening a plugin from outside Settings switches to Settings first', () => {
    host.updatePlugin(transcribe());
    const tab = document.createElement('button');
    tab.dataset.testid = 'NavTabsItem--Settings';
    tab.addEventListener('click', () => renderSettings());
    document.body.append(tab);
    settings.open({ view: 'plugin', id: 'transcribe' });
    expect(page()).toBeNull();
    settings.tick(); // Signal has drawn Settings
    expect(title()).toBe('Voice Message Transcription');
  });

  it('remove() takes everything away', () => {
    renderSettings();
    settings.tick();
    navButton()!.click();
    settings.remove();
    expect(page()).toBeNull();
    expect(navButton()).toBeNull();
  });
});

describe('the plugin list', () => {
  it('lists plugins, marks ones that are off, and opens one', () => {
    host.updatePlugin(transcribe());
    host.updatePlugin(info('games', { enabled: false }, { name: 'Games' }));
    renderSettings();
    settings.open({ view: 'list' });
    expect(rowNamed('Games')!.textContent).toContain('Off');
    expect(rowNamed('Voice Message Transcription')!.textContent).not.toContain('Off');
    rowNamed('Voice Message Transcription')!.querySelector<HTMLElement>('.hm-row-button')!.click();
    expect(title()).toBe('Voice Message Transcription');
    page()!.querySelector<HTMLElement>('.hm-back')!.click();
    expect(title()).toBe('Plugins');
  });

  it('says so when nothing is installed', () => {
    renderSettings();
    settings.open({ view: 'list' });
    expect(rowNamed('No plugins installed')).toBeDefined();
  });

  it('shows and saves Harmonic’s own settings', async () => {
    renderSettings();
    settings.open({ view: 'list' });
    expect(rowNamed('Version')!.textContent).toContain('0.1.0 · windows');
    rowNamed('Reconnect after Signal updates')!.querySelector<HTMLElement>('[role=switch]')!.click();
    await flush();
    expect(requests.at(-1)).toMatchObject({ op: 'host.set', key: 'relaunch_after_update', value: false });
    expect(host.host.relaunch_after_update).toBe(false);
  });
});

describe('a plugin’s page', () => {
  it('groups settings into sections in manifest order, then online services, permissions and about', () => {
    openPlugin();
    expect(sectionTitles()).toEqual(['Speech', 'Performance', 'Privacy', 'Settings', 'Online services', 'Permissions', 'About']);
  });

  it('shows only settings whose visible_if matches', () => {
    openPlugin();
    expect(rowNamed('Speech model')).toBeDefined();
    expect(rowNamed('Service address')).toBeUndefined();
    expect(rowNamed('API key')).toBeUndefined();
  });

  it('re-renders when settings change, revealing dependent fields', async () => {
    openPlugin(transcribe({ endpoints: { api: { host: null } } }));
    await choose('Where to transcribe', 'api');
    expect(requests.at(-1)).toMatchObject({ op: 'settings.set', key: 'provider', value: 'api' });
    expect(rowNamed('Speech model')).toBeUndefined();
    expect(rowNamed('Service address')).toBeDefined();
    expect(rowNamed('API key')).toBeDefined(); // array form of visible_if
  });

  it('turning the plugin off and on', async () => {
    openPlugin();
    rowNamed('Use Voice Message Transcription')!.querySelector<HTMLElement>('[role=switch]')!.click();
    await flush();
    expect(requests.at(-1)).toMatchObject({ op: 'plugin.enable', plugin: 'transcribe', enabled: false });
    expect(host.plugins.get('transcribe')!.enabled).toBe(false);
  });

  it('toggles save booleans', async () => {
    openPlugin();
    rowNamed('Remember transcripts')!.querySelector<HTMLElement>('[role=switch]')!.click();
    await flush();
    expect(requests.at(-1)).toMatchObject({ op: 'settings.set', key: 'remember', value: false });
  });

  it('options keep their JSON type', async () => {
    openPlugin();
    expect(rowNamed('Decoding')!.textContent).toContain('Accurate');
    await choose('Decoding', '1');
    expect(requests.at(-1)).toMatchObject({ key: 'beam', value: 1 });
  });

  it('numbers are clamped to their range', async () => {
    openPlugin();
    const n = rowNamed('CPU threads')!.querySelector('input')!;
    n.value = '500';
    n.dispatchEvent(new Event('change'));
    expect(n.value).toBe('64');
    expect(requests.at(-1)).toMatchObject({ key: 'threads', value: 64 });
    n.value = '-3';
    n.dispatchEvent(new Event('change'));
    expect(requests.at(-1)).toMatchObject({ key: 'threads', value: 0 });
    n.value = 'abc';
    n.dispatchEvent(new Event('change'));
    expect(requests.at(-1)).toMatchObject({ key: 'threads', value: 0 });
  });

  it('text is trimmed', async () => {
    openPlugin(transcribe({ settings: { ...transcribe().settings, provider: 'api' } }));
    const t = rowNamed('Service address')!.querySelector('input')!;
    expect(t.placeholder).toBe('https://…');
    t.value = '  https://api.example.com/v1  ';
    t.dispatchEvent(new Event('change'));
    expect(requests.at(-1)).toMatchObject({ key: 'api_url', value: 'https://api.example.com/v1' });
  });

  it('settings that fail to save are reverted in the UI', async () => {
    installHost(host, () => {
      throw new Error('read-only disk');
    });
    openPlugin();
    await choose('Decoding', '1');
    expect(rowNamed('Decoding')!.textContent).toContain('Accurate');
  });
});

describe('secrets', () => {
  const withKey = (saved: boolean) =>
    transcribe({ settings: { ...transcribe().settings, provider: 'api' }, secrets_set: saved ? ['api_key'] : [] });

  it('are never shown, only whether one is saved', () => {
    openPlugin(withKey(true));
    const input = rowNamed('API key')!.querySelector('input')!;
    expect(input.type).toBe('password');
    expect(input.value).toBe('');
    expect(input.placeholder).toBe('Saved — type to replace');
    expect(input.getAttribute('autocomplete')).toBe('off');
  });

  it('are saved through the host and can be removed', async () => {
    openPlugin(withKey(false));
    expect(rowNamed('API key')!.textContent).not.toContain('Remove');
    const input = rowNamed('API key')!.querySelector('input')!;
    input.value = 'sk-test';
    input.dispatchEvent(new Event('change'));
    await flush();
    expect(requests.at(-1)).toMatchObject({ op: 'secrets.set', key: 'api_key', value: 'sk-test' });
    const remove = [...rowNamed('API key')!.querySelectorAll('button')].find(b => b.textContent === 'Remove')!;
    remove.click();
    await flush();
    expect(requests.at(-1)).toMatchObject({ op: 'secrets.set', key: 'api_key', value: null });
  });

  it('an emptied field does not erase the saved secret', () => {
    openPlugin(withKey(true));
    const input = rowNamed('API key')!.querySelector('input')!;
    input.value = '';
    input.dispatchEvent(new Event('change'));
    expect(requests.filter(r => r.op === 'secrets.set')).toEqual([]);
  });
});

describe('actions', () => {
  it('ask first, then call the backend and show its answer', async () => {
    openPlugin();
    const row = rowNamed('Clear saved transcripts')!;
    row.querySelector<HTMLElement>('.axo-button')!.click();
    await flush();
    const confirm = [...document.querySelectorAll<HTMLElement>('.hm-dialog button')].find(b => b.textContent === 'Clear saved transcripts')!;
    confirm.click();
    await flush();
    expect(requests.at(-1)).toMatchObject({ op: 'backend.call', plugin: 'transcribe', method: 'clear_cache' });
    expect(row.querySelector('[aria-live]')!.textContent).toBe('Cleared');
  });

  it('do nothing if the user cancels', async () => {
    openPlugin();
    rowNamed('Clear saved transcripts')!.querySelector<HTMLElement>('.axo-button')!.click();
    [...document.querySelectorAll<HTMLElement>('.hm-dialog button')].find(b => b.textContent === 'Cancel')!.click();
    await flush();
    expect(requests.filter(r => r.op === 'backend.call')).toEqual([]);
  });

  it('show errors', async () => {
    openPlugin(transcribe({ manifest: { ...transcribe().manifest, settings: [{ key: 'go', type: 'action', label: 'Go', method: 'go' }] } }));
    installHost(host, () => {
      throw new Error('backend crashed');
    });
    rowNamed('Go')!.querySelector<HTMLElement>('.axo-button')!.click();
    await flush();
    expect(rowNamed('Go')!.querySelector('[aria-live]')!.textContent).toBe('backend crashed');
    expect(rowNamed('Go')!.textContent).toContain('Run'); // default button text
  });
});

describe('choosing an online option', () => {
  it('asks for consent first when the destination is known', async () => {
    openPlugin(transcribe({ endpoints: { api: { host: 'api.example.com' } } }));
    await choose('Where to transcribe', 'api');
    expect(document.querySelector('[role=dialog]')).not.toBeNull();
    expect(requests.filter(r => r.op === 'settings.set')).toEqual([]);
    userClick([...document.querySelectorAll('.hm-dialog button')].find(b => b.textContent === 'Allow')!);
    await flush();
    await flush();
    expect(requests.map(r => r.op)).toEqual(['consent.grant', 'settings.set']);
  });

  it('stays local if the user says no', async () => {
    openPlugin(transcribe({ endpoints: { api: { host: 'api.example.com' } } }));
    await choose('Where to transcribe', 'api');
    [...document.querySelectorAll<HTMLElement>('.hm-dialog button')].find(b => b.textContent === 'Don’t allow')!.click();
    await flush();
    expect(requests).toEqual([]);
    expect(rowNamed('Where to transcribe')!.textContent).toContain('On this computer');
  });
});

describe('the online services section', () => {
  const desc = () => rowNamed('Transcribe voice messages online')!.querySelector('.axo-item-description')!.textContent;
  const grant = (h: string) => ({ plugin: 'transcribe', endpoint: 'api', host: h, granted_at: '' });

  it('explains what would be sent, and where', () => {
    openPlugin();
    expect(desc()).toBe('Sends the audio and your API key. No service address is set.');
    openPlugin(transcribe({ endpoints: { api: { host: 'api.example.com' } } }));
    expect(desc()).toBe('Sends the audio and your API key to api.example.com. You’ll be asked first.');
  });

  it('shows grants and revokes them, including ones for an old address', async () => {
    openPlugin(transcribe({ endpoints: { api: { host: 'new.example.com' } }, consents: [grant('new.example.com'), grant('old.example.com')] }));
    expect(desc()).toBe('Allowed to send the audio and your API key to new.example.com.');
    expect(rowNamed('old.example.com')!.textContent).toContain('Allowed earlier');
    rowNamed('old.example.com')!.querySelector<HTMLElement>('.axo-button')!.click();
    await flush();
    expect(requests.at(-1)).toMatchObject({ op: 'consent.revoke', endpoint: 'api', host: 'old.example.com' });
    expect(rowNamed('old.example.com')).toBeUndefined();
    rowNamed('Transcribe voice messages online')!.querySelector<HTMLElement>('.axo-button')!.click();
    await flush();
    expect(requests.at(-1)).toMatchObject({ op: 'consent.revoke', host: 'new.example.com' });
    expect(desc()).toContain('You’ll be asked first');
  });

  it('is absent for plugins that never go online', () => {
    openPlugin(info('offline'));
    expect(sectionTitles()).not.toContain('Online services');
  });
});

describe('permissions and about', () => {
  const rows = (section: string) =>
    [...document.querySelectorAll('.hm-page section')]
      .find(s => s.querySelector('h2')?.textContent === section)!
      .querySelectorAll('.axo-item-label-inner');

  it('lists every permission in plain words', () => {
    openPlugin();
    expect([...rows('Permissions')].map(r => r.textContent)).toEqual([
      'Message details',
      'Audio attachments',
      'Encrypted storage',
      'Model downloads',
      'Online services',
      'Helper program',
    ]);
    expect(rowNamed('Model downloads')!.textContent).toContain('huggingface.co and github.com');
  });

  it('says when a plugin never uses the internet', () => {
    openPlugin(info('offline'));
    expect([...rows('Permissions')].map(r => r.textContent)).toEqual(['No internet']);
  });

  it('shows version, authors and license', () => {
    openPlugin();
    expect(rowNamed('Version')!.textContent).toContain('0.2.0');
    expect(rowNamed('Author')!.textContent).toContain('Blake Pennel');
    expect(rowNamed('License')!.textContent).toContain('AGPL-3.0-only');
    openPlugin(info('two', {}, { authors: ['A', 'B'] }));
    expect(rowNamed('Authors')!.textContent).toContain('A, B');
    expect(rowNamed('License')).toBeUndefined();
  });
});
