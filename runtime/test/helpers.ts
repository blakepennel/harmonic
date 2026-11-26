// Fakes for the two things the runtime talks to: the Harmonic host (through its CDP binding) and
// Signal Desktop (its redux store and markup).

import { createRequire } from 'node:module';
import { vi } from 'vitest';
import type { Manifest, PluginInfo } from '../src/types';

const jsdomUtils = createRequire(import.meta.url)('jsdom/lib/jsdom/living/generated/utils.js');

/**
 * A click the page sees as the user's own (`isTrusted`). Script clicks (`el.click()`) are
 * untrusted, and consent buttons ignore them, so tests use this to stand in for a person.
 */
export function userClick(el: Element) {
  const ev = jsdomUtils.implForWrapper(new MouseEvent('click', { bubbles: true, cancelable: true }));
  ev.isTrusted = true;
  jsdomUtils.implForWrapper(el)._dispatch(ev);
}

export type HostModule = typeof import('../src/host');
export type Handler = (req: Record<string, any>) => unknown;

/**
 * Installs window.__harmonicHost. Each request goes to `handler`; its return value (or thrown
 * error) comes back the way the real host replies, asynchronously through `reply`.
 */
export function installHost(host: HostModule, handler: Handler) {
  const requests: Record<string, any>[] = [];
  window.__harmonicHost = vi.fn((payload: string) => {
    const req = JSON.parse(payload);
    requests.push(req);
    queueMicrotask(async () => {
      try {
        host.reply(req.id, true, (await handler(req)) ?? null);
      } catch (e) {
        host.reply(req.id, false, (e as Error).message);
      }
    });
  });
  return requests;
}

export function manifest(id: string, extra: Partial<Manifest> = {}): Manifest {
  return { id, name: `Plugin ${id}`, version: '1.0.0', description: `About ${id}`, ...extra };
}

export function info(id: string, extra: Partial<PluginInfo> = {}, m: Partial<Manifest> = {}): PluginInfo {
  return {
    id,
    manifest: manifest(id, m),
    enabled: true,
    settings: {},
    secrets_set: [],
    consents: [],
    endpoints: {},
    ...extra,
  };
}

/** A plugin with an online endpoint whose destination is `host` (or unset). */
export function onlinePlugin(id: string, host: string | null, extra: Partial<PluginInfo> = {}) {
  return info(
    id,
    { endpoints: { api: { host } }, ...extra },
    {
      permissions: {
        network: { endpoints: [{ id: 'api', purpose: 'transcribe voice messages online', data: ['the audio', 'your key'], url_setting: 'api_url' }] },
      },
    },
  );
}

export const flush = () => new Promise(r => setTimeout(r, 0));

// ---- Signal ----

export interface FakeMessage {
  id: string;
  type?: 'incoming' | 'outgoing';
  sent_at?: number;
  timestamp?: number;
  attachments?: Record<string, any>[];
}

export function installRedux(messages: FakeMessage[]) {
  const messagesLookup = Object.fromEntries(messages.map(m => [m.id, { type: 'incoming', ...m }]));
  (window as any).reduxStore = { getState: () => ({ conversations: { messagesLookup } }) };
  return messagesLookup;
}

export const voiceNote = (over: Record<string, any> = {}) => ({
  contentType: 'audio/aac',
  flags: 1,
  path: 'ab\\abcdef',
  version: 2,
  localKey: 'k+/=',
  size: 1234,
  duration: 4.5,
  plaintextHash: 'hash-1',
  ...over,
});

/** A rendered message with an audio player, as Signal draws it. */
export function renderAudioMessage(id: string) {
  const msg = document.createElement('div');
  msg.dataset.messageId = id;
  const audio = document.createElement('div');
  audio.className = 'module-message__audio-attachment';
  msg.append(audio);
  document.body.append(msg);
  return audio;
}

/** Signal's Settings screen: the page list on the left, the selected page on the right. */
export function renderSettings(pages = ['General', 'Privacy', 'Backups']) {
  const prefs = document.createElement('div');
  prefs.className = 'Preferences';
  const sidebar = document.createElement('div');
  const nav = document.createElement('div');
  nav.className = 'Preferences__scroll-area';
  for (const p of pages) {
    const b = document.createElement('button');
    b.className = 'signal-page-button';
    b.textContent = p;
    nav.append(b);
  }
  sidebar.append(nav);
  const pane = document.createElement('div');
  pane.className = 'pane';
  prefs.append(sidebar, pane);
  document.body.append(prefs);
  return { prefs, nav, pane };
}

export function resetDom() {
  document.head.innerHTML = '';
  document.body.innerHTML = '';
  document.body.className = '';
  delete (window as any).reduxStore;
  delete window.__harmonicHost;
}
