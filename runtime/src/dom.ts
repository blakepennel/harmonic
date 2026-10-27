// Small DOM builders that reuse Signal's own Axo component classes, so Harmonic's pages look and
// theme like the rest of Settings. Markup copied from Signal's Settings (Desktop 8.x).

type Kid = Node | string | null | undefined | false | Kid[];

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attrs: Record<string, any> = {},
  ...kids: Kid[]
): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k === 'class') e.className = v;
    else if (k.startsWith('on') && typeof v === 'function') e.addEventListener(k.slice(2), v);
    else if (v !== false && v != null) e.setAttribute(k, v === true ? '' : String(v));
  }
  append(e, kids);
  return e;
}

function append(parent: Element, kids: Kid[]) {
  for (const k of kids) {
    if (Array.isArray(k)) append(parent, k);
    else if (k != null && k !== false) parent.append(k);
  }
}

export function icon(path: string, size = 18, outline = false) {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  s.setAttribute('viewBox', '0 0 24 24');
  s.setAttribute('width', String(size));
  s.setAttribute('height', String(size));
  s.setAttribute('aria-hidden', 'true');
  s.innerHTML = outline
    ? `<path fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" d="${path}"/>`
    : `<path fill="currentColor" d="${path}"/>`;
  return s;
}

/** Glyphs from Signal's own icon font (SignalSymbols), so icons match Signal's exactly. */
export const GLYPHS = {
  back: '\ue024', // chevron-[start]
  forward: '\ue025', // chevron-[end]
  chevronDown: '\ue027',
  check: '\ue180',
  globe: '\ue0b6',
  message: '\ue0a6',
  audio: '\ue01c',
  lock: '\ue041',
  laptop: '\ue0f4',
  info: '\ue03b',
  person: '\ue05d',
  file: '\ue034',
  download: '\ue0c8',
};

/** An icon from Signal's font, sized like Signal's own. */
export function glyph(char: string, size = 18) {
  return el('span', { class: 'axo-symbol-icon', style: `font-size: ${size}px` }, el('span', { 'aria-hidden': 'true', class: 'axo-symbol-glyph' }, char));
}

/**
 * SignalSymbols has no puzzle piece, so this one is drawn to its style: outline, 1.5px stroke
 * at 18px, rounded corners, filling the same box as its glyphs.
 */
export function pluginIcon(size = 18) {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  s.setAttribute('viewBox', '0 0 24 24');
  s.setAttribute('width', String(size));
  s.setAttribute('height', String(size));
  s.setAttribute('aria-hidden', 'true');
  s.innerHTML =
    // Scaled up to fill the box like Signal's glyphs; the stroke shrinks to compensate.
    '<path fill="none" stroke="currentColor" stroke-width="1.85" stroke-linejoin="round" transform="translate(12 12) scale(1.08) translate(-12.5 -11.5)" ' +
    'd="M10 2.75a2.25 2.25 0 0 0-2.25 2.25v.75H5.5A1.75 1.75 0 0 0 3.75 7.5v3.25H5a2.25 2.25 0 0 1 0 4.5H3.75v3.25c0 .97.78 1.75 1.75 1.75h3.25V19a2.25 2.25 0 0 1 4.5 0v1.25h3.25c.97 0 1.75-.78 1.75-1.75v-2.25H19a2.25 2.25 0 0 0 0-4.5h-.75V7.5c0-.97-.78-1.75-1.75-1.75h-2.25V5A2.25 2.25 0 0 0 12 2.75h-2Z"/>';
  return s;
}

let uid = 0;
export const newId = () => `hm-${++uid}`;

/** A titled group of rows, like Signal's settings sections. */
export function section(title: string | null, rows: Kid[], footer?: string) {
  const labelId = newId();
  return el(
    'section',
    { class: 'group/axo-list-root min-w-min', 'aria-labelledby': title ? labelId : null },
    title && el('div', { class: 'px-4 py-2' }, el('h2', { class: 'type-body-medium font-semibold', id: labelId }, title)),
    el(
      'div',
      { class: 'min-w-fit curved-2xl bg-surface-card p-1 shadow-elevation-0' },
      el('div', { class: 'axo-item-group axo-item-group-md', role: 'list' }, rows),
    ),
    footer && el('p', { class: 'hm-footnote type-body-small' }, footer),
  );
}

export interface RowOpts {
  label: string | Node;
  description?: string | Node | null;
  leading?: Node;
  /** Controls such as switches. */
  trailing?: Node | null;
  /** Value-like controls such as selects, or a chevron. */
  accessory?: Node | null;
  /** Wide controls such as text fields, shown full width under the description. */
  below?: Node | null;
  onClick?: () => void;
  disabled?: boolean;
}

