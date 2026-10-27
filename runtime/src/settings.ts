// Settings → Plugins: a page inside Signal's own Settings, drawn with its components.

import { ensureConsent } from './consent';
import { button, confirmDialog, el, field as textField, glyph, GLYPHS, input, pluginIcon, row, section, segmented, select, toggle } from './dom';
import * as host from './host';
import { openSignalSettings, prefsButtons, prefsPane, SEL } from './signal';
import type { PluginInfo, SettingField, SettingValue } from './types';

type Route = { view: 'list' } | { view: 'plugin'; id: string };

let page: HTMLElement | null = null;
let route: Route = { view: 'list' };
let pendingOpen: Route | null = null;
const watchedNavs = new WeakSet<Element>();

/** Keeps the Plugins entry in Settings' page list. Called on every DOM change. */
export function tick() {
  const nav = document.querySelector(SEL.prefsNav);
  if (nav && !nav.querySelector('[data-harmonic]')) addNavButton(nav);
  if (page && !page.isConnected) close();
  if (pendingOpen && prefsPane()) {
    const r = pendingOpen;
    pendingOpen = null;
    open(r);
  }
}

function addNavButton(nav: Element) {
  const base = prefsButtons().at(-1);
  if (!base) return;
  const b = base.cloneNode(false) as HTMLButtonElement;
  b.dataset.harmonic = 'nav';
  b.removeAttribute('aria-current');
  b.append(
    el('span', { class: 'axo-symbol-icon hm-nav-icon' }, pluginIcon(18)),
    el('span', { class: 'text-inherit forced-color-adjust-none' }, 'Plugins'),
  );
  b.addEventListener('click', () => open({ view: 'list' }));
  nav.append(b);
  if (!watchedNavs.has(nav)) {
    watchedNavs.add(nav);
    // Choosing one of Signal's own pages closes ours.
    nav.addEventListener('click', e => (e.target as Element).closest('button:not([data-harmonic])') && close(), true);
  }
}

export function open(r: Route) {
  const pane = prefsPane();
  if (!pane) {
    pendingOpen = r;
    openSignalSettings();
    return;
  }
  route = r;
  if (!page || !page.isConnected) {
    page = el('div', { class: 'hm-page bg-surface-primary' });
    pane.append(page);
  }
  document.querySelector(SEL.prefs)?.classList.add('hm-active');
  document.querySelector(`${SEL.prefsNav} > [data-harmonic]`)?.setAttribute('aria-current', 'page');
  render();
}

export function close() {
  page?.remove();
  page = null;
  document.querySelector(SEL.prefs)?.classList.remove('hm-active');
  document.querySelector(`${SEL.prefsNav} > [data-harmonic]`)?.removeAttribute('aria-current');
}

export function remove() {
  close();
  document.querySelectorAll(`${SEL.prefsNav} > [data-harmonic]`).forEach(b => b.remove());
}

host.onInfo(id => {
  if (page && (route.view === 'list' || id === null || route.id === id)) render();
});

function render() {
  if (!page) return;
  const scroll = page.querySelector('.hm-scroll');
  const top = scroll?.scrollTop ?? 0;
  const info = route.view === 'plugin' ? host.plugins.get(route.id) : undefined;
  const title = info ? info.manifest.name : 'Plugins';
  const body = info ? pluginPage(info) : listPage();
  page.replaceChildren(
    el(
      'header',
      { class: 'hm-header' },
      info &&
        el(
          'button',
          { type: 'button', class: 'hm-back focus-visible:axo-focus-ring', 'aria-label': 'Back to plugins', onclick: () => open({ view: 'list' }) },
          glyph(GLYPHS.back, 20),
        ),
      el('h1', { class: 'hm-title truncate text-center type-title-small font-semibold text-primary' }, title),
    ),
    el(
      'main',
      { class: 'hm-scroll' },
      el('div', { class: 'mx-auto w-full min-w-[320px] max-w-[750px] px-4 pt-2 pb-4' }, el('div', { class: 'flex flex-col gap-4' }, body)),
    ),
  );
  const s = page.querySelector('.hm-scroll');
  if (s) s.scrollTop = top;
}

