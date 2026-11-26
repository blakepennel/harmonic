// The Voice Message Transcription plugin's UI, running on the real runtime against a fake host
// and a fake Signal.

import { beforeEach, describe, expect, it, vi } from 'vitest';
import MANIFEST from '../../plugins/transcribe/plugin.json';
import type { PluginInfo } from '../src/types';
import { flush, installHost, installRedux, renderAudioMessage, resetDom, voiceNote, type HostModule } from './helpers';

let host: HostModule;
let backend: (method: string, params: any) => unknown;
let calls: { method: string; params: any }[];
let seen: IntersectionObserverCallback;
let observed: Element[];

class FakeIntersectionObserver {
  constructor(cb: IntersectionObserverCallback) {
    seen = cb;
  }
  observe(el: Element) {
    observed.push(el);
  }
  unobserve(el: Element) {
    observed = observed.filter(e => e !== el);
  }
  disconnect() {
    observed = [];
  }
}

// ui.ts is a plain script, not a module (Harmonic injects it as-is): importing it runs it,
// which registers the plugin. The .ts extension matters: ui.js is the stale built copy.
// @ts-expect-error -- not a module
const loadPluginUi = () => import('../../plugins/transcribe/ui.ts');

/** Scrolls these messages' transcript areas into view. */
function scrollIntoView(...roots: Element[]) {
  seen(roots.map(target => ({ target, isIntersecting: true }) as IntersectionObserverEntry), {} as IntersectionObserver);
}

function plugin(settings: Record<string, unknown> = {}): PluginInfo {
  const defaults = Object.fromEntries(MANIFEST.settings.filter((s: any) => 'default' in s).map((s: any) => [s.key, s.default]));
  return { id: 'transcribe', manifest: MANIFEST as any, enabled: true, settings: { ...defaults, ...settings } as any, secrets_set: [], consents: [], endpoints: {} };
}

async function start(settings: Record<string, unknown> = {}) {
  resetDom();
  (window as any).__harmonic?._teardown();
  vi.resetModules();
  vi.stubGlobal('IntersectionObserver', FakeIntersectionObserver);
  vi.stubGlobal('fetch', async () => new Response(new Uint8Array([7, 7, 7])));
  observed = [];
  calls = [];
  backend = (method: string) => (method === 'cached' ? {} : { text: 'Hello there', language: 'en', model: 'small', task: 'transcribe' });
  host = await import('../src/host');
  installHost(host, req => {
    if (req.op === 'hello') return { version: '0.1.0', platform: 'windows', host: { relaunch_after_update: true }, plugins: [plugin(settings)] };
    if (req.op === 'backend.call') {
      calls.push({ method: req.method, params: req.params });
      return backend(req.method, req.params);
    }
    if (req.op === 'settings.set') {
      const p = host.plugins.get('transcribe')!;
      return { ...p, settings: { ...p.settings, [req.key]: req.value } };
    }
    return null;
  });
  installRedux([
    { id: 'in', type: 'incoming', attachments: [voiceNote({ plaintextHash: 'k-in' })] },
    { id: 'out', type: 'outgoing', attachments: [voiceNote({ plaintextHash: 'k-out' })] },
    { id: 'file', type: 'incoming', attachments: [voiceNote({ plaintextHash: 'k-file', flags: 0 })] },
  ]);
  renderAudioMessage('in');
  renderAudioMessage('out');
  renderAudioMessage('file');
  document.body.append(Object.assign(document.createElement('nav'), { className: 'NavTabs' }));
  await import('../src/index');
  await loadPluginUi();
  await flush();
  await flush();
}

const root = (id: string) => document.querySelector(`[data-message-id="${id}"] .transcribe-root`) as HTMLElement | null;
const pill = (id: string) => root(id)!.querySelector('.transcribe-pill') as HTMLButtonElement;
const transcribeCalls = () => calls.filter(c => c.method === 'transcribe');

beforeEach(() => vi.unstubAllGlobals());

