import { beforeEach, describe, expect, it, vi } from 'vitest';
import { info, installHost, resetDom, type HostModule } from './helpers';

let host: HostModule;

beforeEach(async () => {
  resetDom();
  vi.resetModules();
  host = await import('../src/host');
});

describe('call', () => {
  it('fails clearly when Signal was not started by Harmonic', async () => {
    await expect(host.call('hello')).rejects.toThrow(/isn’t connected/);
  });

  it('sends one JSON payload per request with a fresh id', async () => {
    const reqs = installHost(host, req => ({ echo: req.op }));
    await expect(host.call('a', { x: 1 })).resolves.toEqual({ echo: 'a' });
    await expect(host.call('b')).resolves.toEqual({ echo: 'b' });
    expect(reqs[0]).toEqual({ id: expect.any(Number), op: 'a', x: 1 });
    expect(reqs[1].id).not.toBe(reqs[0].id);
  });

  it('matches replies to requests even out of order', async () => {
    const sent: any[] = [];
    window.__harmonicHost = (p: string) => void sent.push(JSON.parse(p));
    const a = host.call('a');
    const b = host.call('b');
    host.reply(sent[1].id, true, 'B');
    host.reply(sent[0].id, true, 'A');
    await expect(Promise.all([a, b])).resolves.toEqual(['A', 'B']);
  });

  it('turns failed replies into errors and ignores unknown or repeated ids', async () => {
    const sent: any[] = [];
    window.__harmonicHost = (p: string) => void sent.push(JSON.parse(p));
    const p = host.call('x');
    host.reply(999, true, 'stray');
    host.reply(sent[0].id, false, 'consent_required: nope');
    host.reply(sent[0].id, true, 'late duplicate');
    await expect(p).rejects.toThrow('consent_required: nope');
  });
});

describe('plugin info', () => {
  it('hello loads the host and every plugin', async () => {
    installHost(host, () => ({
      version: '0.1.0',
      platform: 'windows',
      host: { relaunch_after_update: false },
      plugins: [info('alpha'), info('beta')],
    }));
    await host.hello();
    expect(host.host).toEqual({ version: '0.1.0', platform: 'windows', relaunch_after_update: false });
    expect([...host.plugins.keys()]).toEqual(['alpha', 'beta']);
  });

  it('pluginOp publishes the updated info to listeners', async () => {
    const reqs = installHost(host, req => info(req.plugin, { settings: { k: req.value } }));
    const seen: (string | null)[] = [];
    const off = host.onInfo(id => seen.push(id));
    const r = await host.pluginOp('settings.set', 'alpha', { key: 'k', value: 2 });
    expect(reqs[0]).toMatchObject({ op: 'settings.set', plugin: 'alpha', key: 'k', value: 2 });
    expect(r.settings).toEqual({ k: 2 });
    expect(host.plugins.get('alpha')?.settings).toEqual({ k: 2 });
    expect(seen).toEqual(['alpha']);
    off();
    host.updatePlugin(info('alpha'));
    expect(seen).toEqual(['alpha']);
  });

  it('setHost saves, updates local state, and notifies with null', async () => {
    const reqs = installHost(host, () => null);
    const seen: (string | null)[] = [];
    host.onInfo(id => seen.push(id));
    await host.setHost('relaunch_after_update', false);
    expect(reqs[0]).toMatchObject({ op: 'host.set', key: 'relaunch_after_update', value: false });
    expect(host.host.relaunch_after_update).toBe(false);
    expect(seen).toEqual([null]);
  });

  it('setHost leaves local state alone if the host refuses', async () => {
    installHost(host, () => {
      throw new Error('disk full');
    });
    await expect(host.setHost('relaunch_after_update', false)).rejects.toThrow('disk full');
    expect(host.host.relaunch_after_update).toBe(true);
  });
});

describe('backend events', () => {
  it('delivers events by plugin and name only', () => {
    const a = vi.fn();
    const b = vi.fn();
    host.onEvent('alpha', 'progress', a);
    host.onEvent('beta', 'progress', b);
    host.event('alpha', 'progress', { pct: 50 });
    host.event('alpha', 'other', {});
    expect(a).toHaveBeenCalledExactlyOnceWith({ pct: 50 });
    expect(b).not.toHaveBeenCalled();
  });

  it('one failing handler does not stop the others', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const ok = vi.fn();
    host.onEvent('alpha', 'e', () => {
      throw new Error('bad handler');
    });
    host.onEvent('alpha', 'e', ok);
    host.event('alpha', 'e', 1);
    expect(ok).toHaveBeenCalledWith(1);
    expect(console.error).toHaveBeenCalled();
  });

  it('unsubscribes', () => {
    const fn = vi.fn();
    const off = host.onEvent('alpha', 'e', fn);
    off();
    host.event('alpha', 'e', 1);
    expect(fn).not.toHaveBeenCalled();
  });
});
