// The network consent dialog (SPEC §5). Nothing leaves the device for a plugin endpoint until the
// user has allowed that endpoint to reach that exact host. "Don't allow" is the default.

import { button, dialog, el, glyph, GLYPHS, withAttr } from './dom';
import { plugins, pluginOp } from './host';

export function hasConsent(plugin: string, endpoint: string) {
  const info = plugins.get(plugin);
  const host = info?.endpoints[endpoint]?.host;
  return !!host && !!info?.consents.some(c => c.endpoint === endpoint && c.host === host);
}

const asked = new Map<string, Promise<boolean>>();

export function ensureConsent(plugin: string, endpoint: string): Promise<boolean> {
  if (hasConsent(plugin, endpoint)) return Promise.resolve(true);
  // One dialog per endpoint at a time, even if several requests need it.
  const k = `${plugin}\n${endpoint}`;
  if (!asked.has(k)) asked.set(k, ask(plugin, endpoint).finally(() => asked.delete(k)));
  return asked.get(k)!;
}

const list = (items: string[]) =>
  items.length <= 1 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items[items.length - 1]}`;

async function ask(plugin: string, endpoint: string): Promise<boolean> {
  const info = plugins.get(plugin);
  const decl = info?.manifest.permissions?.network?.endpoints.find(e => e.id === endpoint);
  const host = info?.endpoints[endpoint]?.host;
  if (!info || !decl) throw new Error(`${plugin} has no endpoint ${endpoint}`);
  if (!host) throw new Error('Set the service address in Settings → Plugins first.');
  const name = info.manifest.name;

  const allowed = await dialog<boolean>(
    close => [
      el('div', { class: 'hm-dialog-icon' }, glyph(GLYPHS.globe, 24)),
      el('h2', { class: 'type-title-small font-semibold' }, `Allow ${name} to contact ${host}?`),
      el(
        'p',
        { class: 'type-body-medium hm-dialog-body' },
        `To ${decl.purpose}, ${name} will send `,
        el('strong', {}, list(decl.data)),
        ' to ',
        el('strong', {}, host),
        '.',
      ),
      el(
        'ul',
        { class: 'type-body-small hm-risks' },
        el('li', {}, 'This leaves Signal’s end-to-end encryption. Whoever runs this service can read what is sent and may keep it.'),
        el('li', {}, 'Neither Signal nor Harmonic can control what happens to it there.'),
        el('li', {}, `You can turn this off any time in Settings → Plugins → ${name}.`),
      ),
      el(
        'div',
        { class: 'hm-dialog-actions' },
        withAttr(button('Don’t allow', () => close(false), 'strong-secondary', 'md'), 'data-autofocus'),
        // Only a real click counts: a script can't press Allow for the user.
        button('Allow', e => e.isTrusted && close(true), 'strong-primary', 'md'),
      ),
    ],
    false,
    `Allow ${name} to contact ${host}?`,
  );
  if (allowed) await pluginOp('consent.grant', plugin, { endpoint, host });
  return allowed;
}
