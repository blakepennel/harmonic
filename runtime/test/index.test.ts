// The plugin API as plugins see it: load the runtime the way the host injects it, then register.

import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { PluginInfo } from '../src/types';
import { flush, info, installHost, installRedux, onlinePlugin, renderAudioMessage, resetDom, userClick, voiceNote, type Handler, type HostModule } from './helpers';

let host: HostModule;
let requests: Record<string, any>[];
let backend: Handler;

const H = () => (window as any).Harmonic as { version: string; register(id: string, setup: (h: any) => any): void };
const runtime = () => (window as any).__harmonic;

/** Loads the runtime with these plugins installed, as if Signal had just started. */
async function load(plugins: PluginInfo[], opts: { connected?: boolean } = {}) {
  vi.resetModules();
  host = await import('../src/host');
  backend = () => null;
  if (opts.connected !== false) {
    requests = installHost(host, req => {
      if (req.op === 'hello') return { version: '0.1.0', platform: 'windows', host: { relaunch_after_update: true }, plugins };
      if (req.op === 'consent.grant') {
        const p = host.plugins.get(req.plugin)!;
        return { ...p, consents: [{ plugin: p.id, endpoint: req.endpoint, host: req.host, granted_at: '' }] };
      }
      if (req.op === 'settings.set') return { ...host.plugins.get(req.plugin)!, settings: { ...host.plugins.get(req.plugin)!.settings, [req.key]: req.value } };
      return backend(req);
    });
  }
  await import('../src/index');
  await flush();
}

/** Signal finishes starting: redux exists and the main window is drawn. */
async function signalReady() {
  installRedux([{ id: 'm1', attachments: [voiceNote()] }]);
  document.body.append(Object.assign(document.createElement('nav'), { className: 'NavTabs' }));
  await flush();
}

const permissive = (id = 'p') => info(id, {}, { permissions: { messages: ['read'], attachments: ['audio'], storage: true } });

beforeEach(() => {
  resetDom();
  runtime()?._teardown();
});

describe('startup', () => {
  it('defines Harmonic and waits for Signal before starting plugins', async () => {
    await load([permissive()]);
    expect(H().version).toBe('0.1.0');
    const setup = vi.fn();
    H().register('p', setup);
    expect(setup).not.toHaveBeenCalled();
    await signalReady();
    expect(setup).toHaveBeenCalledOnce();
    expect(document.getElementById('harmonic-style')).not.toBeNull();
  });

  it('plugins registered after startup start at once', async () => {
    await load([permissive()]);
    await signalReady();
    const setup = vi.fn();
    H().register('p', setup);
    expect(setup).toHaveBeenCalledOnce();
  });

  it('does not start plugins that are off or unknown', async () => {
    await load([info('off', { enabled: false })]);
    await signalReady();
    const off = vi.fn();
    const ghost = vi.fn();
    H().register('off', off);
    H().register('ghost', ghost);
    expect(off).not.toHaveBeenCalled();
    expect(ghost).not.toHaveBeenCalled();
  });

  it('keeps Signal working when Harmonic’s host is missing', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    await load([], { connected: false });
    await signalReady();
    const setup = vi.fn();
    expect(() => H().register('p', setup)).not.toThrow();
    expect(setup).not.toHaveBeenCalled();
  });

  it('a plugin that throws during setup does not stop the others', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    await load([permissive('bad'), permissive('good')]);
    await signalReady();
    H().register('bad', () => {
      throw new Error('boom');
    });
    const good = vi.fn();
    H().register('good', good);
    expect(good).toHaveBeenCalledOnce();
  });

  it('loading the runtime again replaces the old one cleanly', async () => {
    await load([permissive()]);
    await signalReady();
    const dispose = vi.fn();
    H().register('p', () => ({ dispose }));
    await load([permissive()]);
    expect(dispose).toHaveBeenCalledOnce();
    expect(document.querySelectorAll('#harmonic-style')).toHaveLength(1); // the new runtime's only
  });
});

