import { beforeEach, describe, expect, it, vi } from 'vitest';
import * as dom from '../src/dom';
import { flush, resetDom } from './helpers';

beforeEach(resetDom);

const key = (target: Element, k: string) => target.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true }));

describe('el', () => {
  it('sets classes, attributes, listeners and children, skipping empty ones', () => {
    const onclick = vi.fn();
    const e = dom.el('div', { class: 'a b', id: 'x', hidden: true, title: null, draggable: false, onclick }, 'text', null, false, [
      dom.el('span', {}, 'nested'),
      undefined,
    ]);
    expect(e.className).toBe('a b');
    expect(e.id).toBe('x');
    expect(e.hasAttribute('hidden')).toBe(true);
    expect(e.hasAttribute('title') || e.hasAttribute('draggable')).toBe(false);
    expect(e.textContent).toBe('textnested');
    e.click();
    expect(onclick).toHaveBeenCalledOnce();
  });
});

describe('row and section', () => {
  it('builds Signal’s list markup with accessible labels', () => {
    const r = dom.row({ label: 'Theme', description: 'Pick one', trailing: dom.el('i', {}, 'T'), accessory: dom.el('b', {}, 'A') });
    const label = r.querySelector('.axo-item-label')!;
    expect(r.getAttribute('role')).toBe('listitem');
    expect(r.getAttribute('aria-labelledby')).toBe(label.id);
    expect(r.getAttribute('aria-describedby')).toBe(r.querySelector('.axo-item-description')!.id);
    expect(r.querySelector('.axo-item-trailing')!.textContent).toBe('T');
    expect(r.querySelector('.axo-item-accessory')!.textContent).toBe('A');
    expect(r.querySelector('.hm-row-button')).toBeNull();
  });

  it('a clickable row gets a full-size button labelled by the row', () => {
    const onClick = vi.fn();
    const r = dom.row({ label: 'Open', onClick, disabled: true });
    const b = r.querySelector('.hm-row-button') as HTMLButtonElement;
    expect(b.getAttribute('aria-labelledby')).toBe(r.querySelector('.axo-item-label')!.id);
    expect(r.classList.contains('axo-item-root-disabled')).toBe(true);
    expect(r.hasAttribute('aria-describedby')).toBe(false);
    b.click();
    expect(onClick).toHaveBeenCalledOnce();
  });

  it('sections are labelled by their title and may have a footnote', () => {
    const s = dom.section('Privacy', [dom.row({ label: 'x' })], 'Footnote');
    expect(s.getAttribute('aria-labelledby')).toBe(s.querySelector('h2')!.id);
    expect(s.querySelector('[role=list]')!.children).toHaveLength(1);
    expect(s.querySelector('.hm-footnote')!.textContent).toBe('Footnote');
    expect(dom.section(null, []).hasAttribute('aria-labelledby')).toBe(false);
  });
});

describe('toggle', () => {
  const state = (t: HTMLElement) => [t.getAttribute('aria-checked'), t.dataset.state];

  it('flips and reports the new value', async () => {
    const onChange = vi.fn();
    const t = dom.toggle(false, onChange, 'Remember');
    expect(t.getAttribute('aria-label')).toBe('Remember');
    expect(state(t)).toEqual(['false', 'unchecked']);
    t.click();
    expect(onChange).toHaveBeenCalledWith(true);
    expect(state(t)).toEqual(['true', 'checked']);
  });

  it('reverts if the change is refused or fails', async () => {
    const refused = dom.toggle(true, () => false);
    refused.click();
    await flush();
    expect(state(refused)).toEqual(['true', 'checked']);

    const failed = dom.toggle(false, async () => {
      throw new Error('host down');
    });
    failed.click();
    await flush();
    expect(state(failed)).toEqual(['false', 'unchecked']);
  });

  it('does not let the click select the row behind it', () => {
    const rowClick = vi.fn();
    const r = dom.el('div', { onclick: rowClick }, dom.toggle(false, () => {}));
    (r.firstElementChild as HTMLElement).click();
    expect(rowClick).not.toHaveBeenCalled();
  });
});

