import { beforeEach, describe, expect, it, vi } from 'vitest';
import { flush, info, installHost, onlinePlugin, resetDom, userClick, type HostModule } from './helpers';

let host: HostModule;
let consent: typeof import('../src/consent');
let grants: Record<string, any>[];

beforeEach(async () => {
  resetDom();
  vi.resetModules();
  host = await import('../src/host');
  consent = await import('../src/consent');
  grants = [];
  installHost(host, req => {
    if (req.op !== 'consent.grant') throw new Error(`unexpected ${req.op}`);
    grants.push(req);
    const p = host.plugins.get(req.plugin)!;
    return { ...p, consents: [...p.consents, { plugin: req.plugin, endpoint: req.endpoint, host: req.host, granted_at: 'now' }] };
  });
});

const dialog = () => document.querySelector('[role=dialog]') as HTMLElement | null;
const buttonNamed = (name: string) => [...dialog()!.querySelectorAll('button')].find(b => b.textContent === name)!;

describe('hasConsent', () => {
  it('needs a grant for the endpoint’s current host', () => {
    host.updatePlugin(onlinePlugin('t', 'api.example.com'));
    expect(consent.hasConsent('t', 'api')).toBe(false);
    host.updatePlugin(onlinePlugin('t', 'api.example.com', { consents: [{ plugin: 't', endpoint: 'api', host: 'old.example.com', granted_at: '' }] }));
    expect(consent.hasConsent('t', 'api')).toBe(false);
    host.updatePlugin(onlinePlugin('t', 'api.example.com', { consents: [{ plugin: 't', endpoint: 'api', host: 'api.example.com', granted_at: '' }] }));
    expect(consent.hasConsent('t', 'api')).toBe(true);
  });

  it('is false without a destination or for unknown plugins', () => {
    host.updatePlugin(onlinePlugin('t', null, { consents: [{ plugin: 't', endpoint: 'api', host: '', granted_at: '' }] }));
    expect(consent.hasConsent('t', 'api')).toBe(false);
    expect(consent.hasConsent('ghost', 'api')).toBe(false);
  });
});

describe('the consent dialog', () => {
  it('names the plugin, the data, the destination and the risks', async () => {
    host.updatePlugin(onlinePlugin('t', 'api.example.com'));
    const p = consent.ensureConsent('t', 'api');
    const d = dialog()!;
    expect(d.getAttribute('aria-label')).toBe('Allow Plugin t to contact api.example.com?');
    expect(d.textContent).toContain('To transcribe voice messages online, Plugin t will send the audio and your key to api.example.com.');
    expect(d.textContent).toContain('This leaves Signal’s end-to-end encryption');
    expect(document.activeElement!.textContent).toBe('Don’t allow');
    buttonNamed('Don’t allow').click();
    await expect(p).resolves.toBe(false);
  });

  it('a real click on Allow grants consent for that host', async () => {
    host.updatePlugin(onlinePlugin('t', 'api.example.com'));
    const p = consent.ensureConsent('t', 'api');
    userClick(buttonNamed('Allow'));
    await expect(p).resolves.toBe(true);
    expect(grants).toEqual([expect.objectContaining({ op: 'consent.grant', plugin: 't', endpoint: 'api', host: 'api.example.com' })]);
    expect(consent.hasConsent('t', 'api')).toBe(true);
    expect(dialog()).toBeNull();
  });

  it('a script cannot press Allow', async () => {
    host.updatePlugin(onlinePlugin('t', 'api.example.com'));
    const p = consent.ensureConsent('t', 'api');
    buttonNamed('Allow').click(); // untrusted
    buttonNamed('Allow').dispatchEvent(new MouseEvent('click', { bubbles: true }));
    await flush();
    expect(dialog()).not.toBeNull();
    expect(grants).toEqual([]);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await expect(p).resolves.toBe(false);
    expect(grants).toEqual([]);
  });

  it('does not ask again once allowed', async () => {
    host.updatePlugin(onlinePlugin('t', 'api.example.com', { consents: [{ plugin: 't', endpoint: 'api', host: 'api.example.com', granted_at: '' }] }));
    await expect(consent.ensureConsent('t', 'api')).resolves.toBe(true);
    expect(dialog()).toBeNull();
  });

  it('asks once for many simultaneous requests', async () => {
    host.updatePlugin(onlinePlugin('t', 'api.example.com'));
    const all = Promise.all([consent.ensureConsent('t', 'api'), consent.ensureConsent('t', 'api'), consent.ensureConsent('t', 'api')]);
    expect(document.querySelectorAll('[role=dialog]')).toHaveLength(1);
    userClick(buttonNamed('Allow'));
    await expect(all).resolves.toEqual([true, true, true]);
    expect(grants).toHaveLength(1);
  });

  it('asks again after a refusal', async () => {
    host.updatePlugin(onlinePlugin('t', 'api.example.com'));
    const first = consent.ensureConsent('t', 'api');
    buttonNamed('Don’t allow').click();
    await first;
    const second = consent.ensureConsent('t', 'api');
    expect(dialog()).not.toBeNull();
    buttonNamed('Don’t allow').click();
    await expect(second).resolves.toBe(false);
  });

  it('refuses to ask without a destination or a declared endpoint', async () => {
    host.updatePlugin(onlinePlugin('t', null));
    await expect(consent.ensureConsent('t', 'api')).rejects.toThrow(/Set the service address/);
    host.updatePlugin(info('plain'));
    await expect(consent.ensureConsent('plain', 'api')).rejects.toThrow(/has no endpoint/);
    await expect(consent.ensureConsent('ghost', 'api')).rejects.toThrow(/has no endpoint/);
    expect(dialog()).toBeNull();
  });
});
