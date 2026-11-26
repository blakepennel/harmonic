/// <reference path="../../runtime/harmonic.d.ts" />
// Voice Message Transcription: a "Transcribe" pill under voice messages, and the transcript
// in place once it's ready.

Harmonic.register('transcribe', h => {
  type State =
    | { status: 'idle' }
    | { status: 'loading'; note: string; text: string }
    | { status: 'done'; result: Result; expanded: boolean }
    | { status: 'error'; error: string };
  interface Result {
    text: string;
    language?: string;
    model?: string;
    task?: string;
    online?: string;
  }

  const LANGS: Record<string, string> = Object.fromEntries(
    ((h.manifest.settings as any[]).find(s => s.key === 'language')?.options ?? []).map((o: string[]) => [o[0], o[1]]),
  );
  const state = new Map<string, State>();
  const roots = new Map<string, Set<HTMLElement>>();
  const contexts = new WeakMap<HTMLElement, MessageContext>();
  let settings = h.settings.get();

  const svg = (d: string, size = 14) => {
    const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    s.setAttribute('viewBox', '0 0 24 24');
    s.setAttribute('width', String(size));
    s.setAttribute('height', String(size));
    s.setAttribute('aria-hidden', 'true');
    s.innerHTML = `<path fill="currentColor" d="${d}"/>`;
    return s;
  };
  const ICON = {
    text: 'M4 6.75A.75.75 0 0 1 4.75 6h14.5a.75.75 0 0 1 0 1.5H4.75A.75.75 0 0 1 4 6.75Zm0 5A.75.75 0 0 1 4.75 11h14.5a.75.75 0 0 1 0 1.5H4.75A.75.75 0 0 1 4 11.75Zm.75 4.25a.75.75 0 0 0 0 1.5h9.5a.75.75 0 0 0 0-1.5h-9.5Z',
    copy: 'M8 4.75C8 3.78 8.78 3 9.75 3h8.5c.97 0 1.75.78 1.75 1.75v10.5c0 .97-.78 1.75-1.75 1.75h-8.5C8.78 17 8 16.22 8 15.25V4.75Zm1.75-.25a.25.25 0 0 0-.25.25v10.5c0 .14.11.25.25.25h8.5c.14 0 .25-.11.25-.25V4.75a.25.25 0 0 0-.25-.25h-8.5ZM5.5 7.75a.75.75 0 0 0-1.5 0v11.5C4 20.22 4.78 21 5.75 21h8.5a.75.75 0 0 0 0-1.5h-8.5a.25.25 0 0 1-.25-.25V7.75Z',
    chevron: 'M6.47 9.47a.75.75 0 0 1 1.06 0L12 13.94l4.47-4.47a.75.75 0 1 1 1.06 1.06l-5 5a.75.75 0 0 1-1.06 0l-5-5a.75.75 0 0 1 0-1.06Z',
    retry: 'M12 4.5a7.5 7.5 0 1 0 7.36 8.94.75.75 0 1 1 1.47.29A9 9 0 1 1 18 5.64V3.75a.75.75 0 0 1 1.5 0v4.5a.75.75 0 0 1-.75.75h-4.5a.75.75 0 0 1 0-1.5h2.85A7.48 7.48 0 0 0 12 4.5Z',
    gear: 'M10.4 2.6a1.6 1.6 0 0 1 3.2 0l.14.83a7.3 7.3 0 0 1 1.77.73l.69-.49a1.6 1.6 0 0 1 2.26 2.26l-.49.69c.32.55.57 1.15.73 1.77l.83.14a1.6 1.6 0 0 1 0 3.2l-.83.14a7.3 7.3 0 0 1-.73 1.77l.49.69a1.6 1.6 0 0 1-2.26 2.26l-.69-.49a7.3 7.3 0 0 1-1.77.73l-.14.83a1.6 1.6 0 0 1-3.2 0l-.14-.83a7.3 7.3 0 0 1-1.77-.73l-.69.49a1.6 1.6 0 0 1-2.26-2.26l.49-.69a7.3 7.3 0 0 1-.73-1.77l-.83-.14a1.6 1.6 0 0 1 0-3.2l.83-.14c.16-.62.41-1.22.73-1.77l-.49-.69A1.6 1.6 0 0 1 6.9 3.67l.69.49a7.3 7.3 0 0 1 1.77-.73l.14-.83ZM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z',
  };

  function node<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, any> = {}, ...kids: (Node | string | null | false)[]) {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) {
      if (k === 'class') e.className = v;
      else if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
      else if (v != null && v !== false) e.setAttribute(k, String(v));
    }
    for (const kid of kids) if (kid) e.append(kid);
    return e;
  }

  // ---- transcription ----

  async function transcribe(ctx: MessageContext, force = false) {
    const key = ctx.attachment.key;
    if (state.get(key)?.status === 'loading') return;
    set(key, { status: 'loading', note: 'Starting…', text: '' });
    try {
      const audio_b64 = await h.attachments.read(ctx);
      const result = await h.backend.call<Result>('transcribe', { key, audio_b64, content_type: ctx.attachment.contentType, force });
      set(key, { status: 'done', result, expanded: true });
    } catch (e) {
      set(key, { status: 'error', error: (e as Error).message });
    }
  }

  h.backend.on('progress', (ev: { key: string; status?: string; partial?: string }) => {
    const s = state.get(ev.key);
    if (s?.status !== 'loading') return;
    set(ev.key, { ...s, note: ev.status ?? s.note, text: ev.partial ?? s.text });
  });

  function set(key: string, s: State) {
    state.set(key, s);
    roots.get(key)?.forEach(r => (r.isConnected ? render(r, key) : roots.get(key)!.delete(r)));
  }

  // Saved transcripts for newly shown messages, fetched in one batch.
  let lookup: Set<string> | null = null;
  function lookupSaved(key: string) {
    if (!lookup) {
      lookup = new Set();
      queueMicrotask(async () => {
        const keys = [...lookup!];
        lookup = null;
        try {
          const hits = await h.backend.call<Record<string, Result>>('cached', { keys });
          for (const [k, result] of Object.entries(hits)) {
            if ((state.get(k)?.status ?? 'idle') === 'idle') set(k, { status: 'done', result, expanded: settings.start_expanded !== false });
          }
        } catch {
          // No saved transcripts available; the pill still works.
        }
      });
    }
    lookup.add(key);
  }

  // ---- rendering ----

  const langName = (code?: string) => (code ? LANGS[code] ?? code.toUpperCase() : null);

  function iconButton(title: string, icon: string, onclick: (e: MouseEvent) => void) {
    return node('button', { type: 'button', class: 'transcribe-icon', title, 'aria-label': title, onclick }, svg(icon));
  }

  function render(root: HTMLElement, key: string) {
    const s = state.get(key) ?? { status: 'idle' };
    const ctx = contexts.get(root)!;
    root.dataset.status = s.status;
    root.replaceChildren();

    if (s.status === 'idle' || s.status === 'error') {
      root.append(
        node(
          'button',
          { type: 'button', class: 'transcribe-pill', onclick: () => transcribe(ctx) },
          svg(s.status === 'error' ? ICON.retry : ICON.text),
          s.status === 'error' ? 'Try again' : 'Transcribe',
        ),
      );
      if (s.status === 'error') root.append(node('div', { class: 'transcribe-error' }, s.error));
      return;
    }

    if (s.status === 'loading') {
      root.append(
        node(
          'div',
          { class: 'transcribe-text transcribe-text--live', dir: 'auto' },
          s.text || node('span', { class: 'transcribe-note' }, node('span', { class: 'transcribe-spinner' }), s.note),
        ),
      );
      return;
    }

    const { result: r, expanded } = s;
    const empty = !r.text;
    root.append(
      node(
        'div',
        { class: 'transcribe-head' },
        node(
          'button',
          { type: 'button', class: 'transcribe-toggle', 'aria-expanded': String(expanded), onclick: () => set(key, { ...s, expanded: !expanded }) },
          svg(ICON.text),
          'Transcript',
          node('span', { class: `transcribe-chev${expanded ? ' transcribe-chev--open' : ''}` }, svg(ICON.chevron)),
        ),
        node('span', { class: 'transcribe-spacer' }),
        expanded &&
          !empty &&
          iconButton('Copy transcript', ICON.copy, async e => {
            const b = e.currentTarget as HTMLElement;
            await navigator.clipboard.writeText(r.text);
            b.classList.add('transcribe-icon--done');
            setTimeout(() => b.classList.remove('transcribe-icon--done'), 1200);
          }),
        expanded && iconButton('Transcribe again with current settings', ICON.retry, () => transcribe(ctx, true)),
        // Signal hides its nav bar in narrow windows, so settings are reachable from here too.
        expanded && iconButton('Transcription settings (Ctrl+Shift+T)', ICON.gear, () => h.ui.openSettings()),
      ),
    );
    if (!expanded) return;
    root.append(node('div', { class: 'transcribe-text', dir: 'auto' }, empty ? node('em', { class: 'transcribe-note' }, 'No speech detected') : r.text));
    // No language for empty results (Whisper still guesses one), and "translated" only if it was.
    const lang = !empty ? langName(r.language) : null;
    const bits = [
      r.online ? `via ${r.online}` : r.model,
      r.task === 'translate' && lang && r.language !== 'en' ? `translated from ${lang}` : lang,
    ].filter(Boolean);
    if (bits.length) root.append(node('div', { class: 'transcribe-meta' }, bits.join(' · ')));
  }

  // ---- mounting ----

  const io = new IntersectionObserver(
    entries => {
      for (const en of entries) {
        if (!en.isIntersecting) continue;
        const root = en.target as HTMLElement;
        io.unobserve(root);
        const ctx = contexts.get(root);
        const mode = settings.auto_transcribe;
        if (!ctx || mode === 'off' || (state.get(ctx.attachment.key)?.status ?? 'idle') !== 'idle') continue;
        if (mode === 'all' || ctx.incoming) transcribe(ctx);
      }
    },
    { threshold: 0.6 },
  );

  const deco = h.messages.decorate({
    kind: 'audio',
    match: ctx => !!settings.all_audio || ctx.attachment.isVoiceNote,
    mount(ctx) {
      const key = ctx.attachment.key;
      const root = node('div', { class: 'transcribe-root' });
      contexts.set(root, ctx);
      if (!roots.has(key)) roots.set(key, new Set());
      roots.get(key)!.add(root);
      if (!state.has(key)) {
        state.set(key, { status: 'idle' });
        lookupSaved(key);
      }
      render(root, key);
      io.observe(root);
      return root;
    },
  });

  h.settings.onChange(next => {
    const remount = next.all_audio !== settings.all_audio;
    // Turning remembering off forgets what was shown, once; later changes leave transcripts alone.
    const forget = settings.cache_transcripts !== false && next.cache_transcripts === false;
    settings = next;
    if (forget) for (const [k, s] of state) if (s.status === 'done') state.set(k, { status: 'idle' });
    if (remount || forget) deco.refresh();
  });

  const hotkey = (e: KeyboardEvent) => {
    if (e.ctrlKey && e.shiftKey && !e.altKey && e.code === 'KeyT') {
      e.preventDefault();
      h.ui.openSettings();
    }
  };
  document.addEventListener('keydown', hotkey, true);

  h.ui.css(`
    .transcribe-root { margin-top: 8px; font-size: 13px; line-height: 18px; color: inherit; }
    .transcribe-pill { display: inline-flex; align-items: center; gap: 6px; height: 26px; padding: 0 10px 0 8px; border: none;
      border-radius: 13px; background: color-mix(in srgb, currentColor 14%, transparent); color: inherit; font: inherit;
      font-size: 12px; font-weight: 500; cursor: pointer; transition: background .15s; }
    .transcribe-pill:hover { background: color-mix(in srgb, currentColor 22%, transparent); }
    .transcribe-pill:focus-visible, .transcribe-icon:focus-visible, .transcribe-toggle:focus-visible { outline: 2px solid var(--axo-color-border-focused-outer, #2c6bed); outline-offset: 1px; }
    .transcribe-head { display: flex; align-items: center; gap: 2px; margin: -2px 0 2px; }
    .transcribe-toggle { display: inline-flex; align-items: center; gap: 5px; padding: 2px 4px 2px 0; border: none; background: none;
      color: inherit; opacity: .75; font: inherit; font-size: 12px; font-weight: 600; cursor: pointer; }
    .transcribe-toggle:hover { opacity: 1; }
    .transcribe-chev { display: inline-flex; transform: rotate(-90deg); transition: transform .15s; }
    .transcribe-chev--open { transform: none; }
    .transcribe-spacer { flex: 1; }
    .transcribe-icon { display: inline-flex; padding: 4px; border: none; border-radius: 6px; background: none; color: inherit;
      opacity: .6; cursor: pointer; }
    .transcribe-icon:hover { opacity: 1; background: color-mix(in srgb, currentColor 12%, transparent); }
    .transcribe-icon--done { opacity: 1; color: var(--axo-color-label-affirmative, #4caf50); }
    .transcribe-text { white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; cursor: text; }
    .transcribe-text--live { opacity: .85; }
    .transcribe-note { display: inline-flex; align-items: center; gap: 8px; opacity: .7; font-style: normal; }
    .transcribe-meta { margin-top: 4px; font-size: 11px; opacity: .55; }
    .transcribe-error { margin-top: 6px; font-size: 12px; opacity: .8; }
    .transcribe-spinner { width: 12px; height: 12px; border-radius: 50%; border: 2px solid currentColor; border-right-color: transparent;
      animation: transcribe-spin .8s linear infinite; }
    @keyframes transcribe-spin { to { transform: rotate(360deg); } }
  `);

  return {
    dispose() {
      io.disconnect();
      document.removeEventListener('keydown', hotkey, true);
    },
  };
});