/** One settings row (Axo "item"). */
export function row(o: RowOpts) {
  const labelId = newId();
  const descId = o.description ? newId() : null;
  return el(
    'div',
    {
      class: `relative! axo-item-root group${o.disabled ? ' axo-item-root-disabled' : ''}`,
      role: 'listitem',
      'aria-labelledby': labelId,
      'aria-describedby': descId,
    },
    el(
      'div',
      { class: 'axo-item-root-inner axo-item-root-secondary' },
      o.leading && el('div', { class: 'axo-item-leading' }, el('span', { class: 'axo-item-icon' }, o.leading)),
      el(
        'div',
        { class: 'axo-item-content' },
        el('div', { class: 'axo-item-label', id: labelId }, el('div', { class: 'axo-item-label-inner' }, o.label)),
        o.description && el('div', { class: 'axo-item-description', id: descId }, o.description),
        o.accessory && el('div', { class: 'axo-item-accessory' }, o.accessory),
        o.trailing && el('div', { class: 'axo-item-trailing' }, o.trailing),
        o.below && el('div', { class: 'hm-below' }, o.below),
        o.onClick &&
          el('button', {
            type: 'button',
            class: 'absolute inset-0 z-10 focus-visible:outline-none hm-row-button',
            'aria-labelledby': labelId,
            onclick: o.onClick,
          }),
      ),
    ),
  );
}

/** Signal's switch. `onChange` may return a promise; the switch reverts if it rejects or resolves false. */
export function toggle(checked: boolean, onChange: (on: boolean) => unknown, label?: string) {
  const btn = el('button', {
    type: 'button',
    role: 'switch',
    'aria-label': label ?? null,
    class:
      'group relative z-0 flex h-[18px] w-8 items-center rounded-full border border-secondary inset-shadow-on-color bg-primary data-disabled:bg-control not-data-disabled:active:bg-primary-pressed focus-visible:axo-focus-ring overflow-hidden',
  });
  btn.innerHTML =
    '<span class="absolute inset-y-0 w-5.5 rounded-s-full opacity-0 group-data-[state=checked]:opacity-100 -translate-x-3.5 group-data-[state=checked]:translate-x-0 rtl:translate-x-3.5 bg-accent transition-all duration-200 ease-out-cubic forced-colors:bg-[AccentColor]"></span>' +
    '<span class="hm-knob z-10 block size-4 rounded-full shadow-[#000]/12 shadow-[0.5px_0_0.5px_0.5px,-0.5px_0_0.5px_0.5px] bg-(--axo-color-label-primary-oncolor) transition-all duration-200 ease-out-cubic data-[state=checked]:translate-x-3.5 rtl:data-[state=checked]:-translate-x-3.5 forced-colors:border"></span>';
  const set = (on: boolean) => {
    const state = on ? 'checked' : 'unchecked';
    btn.setAttribute('aria-checked', String(on));
    btn.dataset.state = state;
    (btn.querySelector('.hm-knob') as HTMLElement).dataset.state = state;
  };
  set(checked);
  btn.addEventListener('click', async e => {
    e.stopPropagation();
    const next = btn.getAttribute('aria-checked') !== 'true';
    set(next);
    try {
      if ((await onChange(next)) === false) set(!next);
    } catch {
      set(!next);
    }
  });
  return btn;
}

/**
 * Signal's select: its combobox pill, and a menu drawn like its own (a native <select> would
 * pop up in Windows' colors). `onChange` may return false, or reject, to keep the old value.
 */