function listPage() {
  const plugins = [...host.plugins.values()];
  return [
    section(
      'Installed',
      plugins.length
        ? plugins.map(p =>
            row({
              label: p.manifest.name,
              description: p.manifest.description,
              leading: pluginIcon(18),
              accessory: el('span', { class: 'hm-value' }, p.enabled ? '' : 'Off', glyph(GLYPHS.forward, 16)),
              onClick: () => open({ view: 'plugin', id: p.id }),
            }),
          )
        : [row({ label: 'No plugins installed', description: 'Put plugins in Harmonic’s plugins folder, then restart Signal.' })],
      'Plugins run on this computer. They aren’t made or reviewed by Signal.',
    ),
    section('Harmonic', [
      row({
        label: 'Reconnect after Signal updates',
        description: 'When Signal updates, or is opened from its own shortcut, restart it with plugins.',
        trailing: toggle(host.host.relaunch_after_update, v => host.setHost('relaunch_after_update', v), 'Reconnect after Signal updates'),
      }),
      row({ label: 'Version', accessory: el('span', { class: 'hm-value' }, `${host.host.version} · ${host.host.platform}`) }),
    ]),
  ];
}

const setSetting = (id: string, key: string, value: SettingValue) => host.pluginOp('settings.set', id, { key, value });

function visible(f: SettingField, s: Record<string, SettingValue>) {
  return Object.entries(f.visible_if ?? {}).every(([k, want]) => (Array.isArray(want) ? want.includes(s[k]) : s[k] === want));
}

function pluginPage(info: PluginInfo) {
  const m = info.manifest;
  const sections = new Map<string, HTMLElement[]>();
  for (const f of m.settings ?? []) {
    if (!visible(f, info.settings)) continue;
    const name = f.section ?? 'Settings';
    if (!sections.has(name)) sections.set(name, []);
    sections.get(name)!.push(field(info, f));
  }
  return [
    section(null, [
      row({
        label: `Use ${m.name}`,
        description: m.description,
        trailing: toggle(info.enabled, v => host.pluginOp('plugin.enable', info.id, { enabled: v }), `Use ${m.name}`),
      }),
    ]),
    ...[...sections].map(([name, rows]) => section(name, rows)),
    networkSection(info),
    section('Permissions', permissionRows(info)),
    aboutSection(info),
  ];
}

function field(info: PluginInfo, f: SettingField): HTMLElement {
  const id = info.id;
  const value = info.settings[f.key] ?? f.default ?? null;
  const base = { label: f.label, description: f.description };
  const opts = (f.options ?? []).map(([v, label]) => [String(v), label] as [string, string]);
  // Option values keep their JSON type (5 stays a number).
  const typed = (v: string) => (f.options ?? []).find(o => String(o[0]) === v)?.[0] ?? v;

  switch (f.type) {
    case 'toggle':
      return row({ ...base, trailing: toggle(!!value, v => setSetting(id, f.key, v), f.label) });
    case 'segmented':
      return row({ ...base, trailing: segmented(opts, String(value), v => setSetting(id, f.key, typed(v)), f.label) });
    case 'select': {
      const s = select(
        opts,
        String(value),
        async v => {
          const network = (f.options ?? []).find(o => String(o[0]) === v)?.[2]?.network;
          // Ask now if we already know where it would go; otherwise on the first request.
          if (network && info.endpoints[network]?.host && !(await ensureConsent(id, network))) {
            return false;
          }
          await setSetting(id, f.key, typed(v));
        },
        f.label,
      );
      return row({ ...base, trailing: s });
    }
    case 'number': {
      const n = input('number', String(value ?? ''), { min: f.min, max: f.max, 'aria-label': f.label });
      n.addEventListener('change', () => {
        const v = Math.min(f.max ?? Infinity, Math.max(f.min ?? -Infinity, Number(n.value) || 0));
        n.value = String(v);
        setSetting(id, f.key, v);
      });
      return row({ ...base, trailing: textField(n, 'hm-field--number') });
    }
    case 'text': {
      const t = input('text', String(value ?? ''), { placeholder: f.placeholder ?? '', spellcheck: 'false', 'aria-label': f.label });
      t.addEventListener('change', () => setSetting(id, f.key, t.value.trim()));
      return row({ ...base, below: textField(t) });
    }
    case 'secret': {
      const saved = info.secrets_set.includes(f.key);
      const t = input('password', '', {
        placeholder: saved ? 'Saved — type to replace' : f.placeholder ?? '',
        autocomplete: 'off',
        'aria-label': f.label,
      });
      t.addEventListener('change', () => t.value && host.pluginOp('secrets.set', id, { key: f.key, value: t.value }));
      const clear = saved && button('Remove', () => host.pluginOp('secrets.set', id, { key: f.key, value: null }), 'subtle-destructive');
      return row({ ...base, below: el('div', { class: 'hm-inline hm-inline--wide' }, textField(t), clear) });
    }
    case 'action': {
      const status = el('span', { class: 'hm-value', 'aria-live': 'polite' });
      const run = async () => {
        if (f.confirm && !(await confirmDialog(f.label, f.confirm, f.label, true))) return;
        status.textContent = '…';
        try {
          const r = await host.call('backend.call', { plugin: id, method: f.method, params: {} });
          status.textContent = typeof r === 'string' ? r : 'Done';
        } catch (e) {
          status.textContent = (e as Error).message;
        }
      };
      return row({ ...base, trailing: el('div', { class: 'hm-inline' }, status, button(f.button ?? 'Run', run)) });
    }
  }
}

