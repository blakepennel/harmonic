// Plugin UI attached to messages. Signal re-renders messages often, so mounting is idempotent and
// re-runs on every DOM change.

import { el } from './dom';
import { audioContext, SEL, type AudioContext } from './signal';

export interface Decorator {
  kind: 'audio';
  match?(ctx: AudioContext): boolean;
  mount(ctx: AudioContext): HTMLElement;
}

interface Entry {
  key: string;
  plugin: string;
  d: Decorator;
  mounted: Set<HTMLElement>;
  skipped: WeakSet<Element>;
}

const entries = new Set<Entry>();
let n = 0;

export function addDecorator(plugin: string, d: Decorator) {
  if (d.kind !== 'audio') throw new Error(`Unknown decorator kind ${d.kind}`);
  const e: Entry = { key: `${plugin}-${++n}`, plugin, d, mounted: new Set(), skipped: new WeakSet() };
  const unmount = () => {
    e.mounted.forEach(m => m.remove());
    e.mounted.clear();
    e.skipped = new WeakSet();
  };
  entries.add(e);
  scan();
  return {
    refresh() {
      unmount();
      scan();
    },
    dispose() {
      unmount();
      entries.delete(e);
    },
  };
}

export function scan() {
  if (!entries.size) return;
  for (const e of entries) for (const m of e.mounted) if (!m.isConnected) e.mounted.delete(m);

  for (const audio of document.querySelectorAll(SEL.audio)) {
    let ctx: AudioContext | null | undefined;
    for (const e of entries) {
      if (e.skipped.has(audio) || audio.querySelector(`:scope > [data-hm-deco="${e.key}"]`)) continue;
      ctx ??= audioContext(audio);
      if (!ctx) break; // not downloaded yet; try again on a later change
      try {
        if (e.d.match && !e.d.match(ctx)) {
          e.skipped.add(audio);
          continue;
        }
        const wrap = el('div', { class: 'hm-deco', 'data-hm-deco': e.key }, e.d.mount(ctx));
        // Clicks inside plugin UI shouldn't select the message or start playback.
        wrap.addEventListener('click', ev => ev.stopPropagation());
        audio.append(wrap);
        e.mounted.add(wrap);
      } catch (err) {
        e.skipped.add(audio);
        console.error(`[harmonic] ${e.plugin} decorator failed`, err);
      }
    }
  }
}
