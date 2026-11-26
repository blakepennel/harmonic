// Harmonic runtime, injected by the host into Signal's isolated world.
// Exposes `Harmonic.register` to plugin UI scripts and adds Settings → Plugins.

import { ensureConsent } from './consent';
import { addDecorator, scan } from './decorate';
import { el } from './dom';
import * as host from './host';
import * as settings from './settings';
import { isReady, readAudio, theme } from './signal';
import { CSS } from './styles';
import type { SettingValue } from './types';

declare global {
  interface Window {
    Harmonic?: unknown;
    __harmonic?: { _teardown(): void };
  }
}

window.__harmonic?._teardown();

type Setup = (h: any) => void | { dispose?(): void };
const instances = new Map<string, () => void>();
const queued = new Map<string, Setup>();
let started = false;

function toBase64(bytes: Uint8Array) {
  let bin = '';
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(bin);
}

function start(id: string, setup: Setup) {
  instances.get(id)?.();
  const info = host.plugins.get(id);
  if (!info?.enabled) return;
  const perms = info.manifest.permissions ?? {};
  const cleanups: (() => void)[] = [];
  const track = <T extends { dispose(): void }>(x: T) => (cleanups.push(() => x.dispose()), x);
  const settingsOf = () => ({ ...(host.plugins.get(id)?.settings ?? {}) });

  const call = (method: string, params: unknown) => host.call('backend.call', { plugin: id, method, params });

  const h = {
    id,
    manifest: info.manifest,
    settings: {
      get: settingsOf,
      set: (key: string, value: SettingValue) => host.pluginOp('settings.set', id, { key, value }).then(() => {}),
      onChange(fn: (s: Record<string, SettingValue>) => void) {
        let last = JSON.stringify(settingsOf());
        const off = host.onInfo(changed => {
          const now = JSON.stringify(settingsOf());
          if (changed === id && now !== last) {
            last = now;
            fn(settingsOf());
          }
        });
        cleanups.push(off);
        return off;
      },
    },
    messages: {
      decorate(d: Parameters<typeof addDecorator>[1]) {
        if (!perms.messages?.includes('read')) throw new Error(`${id} needs the messages permission`);
        return track(addDecorator(id, d));
      },
    },
    attachments: {
      async read(ctx: { messageId: string; attachment: { contentType: string } }) {
        const kind = ctx.attachment.contentType.split('/')[0];
        if (!perms.attachments?.includes(kind)) throw new Error(`${id} has no permission to read ${kind} attachments`);
        return toBase64(await readAudio(ctx.messageId));
      },
    },
    backend: {
      async call(method: string, params: unknown = {}) {
        try {
          return await call(method, params);
        } catch (e) {
          const m = /consent_required: [^/\s]+\/(\S+)/.exec((e as Error).message);
          if (!m) throw e;
          if (!(await ensureConsent(id, m[1]))) throw new Error('You didn’t allow this online service.');
          return call(method, params);
        }
      },
      on(event: string, fn: (data: any) => void) {
        const off = host.onEvent(id, event, fn);
        cleanups.push(off);
        return off;
      },
    },
    network: { ensureConsent: (endpoint: string) => ensureConsent(id, endpoint) },
    store: {
      get: (key: string) => host.call('store.get', { plugin: id, key }),
      set: (key: string, value: unknown) => host.call('store.set', { plugin: id, key, value }).then(() => {}),
      clear: () => host.call('store.clear', { plugin: id }).then(() => {}),
    },
    ui: {
      css(text: string) {
        const s = el('style', { 'data-harmonic-plugin': id }, text);
        document.head.append(s);
        cleanups.push(() => s.remove());
      },
      openSettings: () => settings.open({ view: 'plugin', id }),
      theme,
    },
  };

  try {
    const r = setup(h);
    // Cleanups run newest first, so the plugin's dispose runs while its CSS, listeners and
    // decorations are still there.
    if (r && typeof r.dispose === 'function') cleanups.push(() => r.dispose!());
  } catch (e) {
    console.error(`[harmonic] ${id} failed to start`, e);
  }
  instances.set(id, () => {
    instances.delete(id);
    for (const c of cleanups.reverse()) {
      try {
        c();
      } catch (e) {
        console.error(`[harmonic] ${id} cleanup failed`, e);
      }
    }
  });
}

const style = el('style', { id: 'harmonic-style' }, CSS);

// One observer drives everything. No timers: Chromium throttles them hard while Signal is in
// the background or the tray, and DOM changes are what we react to anyway.
const observer = new MutationObserver(() => {
  if (!started) return boot();
  scan();
  settings.tick();
});

let helloDone = false;
function boot() {
  if (started || !helloDone || !isReady()) return;
  started = true;
  document.head.append(style);
  for (const [id, setup] of queued) start(id, setup);
  queued.clear();
  scan();
  settings.tick();
}

observer.observe(document, { childList: true, subtree: true });
host
  .hello()
  .catch(e => console.warn('[harmonic] host unavailable', e))
  .finally(() => {
    helloDone = true;
    boot();
  });

window.Harmonic = Object.freeze({
  version: '0.1.0',
  register(id: string, setup: Setup) {
    if (started) start(id, setup);
    else queued.set(id, setup);
  },
});

window.__harmonic = {
  _reply: host.reply,
  _event: host.event,
  /** The host turned a plugin off. */
  _unload(id: string) {
    instances.get(id)?.();
    queued.delete(id);
  },
  _teardown() {
    observer.disconnect();
    [...instances.values()].forEach(dispose => dispose());
    settings.remove();
    style.remove();
    delete window.__harmonic;
    delete window.Harmonic;
  },
} as any;