function networkSection(info: PluginInfo) {
  const decls = info.manifest.permissions?.network?.endpoints ?? [];
  if (!decls.length) return null;
  const rows = decls.flatMap(d => {
    const current = info.endpoints[d.id]?.host;
    const grants = info.consents.filter(c => c.endpoint === d.id);
    const allowed = grants.find(c => c.host === current);
    const what = listJoin(d.data);
    const main = row({
      label: d.purpose.charAt(0).toUpperCase() + d.purpose.slice(1),
      leading: glyph(GLYPHS.globe),
      description: !current
        ? `Sends ${what}. No service address is set.`
        : allowed
          ? `Allowed to send ${what} to ${current}.`
          : `Sends ${what} to ${current}. You’ll be asked first.`,
      trailing: allowed && button('Revoke', () => host.pluginOp('consent.revoke', info.id, { endpoint: d.id, host: current }), 'subtle-destructive'),
    });
    const older = grants
      .filter(c => c.host !== current)
      .map(c =>
        row({
          label: c.host,
          description: 'Allowed earlier. Not in use now.',
          trailing: button('Revoke', () => host.pluginOp('consent.revoke', info.id, { endpoint: d.id, host: c.host }), 'subtle-destructive'),
        }),
      );
    return [main, ...older];
  });
  return section('Online services', rows, 'Nothing is sent anywhere until you allow it. Revoking takes effect immediately.');
}

const listJoin = (items: string[]) =>
  items.length <= 1 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items[items.length - 1]}`;

function permissionRows(info: PluginInfo) {
  const p = info.manifest.permissions ?? {};
  const rows: [string, string, string][] = [];
  if (p.messages?.includes('read')) rows.push([GLYPHS.message, 'Message details', 'Sees whether messages on screen were sent or received.']);
  if (p.attachments?.length)
    rows.push([GLYPHS.audio, `${capitalize(listJoin(p.attachments))} attachments`, 'Reads them only when you or its settings ask it to.']);
  if (p.storage) rows.push([GLYPHS.lock, 'Encrypted storage', 'Saves its data on this computer, encrypted.']);
  if (p.downloads?.length) {
    const hosts = [...new Set(p.downloads.map(u => new URL(u).hostname))];
    rows.push([GLYPHS.download, 'Model downloads', `Fetches files it needs from ${listJoin(hosts)}, checked against pinned fingerprints.`]);
  }
  rows.push(
    p.network?.endpoints.length
      ? [GLYPHS.globe, 'Online services', 'Only after you allow each service.']
      : [GLYPHS.globe, 'No internet', 'Never sends anything off this computer.'],
  );
  if (info.manifest.backend) rows.push([GLYPHS.laptop, 'Helper program', 'Runs a program on this computer to do its work.']);
  return rows.map(([g, label, description]) => row({ leading: glyph(g), label, description }));
}

const capitalize = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

function aboutSection(info: PluginInfo) {
  const m = info.manifest;
  const value = (text: string) => el('span', { class: 'hm-value' }, text);
  return section('About', [
    row({ leading: glyph(GLYPHS.info), label: 'Version', accessory: value(m.version) }),
    !!m.authors?.length && row({ leading: glyph(GLYPHS.person), label: m.authors.length > 1 ? 'Authors' : 'Author', accessory: value(m.authors.join(', ')) }),
    m.license && row({ leading: glyph(GLYPHS.file), label: 'License', accessory: value(m.license) }),
  ]);
}
