import { beforeEach, describe, expect, it, vi } from 'vitest';
import { installRedux, renderAudioMessage, resetDom, voiceNote } from './helpers';

let decorate: typeof import('../src/decorate');

beforeEach(async () => {
  resetDom();
  vi.resetModules();
  decorate = await import('../src/decorate');
  installRedux([
    { id: 'voice', type: 'incoming', attachments: [voiceNote()] },
    { id: 'file', type: 'outgoing', attachments: [voiceNote({ flags: 0, plaintextHash: 'h2' })] },
    { id: 'pending', attachments: [voiceNote({ path: undefined, plaintextHash: 'h3' })] },
  ]);
});

const label = (text: string) => {
  const b = document.createElement('button');
  b.textContent = text;
  return b;
};
const decorations = (el: Element) => [...el.querySelectorAll('.hm-deco')].map(d => d.textContent);

describe('audio decorators', () => {
  it('mounts under each downloaded audio message with its context', () => {
    const voice = renderAudioMessage('voice');
    const file = renderAudioMessage('file');
    const mount = vi.fn((ctx: any) => label(ctx.messageId));
    decorate.addDecorator('p', { kind: 'audio', mount });
    expect(decorations(voice)).toEqual(['voice']);
    expect(decorations(file)).toEqual(['file']);
    expect(mount.mock.calls[0][0]).toMatchObject({ messageId: 'voice', incoming: true, attachment: { key: 'hash-1' } });
  });

  it('mounts once no matter how often Signal re-renders', () => {
    const voice = renderAudioMessage('voice');
    const mount = vi.fn(() => label('x'));
    decorate.addDecorator('p', { kind: 'audio', mount });
    decorate.scan();
    decorate.scan();
    expect(mount).toHaveBeenCalledTimes(1);
    expect(decorations(voice)).toEqual(['x']);
  });

  it('re-mounts when Signal replaces the message element', () => {
    renderAudioMessage('voice').parentElement!.remove();
    const mount = vi.fn(() => label('x'));
    decorate.addDecorator('p', { kind: 'audio', mount });
    const fresh = renderAudioMessage('voice');
    decorate.scan();
    expect(decorations(fresh)).toEqual(['x']);
  });

  it('waits for audio that is still downloading', () => {
    const pending = renderAudioMessage('pending');
    const mount = vi.fn(() => label('x'));
    decorate.addDecorator('p', { kind: 'audio', mount });
    expect(decorations(pending)).toEqual([]);
    (window as any).reduxStore.getState().conversations.messagesLookup.pending.attachments[0].path = 'now/here';
    decorate.scan();
    expect(decorations(pending)).toEqual(['x']);
  });

  it('skips messages that do not match until refreshed', () => {
    const voice = renderAudioMessage('voice');
    const file = renderAudioMessage('file');
    let wantFiles = false;
    const match = vi.fn((ctx: any) => wantFiles || ctx.attachment.isVoiceNote);
    const d = decorate.addDecorator('p', { kind: 'audio', match, mount: () => label('x') });
    decorate.scan();
    expect(decorations(file)).toEqual([]);
    expect(match).toHaveBeenCalledTimes(2); // not asked again on every scan
    wantFiles = true;
    d.refresh();
    expect(decorations(voice)).toEqual(['x']);
    expect(decorations(file)).toEqual(['x']);
  });

  it('several plugins decorate the same message independently', () => {
    const voice = renderAudioMessage('voice');
    decorate.addDecorator('a', { kind: 'audio', mount: () => label('A') });
    decorate.addDecorator('b', { kind: 'audio', mount: () => label('B') });
    expect(decorations(voice)).toEqual(['A', 'B']);
  });

  it('a failing plugin does not affect others', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const voice = renderAudioMessage('voice');
    const bad = vi.fn(() => {
      throw new Error('plugin bug');
    });
    decorate.addDecorator('bad', { kind: 'audio', mount: bad });
    decorate.addDecorator('good', { kind: 'audio', mount: () => label('ok') });
    decorate.scan();
    expect(decorations(voice)).toEqual(['ok']);
    expect(bad).toHaveBeenCalledTimes(1);
    expect(console.error).toHaveBeenCalled();
  });

  it('clicks inside plugin UI do not reach Signal', () => {
    const voice = renderAudioMessage('voice');
    const signalClick = vi.fn();
    voice.addEventListener('click', signalClick);
    decorate.addDecorator('p', { kind: 'audio', mount: () => label('x') });
    (voice.querySelector('.hm-deco button') as HTMLElement).click();
    expect(signalClick).not.toHaveBeenCalled();
  });

  it('dispose removes everything and stops mounting', () => {
    const voice = renderAudioMessage('voice');
    const d = decorate.addDecorator('p', { kind: 'audio', mount: () => label('x') });
    d.dispose();
    expect(decorations(voice)).toEqual([]);
    decorate.scan();
    expect(decorations(voice)).toEqual([]);
  });

  it('rejects unknown kinds', () => {
    expect(() => decorate.addDecorator('p', { kind: 'video' as any, mount: () => label('x') })).toThrow(/Unknown decorator kind/);
  });
});