describe('the Transcribe pill', () => {
  it('appears under voice notes, not other audio, by default', async () => {
    await start();
    expect(pill('in').textContent).toBe('Transcribe');
    expect(root('out')).not.toBeNull();
    expect(root('file')).toBeNull();
  });

  it('can include audio files', async () => {
    await start({ all_audio: true });
    expect(root('file')).not.toBeNull();
  });

  it('transcribes, showing progress, then the transcript', async () => {
    await start();
    let finish!: (v: unknown) => void;
    backend = method => (method === 'cached' ? {} : new Promise(r => (finish = r)));
    pill('in').click();
    await flush();
    expect(root('in')!.dataset.status).toBe('loading');
    expect(root('in')!.textContent).toContain('Starting…');
    (window as any).__harmonic._event('transcribe', 'progress', { key: 'k-in', status: 'Loading small model…' });
    expect(root('in')!.textContent).toContain('Loading small model…');
    (window as any).__harmonic._event('transcribe', 'progress', { key: 'k-in', partial: 'Hello' });
    expect(root('in')!.textContent).toContain('Hello');
    finish({ text: 'Hello there', language: 'es', model: 'small', task: 'transcribe' });
    await flush();
    expect(root('in')!.dataset.status).toBe('done');
    expect(root('in')!.querySelector('.transcribe-text')!.textContent).toBe('Hello there');
    expect(root('in')!.querySelector('.transcribe-meta')!.textContent).toBe('small · Spanish');
    expect(transcribeCalls()[0].params).toEqual({ key: 'k-in', audio_b64: btoa('\x07\x07\x07'), content_type: 'audio/aac', force: false });
  });

  it('ignores progress for other messages and repeated clicks while busy', async () => {
    await start();
    backend = method => (method === 'cached' ? {} : new Promise(() => {}));
    pill('in').click();
    await flush();
    (window as any).__harmonic._event('transcribe', 'progress', { key: 'k-out', partial: 'wrong message' });
    expect(root('in')!.textContent).not.toContain('wrong message');
    expect(root('out')!.textContent).toContain('Transcribe');
    expect(transcribeCalls()).toHaveLength(1);
  });

  it('shows errors with a way to try again', async () => {
    await start();
    backend = method => {
      if (method === 'cached') return {};
      throw new Error('The service said: Invalid API key (401)');
    };
    pill('in').click();
    await flush();
    await flush();
    expect(root('in')!.querySelector('.transcribe-error')!.textContent).toBe('The service said: Invalid API key (401)');
    expect(pill('in').textContent).toBe('Try again');
    backend = () => ({ text: 'ok' });
    pill('in').click();
    await flush();
    await flush();
    expect(root('in')!.dataset.status).toBe('done');
  });
});

describe('the transcript', () => {
  async function done(result: Record<string, unknown>, settings = {}) {
    await start(settings);
    backend = method => (method === 'cached' ? {} : result);
    pill('in').click();
    await flush();
    await flush();
    return root('in')!;
  }

  it('says so when there was no speech, without guessing a language', async () => {
    const r = await done({ text: '', language: 'en', model: 'small' });
    expect(r.textContent).toContain('No speech detected');
    expect(r.querySelector('.transcribe-meta')!.textContent).toBe('small');
  });

  it('labels translations and online results', async () => {
    const r = await done({ text: 'Hi', language: 'fr', model: 'small', task: 'translate' });
    expect(r.querySelector('.transcribe-meta')!.textContent).toBe('small · translated from French');
    const online = await done({ text: 'Hi', language: 'en', model: 'whisper-1', online: 'api.example.com' });
    expect(online.querySelector('.transcribe-meta')!.textContent).toBe('via api.example.com · English');
  });

  it('collapses and expands', async () => {
    const r = await done({ text: 'Hi', language: 'en' });
    const toggle = r.querySelector('.transcribe-toggle') as HTMLElement;
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    toggle.click();
    expect(r.querySelector('.transcribe-text')).toBeNull();
    (r.querySelector('.transcribe-toggle') as HTMLElement).click();
    expect(r.querySelector('.transcribe-text')!.textContent).toBe('Hi');
  });

  it('copies the text', async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    const r = await done({ text: 'Copy me' });
    (r.querySelector('[aria-label="Copy transcript"]') as HTMLElement).click();
    await flush();
    expect(writeText).toHaveBeenCalledWith('Copy me');
  });

  it('transcribes again, ignoring saved results', async () => {
    const r = await done({ text: 'Hi' });
    (r.querySelector('[aria-label="Transcribe again with current settings"]') as HTMLElement).click();
    await flush();
    expect(transcribeCalls().at(-1)!.params.force).toBe(true);
  });

  it('opens its settings from the transcript and with Ctrl+Shift+T', async () => {
    const r = await done({ text: 'Hi' });
    const open = vi.fn();
    const tab = Object.assign(document.createElement('button'), { onclick: open });
    tab.setAttribute('data-testid', 'NavTabsItem--Settings');
    document.body.append(tab);
    (r.querySelector('[aria-label^="Transcription settings"]') as HTMLElement).click();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'T', code: 'KeyT', ctrlKey: true, shiftKey: true }));
    expect(open).toHaveBeenCalledTimes(2);
  });
});