export function select(options: [string, string][], value: string, onChange: (v: string) => unknown, label?: string) {
  let current = value;
  const text = el('span', { class: 'flex-auto grow-0 truncate text-start' });
  const trigger = el(
    'button',
    {
      type: 'button',
      role: 'combobox',
      'aria-haspopup': 'listbox',
      'aria-expanded': 'false',
      'aria-label': label ?? null,
      class:
        'hm-combo group relative inline-flex items-center rounded-full text-start type-body-medium font-medium text-primary focus-visible:axo-focus-ring forced-colors:border bg-primary enabled:active:bg-primary-pressed',
    },
    el('div', { class: 'flex min-w-0 flex-1 py-[5px] ps-3' }, text),
    // Signal's own chevron glyph, from its icon font.
    el('span', { 'aria-hidden': 'true', class: 'ps-2 pe-2.5' }, glyph(GLYPHS.chevronDown, 14)),
  );
  const show = () => (text.textContent = options.find(o => o[0] === current)?.[1] ?? current);
  show();

  const choose = async (v: string) => {
    close();
    trigger.focus();
    if (v === current) return;
    const prev = current;
    current = v;
    show();
    try {
      if ((await onChange(v)) === false) throw 0;
    } catch {
      current = prev;
      show();
    }
  };

  let menu: HTMLElement | null = null;
  const onOutside = (e: Event) => {
    if (!menu?.contains(e.target as Node) && !trigger.contains(e.target as Node)) close();
  };
  function close() {
    menu?.remove();
    menu = null;
    trigger.setAttribute('aria-expanded', 'false');
    document.removeEventListener('pointerdown', onOutside, true);
    window.removeEventListener('blur', close);
    window.removeEventListener('resize', close);
    document.removeEventListener('scroll', onScroll, true);
  }
  const onScroll = (e: Event) => !menu?.contains(e.target as Node) && close();

  function open() {
    const items = options.map(([v, t]) =>
      el(
        'div',
        { role: 'option', class: 'hm-menu-item type-body-medium', 'aria-selected': String(v === current), tabindex: '-1', 'data-value': v, onclick: () => choose(v) },
        el('span', { class: 'hm-menu-check' }, v === current && glyph(GLYPHS.check, 16)),
        el('span', { class: 'truncate' }, t),
      ),
    );
    menu = el('div', { class: 'hm-menu', role: 'listbox', 'aria-label': label ?? null }, items);
    menu.addEventListener('keydown', e => {
      const i = items.indexOf(document.activeElement as HTMLDivElement);
      const go = (n: number) => items[(n + items.length) % items.length].focus();
      if (e.key === 'ArrowDown') go(i + 1);
      else if (e.key === 'ArrowUp') go(i - 1);
      else if (e.key === 'Home') go(0);
      else if (e.key === 'End') go(items.length - 1);
      else if (e.key === 'Enter' || e.key === ' ') i >= 0 && choose(items[i].dataset.value!);
      else if (e.key === 'Escape') {
        close();
        trigger.focus();
      } else if (e.key === 'Tab') close();
      else return;
      e.preventDefault();
      e.stopPropagation();
    });
    document.body.append(menu);

    // Below the trigger, right edges aligned; above it if there's no room below.
    const r = trigger.getBoundingClientRect();
    const m = menu.getBoundingClientRect();
    const below = r.bottom + 4 + m.height <= window.innerHeight - 8;
    menu.style.top = `${below ? r.bottom + 4 : Math.max(8, r.top - 4 - m.height)}px`;
    menu.style.left = `${Math.max(8, Math.min(r.right - m.width, window.innerWidth - m.width - 8))}px`;
    trigger.setAttribute('aria-expanded', 'true');
    (items.find(it => it.getAttribute('aria-selected') === 'true') ?? items[0])?.focus();

    document.addEventListener('pointerdown', onOutside, true);
    window.addEventListener('blur', close);
    window.addEventListener('resize', close);
    document.addEventListener('scroll', onScroll, true);
  }

  trigger.addEventListener('click', e => {
    e.stopPropagation();
    menu ? close() : open();
  });
  trigger.addEventListener('keydown', e => {
    if (!menu && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) {
      e.preventDefault();
      open();
    }
  });
  return trigger;
}

/** 2–4 short choices. Signal's settings use its dropdown for these too (Theme, Zoom level). */
export const segmented = select;

export function button(text: string, onClick: (e: MouseEvent) => unknown, variant = 'strong-secondary', size = 'sm') {
  return el(
    'button',
    { type: 'button', class: `axo-button axo-button-${variant} axo-button-${size} axo-button-fit`, onclick: onClick },
    el('span', { class: 'axo-button-inner' }, el('span', { class: 'axo-button-text' }, text)),
  );
}

export function input(type: string, value: string, attrs: Record<string, any> = {}) {
  return el('input', { type, value, class: 'Input__input', ...attrs });
}

/** Signal's text field around an input. */
export function field(input: HTMLInputElement, modifier = '') {
  return el('div', { class: `Input__container hm-field ${modifier}` }, input);
}

/** Modal dialog on top of Signal. Resolves with the value passed to `close`. */
export function dialog<T>(build: (close: (v: T) => void) => Node[], fallback: T, label: string): Promise<T> {
  return new Promise(resolve => {
    const prevFocus = document.activeElement as HTMLElement | null;
    const close = (v: T) => {
      overlay.remove();
      document.removeEventListener('keydown', onKey, true);
      prevFocus?.focus?.();
      resolve(v);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        close(fallback);
      }
    };
    const card = el('div', { class: 'hm-dialog bg-surface-primary text-primary', role: 'dialog', 'aria-modal': 'true', 'aria-label': label }, build(close));
    const overlay = el('div', { class: 'hm-overlay', onclick: (e: MouseEvent) => e.target === overlay && close(fallback) }, card);
    document.addEventListener('keydown', onKey, true);
    document.body.append(overlay);
    (card.querySelector('[data-autofocus]') as HTMLElement | null)?.focus();
  });
}

export function confirmDialog(title: string, body: string, ok: string, destructive = false) {
  return dialog<boolean>(
    close => [
      el('h2', { class: 'type-title-small font-semibold' }, title),
      el('p', { class: 'type-body-medium hm-dialog-body' }, body),
      el(
        'div',
        { class: 'hm-dialog-actions' },
        withAttr(button('Cancel', () => close(false), 'strong-secondary', 'md'), 'data-autofocus'),
        button(ok, () => close(true), destructive ? 'strong-destructive' : 'strong-primary', 'md'),
      ),
    ],
    false,
    title,
  );
}

export function withAttr<E extends Element>(e: E, name: string, value = '') {
  e.setAttribute(name, value);
  return e;
}
