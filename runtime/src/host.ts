// The bridge to the Harmonic host: requests go out through a CDP binding, replies and events
// come back as calls to window.__harmonic.

import type { HostInfo, PluginInfo } from './types';

declare global {
  interface Window {
    __harmonicHost?: (payload: string) => void;
  }
}

const pending = new Map<number, { resolve(v: any): void; reject(e: Error): void }>();
let seq = 0;

export function call<T = any>(op: string, data: Record<string, unknown> = {}): Promise<T> {
  const send = window.__harmonicHost;
  if (typeof send !== 'function') return Promise.reject(new Error('Harmonic isn’t connected. Start Signal from the Harmonic shortcut.'));
  return new Promise((resolve, reject) => {
    const id = ++seq;
    pending.set(id, { resolve, reject });
    send(JSON.stringify({ id, op, ...data }));
  });
}

export function reply(id: number, ok: boolean, data: unknown) {
  const p = pending.get(id);
  if (!p) return;
  pending.delete(id);
  if (ok) p.resolve(data);
  else p.reject(new Error(String(data)));
}

// ---- shared state: what the host told us about itself and each plugin ----

export const host: HostInfo = { version: '', platform: '', relaunch_after_update: true };
export const plugins = new Map<string, PluginInfo>();
const infoListeners = new Set<(id: string | null) => void>();

/** Called with a plugin id when that plugin's info changes, or null for host settings. */
export function onInfo(fn: (id: string | null) => void) {
  infoListeners.add(fn);
  return () => void infoListeners.delete(fn);
}

export function updatePlugin(info: PluginInfo) {
  plugins.set(info.id, info);
  infoListeners.forEach(fn => fn(info.id));
}

export async function hello() {
  const r = await call<{ version: string; platform: string; host: { relaunch_after_update: boolean }; plugins: PluginInfo[] }>('hello');
  Object.assign(host, { version: r.version, platform: r.platform }, r.host);
  for (const p of r.plugins) plugins.set(p.id, p);
}

export async function setHost(key: 'relaunch_after_update', value: boolean) {
  await call('host.set', { key, value });
  host[key] = value;
  infoListeners.forEach(fn => fn(null));
}

/** Runs an op that returns the plugin's updated info, and publishes it. */
export async function pluginOp(op: string, plugin: string, data: Record<string, unknown> = {}) {
  const info = await call<PluginInfo>(op, { plugin, ...data });
  updatePlugin(info);
  return info;
}

// ---- backend events ----

const eventListeners = new Map<string, Set<(data: any) => void>>();

export function onEvent(plugin: string, name: string, fn: (data: any) => void) {
  const k = `${plugin}\n${name}`;
  if (!eventListeners.has(k)) eventListeners.set(k, new Set());
  eventListeners.get(k)!.add(fn);
  return () => void eventListeners.get(k)?.delete(fn);
}

export function event(plugin: string, name: string, data: unknown) {
  eventListeners.get(`${plugin}\n${name}`)?.forEach(fn => {
    try {
      fn(data);
    } catch (e) {
      console.error(`[harmonic] ${plugin} ${name} handler failed`, e);
    }
  });
}