describe('the h object', () => {
  async function started(p: PluginInfo = permissive()) {
    await load([p]);
    await signalReady();
    let h: any;
    H().register(p.id, x => void (h = x));
    return h;
  }

  it('identifies the plugin', async () => {
    const h = await started();
    expect(h.id).toBe('p');
    expect(h.manifest.name).toBe('Plugin p');
  });

  it('settings: get returns a copy, set saves, onChange fires on real changes only', async () => {
    const h = await started(info('p', { settings: { a: 1 } }));
    const s = h.settings.get();
    s.a = 99;
    expect(h.settings.get()).toEqual({ a: 1 });
    const seen = vi.fn();
    h.settings.onChange(seen);
    await h.settings.set('a', 2);
    expect(requests.at(-1)).toMatchObject({ op: 'settings.set', plugin: 'p', key: 'a', value: 2 });
    expect(seen).toHaveBeenCalledExactlyOnceWith({ a: 2 });
    host.updatePlugin(host.plugins.get('p')!); // same values
    host.updatePlugin(info('other', { settings: { a: 5 } }));
    expect(seen).toHaveBeenCalledOnce();
  });

  it('message decorations require the messages permission', async () => {
    const plain = await started(info('plain'));
    expect(() => plain.messages.decorate({ kind: 'audio', mount: () => document.createElement('b') })).toThrow(/messages permission/);
  });

  it('decorations appear on messages and go away when the plugin unloads', async () => {
    const h = await started();
    const audio = renderAudioMessage('m1');
    h.messages.decorate({ kind: 'audio', mount: () => Object.assign(document.createElement('b'), { textContent: 'T' }) });
    expect(audio.querySelector('.hm-deco')!.textContent).toBe('T');
    runtime()._unload('p');
    expect(audio.querySelector('.hm-deco')).toBeNull();
  });

  it('attachments: only declared kinds, returned as base64', async () => {
    const h = await started();
    const bytes = new Uint8Array(70000).map((_, i) => i % 251); // spans several 32 KB chunks
    vi.stubGlobal('fetch', async () => new Response(bytes));
    const ctx = { messageId: 'm1', attachment: { contentType: 'audio/aac' } };
    const b64 = await h.attachments.read(ctx);
    expect(Uint8Array.from(atob(b64), c => c.charCodeAt(0))).toEqual(bytes);
    await expect(h.attachments.read({ messageId: 'm1', attachment: { contentType: 'image/png' } })).rejects.toThrow(/no permission to read image/);
    vi.unstubAllGlobals();
  });

  it('backend calls go to this plugin’s backend', async () => {
    const h = await started();
    backend = req => ({ got: req.method, params: req.params });
    await expect(h.backend.call('transcribe', { key: 'k' })).resolves.toEqual({ got: 'transcribe', params: { key: 'k' } });
    expect(requests.at(-1)).toMatchObject({ op: 'backend.call', plugin: 'p', method: 'transcribe' });
    await h.backend.call('ping');
    expect(requests.at(-1)!.params).toEqual({});
  });

  it('backend errors pass through', async () => {
    const h = await started();
    backend = () => {
      throw new Error('model missing');
    };
    await expect(h.backend.call('x')).rejects.toThrow('model missing');
  });

  describe('when a backend needs network consent', () => {
    let calls = 0;
    beforeEach(() => {
      calls = 0;
    });
    const needsConsent: Handler = req => {
      if (req.op !== 'backend.call') return null;
      calls++;
      const allowed = host.plugins.get('p')!.consents.length > 0;
      if (!allowed) throw new Error('consent_required: p/api has no permission to contact api.example.com');
      return 'ok';
    };

    it('asks, and retries once allowed', async () => {
      const h = await started(onlinePlugin('p', 'api.example.com'));
      backend = needsConsent;
      const result = h.backend.call('transcribe');
      await flush();
      userClick([...document.querySelectorAll('.hm-dialog button')].find(b => b.textContent === 'Allow')!);
      await expect(result).resolves.toBe('ok');
      expect(calls).toBe(2);
    });

    it('gives up if the user says no', async () => {
      const h = await started(onlinePlugin('p', 'api.example.com'));
      backend = needsConsent;
      const result = h.backend.call('transcribe');
      await flush();
      [...document.querySelectorAll<HTMLElement>('.hm-dialog button')].find(b => b.textContent === 'Don’t allow')!.click();
      await expect(result).rejects.toThrow('You didn’t allow this online service.');
      expect(calls).toBe(1);
    });
  });

  it('backend events reach listeners until the plugin unloads', async () => {
    const h = await started();
    const fn = vi.fn();
    h.backend.on('progress', fn);
    runtime()._event('p', 'progress', { pct: 10 });
    runtime()._event('other', 'progress', { pct: 99 });
    expect(fn).toHaveBeenCalledExactlyOnceWith({ pct: 10 });
    runtime()._unload('p');
    runtime()._event('p', 'progress', { pct: 20 });
    expect(fn).toHaveBeenCalledOnce();
  });

  it('store calls are scoped to the plugin', async () => {
    const h = await started();
    backend = req => (req.op === 'store.get' ? { v: 1 } : null);
    await expect(h.store.get('k')).resolves.toEqual({ v: 1 });
    await h.store.set('k', [1]);
    await h.store.clear();
    expect(requests.slice(-3)).toEqual([
      expect.objectContaining({ op: 'store.get', plugin: 'p', key: 'k' }),
      expect.objectContaining({ op: 'store.set', plugin: 'p', key: 'k', value: [1] }),
      expect.objectContaining({ op: 'store.clear', plugin: 'p' }),
    ]);
  });

  it('stylesheets and dispose run on unload, in reverse order', async () => {
    await load([permissive()]);
    await signalReady();
    const order: string[] = [];
    H().register('p', h => {
      h.ui.css('.p-x { color: red }');
      h.backend.on('e', () => {});
      return { dispose: () => order.push(document.querySelector('[data-harmonic-plugin=p]') ? 'dispose (css still there)' : 'dispose') };
    });
    expect(document.querySelector('[data-harmonic-plugin=p]')!.textContent).toContain('.p-x');
    runtime()._unload('p');
    expect(order).toEqual(['dispose (css still there)']);
    expect(document.querySelector('[data-harmonic-plugin=p]')).toBeNull();
  });

  it('registering again replaces the running instance', async () => {
    await load([permissive()]);
    await signalReady();
    const dispose = vi.fn();
    H().register('p', () => ({ dispose }));
    H().register('p', () => {});
    expect(dispose).toHaveBeenCalledOnce();
  });

  it('a failing cleanup does not block the rest', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    await load([permissive()]);
    await signalReady();
    H().register('p', h => {
      h.ui.css('.p-y {}');
      return {
        dispose() {
          throw new Error('cleanup bug');
        },
      };
    });
    runtime()._unload('p');
    expect(document.querySelector('[data-harmonic-plugin=p]')).toBeNull();
  });

  it('theme follows Signal', async () => {
    const h = await started();
    expect(h.ui.theme()).toBe('light');
    document.body.classList.add('dark-theme');
    expect(h.ui.theme()).toBe('dark');
  });

  it('teardown removes the runtime and every plugin', async () => {
    await load([permissive()]);
    await signalReady();
    const dispose = vi.fn();
    H().register('p', () => ({ dispose }));
    runtime()._teardown();
    expect(dispose).toHaveBeenCalledOnce();
    expect((window as any).Harmonic).toBeUndefined();
    expect(runtime()).toBeUndefined();
    expect(document.getElementById('harmonic-style')).toBeNull();
  });
});