describe('select', () => {
  const opts: [string, string][] = [
    ['tiny', 'Tiny'],
    ['small', 'Small'],
    ['large', 'Large'],
  ];
  const menu = () => document.querySelector('.hm-menu');
  const options = () => [...document.querySelectorAll<HTMLElement>('.hm-menu [role=option]')];

  function mount(onChange: (v: string) => unknown = () => {}, value = 'small') {
    const s = dom.select(opts, value, onChange, 'Model');
    document.body.append(s);
    return s;
  }

  it('shows the current choice and opens a menu with it checked and focused', () => {
    const s = mount();
    expect(s.textContent).toContain('Small');
    expect(s.getAttribute('aria-expanded')).toBe('false');
    s.click();
    expect(s.getAttribute('aria-expanded')).toBe('true');
    expect(options().map(o => [o.querySelector('.truncate')!.textContent, o.getAttribute('aria-selected')])).toEqual([
      ['Tiny', 'false'],
      ['Small', 'true'],
      ['Large', 'false'],
    ]);
    expect(document.activeElement).toBe(options()[1]);
    expect(options()[1].querySelector('.axo-symbol-glyph')).not.toBeNull();
    expect(menu()!.getAttribute('aria-label')).toBe('Model');
  });

  it('choosing an option closes the menu, shows it, and reports it', async () => {
    const onChange = vi.fn();
    const s = mount(onChange);
    s.click();
    options()[2].click();
    expect(menu()).toBeNull();
    expect(s.textContent).toContain('Large');
    expect(onChange).toHaveBeenCalledWith('large');
    expect(document.activeElement).toBe(s);
  });

  it('choosing the current option does nothing', () => {
    const onChange = vi.fn();
    const s = mount(onChange);
    s.click();
    options()[1].click();
    expect(onChange).not.toHaveBeenCalled();
  });

  it('reverts if the change is refused or fails', async () => {
    const refused = mount(() => false);
    refused.click();
    options()[0].click();
    await flush();
    expect(refused.textContent).toContain('Small');

    const failed = mount(() => Promise.reject(new Error('no')));
    failed.click();
    options()[2].click();
    await flush();
    expect(failed.textContent).toContain('Small');
    // And the reverted value is what the menu checks next time.
    failed.click();
    expect(options().find(o => o.getAttribute('aria-selected') === 'true')!.textContent).toContain('Small');
  });

  it('works from the keyboard', () => {
    const onChange = vi.fn();
    const s = mount(onChange);
    key(s, 'ArrowDown');
    expect(menu()).not.toBeNull();
    const m = menu()!;
    key(m, 'ArrowDown');
    expect(document.activeElement).toBe(options()[2]);
    key(m, 'ArrowDown');
    expect(document.activeElement).toBe(options()[0]); // wraps around
    key(m, 'ArrowUp');
    expect(document.activeElement).toBe(options()[2]);
    key(m, 'Home');
    expect(document.activeElement).toBe(options()[0]);
    key(m, 'End');
    key(m, 'Enter');
    expect(onChange).toHaveBeenCalledWith('large');
    expect(menu()).toBeNull();
  });

  it('Escape closes without changing; Tab closes too', () => {
    const onChange = vi.fn();
    const s = mount(onChange);
    s.click();
    key(menu()!, 'ArrowDown');
    key(menu()!, 'Escape');
    expect(menu()).toBeNull();
    expect(document.activeElement).toBe(s);
    s.click();
    key(menu()!, 'Tab');
    expect(menu()).toBeNull();
    expect(onChange).not.toHaveBeenCalled();
  });

  it('closes on a click elsewhere, a second click, resize or blur', () => {
    const s = mount();
    s.click();
    document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    expect(menu()).toBeNull();
    s.click();
    s.click();
    expect(menu()).toBeNull();
    s.click();
    window.dispatchEvent(new Event('resize'));
    expect(menu()).toBeNull();
    s.click();
    window.dispatchEvent(new Event('blur'));
    expect(menu()).toBeNull();
  });

  it('a pointer inside the menu does not close it', () => {
    const s = mount();
    s.click();
    options()[0].dispatchEvent(new Event('pointerdown', { bubbles: true }));
    expect(menu()).not.toBeNull();
  });

  it('shows an unknown saved value as-is rather than hiding it', () => {
    expect(dom.select(opts, 'custom', () => {}).textContent).toContain('custom');
  });

  it('segmented settings use the same control', () => {
    expect(dom.segmented).toBe(dom.select);
  });
});