describe('saved transcripts', () => {
  it('are looked up once for all messages on screen and shown', async () => {
    resetDom();
    await start();
    expect(calls.filter(c => c.method === 'cached')).toEqual([{ method: 'cached', params: { keys: ['k-in', 'k-out'] } }]);
  });

  it('appear without transcribing again', async () => {
    vi.resetModules();
    await start();
    // A second load with a saved transcript for "in".
    const saved = { text: 'From before', language: 'en', model: 'small', cached: true };
    resetDom();
    (window as any).__harmonic._teardown();
    vi.resetModules();
    host = await import('../src/host');
    installHost(host, req =>
      req.op === 'hello'
        ? { version: '0.1.0', platform: 'windows', host: { relaunch_after_update: true }, plugins: [plugin({ start_expanded: false })] }
        : req.method === 'cached'
          ? { 'k-in': saved }
          : null,
    );
    installRedux([{ id: 'in', type: 'incoming', attachments: [voiceNote({ plaintextHash: 'k-in' })] }]);
    renderAudioMessage('in');
    document.body.append(Object.assign(document.createElement('nav'), { className: 'NavTabs' }));
    vi.stubGlobal('IntersectionObserver', FakeIntersectionObserver);
    await import('../src/index');
    await loadPluginUi();
    await flush();
    await flush();
    expect(root('in')!.dataset.status).toBe('done');
    expect(root('in')!.querySelector('.transcribe-toggle')!.getAttribute('aria-expanded')).toBe('false'); // start_expanded off
  });
});

describe('automatic transcription', () => {
  it('off: nothing happens on scroll', async () => {
    await start({ auto_transcribe: 'off' });
    scrollIntoView(root('in')!, root('out')!);
    await flush();
    expect(transcribeCalls()).toEqual([]);
  });

  it('received: only incoming voice notes', async () => {
    await start({ auto_transcribe: 'incoming' });
    scrollIntoView(root('in')!, root('out')!);
    await flush();
    expect(transcribeCalls().map(c => c.params.key)).toEqual(['k-in']);
  });

  it('all: every voice note, once', async () => {
    await start({ auto_transcribe: 'all' });
    scrollIntoView(root('in')!, root('out')!);
    await flush();
    scrollIntoView(root('in')!);
    await flush();
    expect(transcribeCalls().map(c => c.params.key)).toEqual(['k-in', 'k-out']);
    expect(observed).not.toContain(root('in'));
  });

  it('ignores entries that are not visible yet', async () => {
    await start({ auto_transcribe: 'all' });
    seen([{ target: root('in')!, isIntersecting: false } as unknown as IntersectionObserverEntry], {} as IntersectionObserver);
    await flush();
    expect(transcribeCalls()).toEqual([]);
  });
});

describe('settings changes', () => {
  async function changeSetting(key: string, value: unknown) {
    const p = host.plugins.get('transcribe')!;
    host.updatePlugin({ ...p, settings: { ...p.settings, [key]: value as any } });
    await flush();
  }

  it('turning on audio files shows the pill on them', async () => {
    await start();
    await changeSetting('all_audio', true);
    expect(root('file')).not.toBeNull();
  });

  it('turning off remembering clears transcripts on screen, once', async () => {
    await start();
    pill('in').click();
    await flush();
    await flush();
    await changeSetting('cache_transcripts', false);
    expect(root('in')!.dataset.status).toBe('idle');
    pill('in').click();
    await flush();
    await flush();
    await changeSetting('language', 'fr'); // unrelated: the new transcript stays
    expect(root('in')!.dataset.status).toBe('done');
  });

  it('unloading removes the UI and the shortcut', async () => {
    await start();
    (window as any).__harmonic._unload('transcribe');
    expect(root('in')).toBeNull();
    const open = vi.fn();
    const tab = Object.assign(document.createElement('button'), { onclick: open });
    tab.setAttribute('data-testid', 'NavTabsItem--Settings');
    document.body.append(tab);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'T', code: 'KeyT', ctrlKey: true, shiftKey: true }));
    expect(open).not.toHaveBeenCalled();
    expect(observed).toEqual([]);
  });
});