describe('inputs and buttons', () => {
  it('buttons use Signal’s classes and pass the event', () => {
    const onClick = vi.fn();
    const b = dom.button('Clear', onClick, 'subtle-destructive', 'md');
    expect(b.className).toBe('axo-button axo-button-subtle-destructive axo-button-md axo-button-fit');
    expect(b.textContent).toBe('Clear');
    b.click();
    expect(onClick.mock.calls[0][0]).toBeInstanceOf(MouseEvent);
  });

  it('fields wrap an input in Signal’s text field', () => {
    const i = dom.input('number', '3', { min: 0, 'aria-label': 'Threads' });
    expect(i.value).toBe('3');
    expect(i.getAttribute('aria-label')).toBe('Threads');
    const f = dom.field(i, 'hm-field--number');
    expect(f.className).toContain('Input__container');
    expect(f.className).toContain('hm-field--number');
    expect(f.firstElementChild).toBe(i);
  });
});

describe('dialogs', () => {
  it('resolves with what the dialog chooses, and restores focus', async () => {
    const before = dom.el('button', {}, 'before');
    document.body.append(before);
    before.focus();
    const p = dom.confirmDialog('Clear?', 'Deletes them.', 'Clear', true);
    const d = document.querySelector('[role=dialog]')!;
    expect(d.getAttribute('aria-modal')).toBe('true');
    expect(d.getAttribute('aria-label')).toBe('Clear?');
    expect(document.activeElement!.textContent).toBe('Cancel'); // the safe choice has focus
    const ok = [...d.querySelectorAll('button')].find(b => b.textContent === 'Clear')!;
    expect(ok.className).toContain('strong-destructive');
    ok.click();
    await expect(p).resolves.toBe(true);
    expect(document.querySelector('.hm-overlay')).toBeNull();
    expect(document.activeElement).toBe(before);
  });

  it('Escape and clicking outside fall back to the safe answer', async () => {
    const p1 = dom.confirmDialog('A', 'b', 'OK');
    key(document.body, 'Escape');
    await expect(p1).resolves.toBe(false);

    const p2 = dom.confirmDialog('A', 'b', 'OK');
    (document.querySelector('.hm-overlay') as HTMLElement).click();
    await expect(p2).resolves.toBe(false);
  });

  it('clicks inside the card do not dismiss it', async () => {
    const p = dom.confirmDialog('A', 'b', 'OK');
    (document.querySelector('.hm-dialog p') as HTMLElement).click();
    expect(document.querySelector('.hm-overlay')).not.toBeNull();
    key(document.body, 'Escape');
    await p;
  });
});

describe('icons', () => {
  it('glyphs come from Signal’s icon font and are hidden from screen readers', () => {
    const g = dom.glyph(dom.GLYPHS.globe, 24);
    expect(g.className).toBe('axo-symbol-icon');
    expect(g.style.fontSize).toBe('24px');
    expect(g.querySelector('.axo-symbol-glyph')!.getAttribute('aria-hidden')).toBe('true');
    expect(g.textContent).toBe('');
  });

  it('the plugin icon is an outline SVG', () => {
    const svg = dom.pluginIcon(20);
    expect(svg.getAttribute('width')).toBe('20');
    expect(svg.getAttribute('aria-hidden')).toBe('true');
    expect(svg.querySelector('path')!.getAttribute('fill')).toBe('none');
  });
});
