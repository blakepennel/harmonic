import { beforeEach, describe, expect, it, vi } from 'vitest';
import * as signal from '../src/signal';
import { installRedux, renderAudioMessage, renderSettings, resetDom, voiceNote } from './helpers';

beforeEach(resetDom);

describe('readiness and theme', () => {
  it('is ready once redux exists and the nav bar is drawn', () => {
    expect(signal.isReady()).toBe(false);
    installRedux([]);
    expect(signal.isReady()).toBe(false);
    document.body.innerHTML = '<nav class="NavTabs"></nav>';
    expect(signal.isReady()).toBe(true);
  });

  it('follows Signal’s theme class', () => {
    expect(signal.theme()).toBe('light');
    document.body.classList.add('dark-theme');
    expect(signal.theme()).toBe('dark');
  });
});

describe('audioContext', () => {
  it('describes a downloaded voice note', () => {
    installRedux([{ id: 'm1', type: 'incoming', sent_at: 1700, attachments: [{ contentType: 'image/png', path: 'x' }, voiceNote()] }]);
    expect(signal.audioContext(renderAudioMessage('m1'))).toEqual({
      messageId: 'm1',
      incoming: true,
      timestamp: 1700,
      attachment: { key: 'hash-1', contentType: 'audio/aac', isVoiceNote: true, duration: 4.5, size: 1234 },
    });
  });

  it('prefers a stable key: plaintext hash, then digest, then message and path', () => {
    installRedux([
      { id: 'a', attachments: [voiceNote({ plaintextHash: undefined, digest: 'dig' })] },
      { id: 'b', attachments: [voiceNote({ plaintextHash: undefined, digest: undefined, path: 'p/q' })] },
    ]);
    expect(signal.audioContext(renderAudioMessage('a'))?.attachment.key).toBe('dig');
    expect(signal.audioContext(renderAudioMessage('b'))?.attachment.key).toBe('b:p/q');
  });

  it('tells voice notes from audio files, and outgoing from incoming', () => {
    installRedux([{ id: 'f', type: 'outgoing', timestamp: 5, attachments: [voiceNote({ flags: 0, duration: undefined, size: undefined })] }]);
    const ctx = signal.audioContext(renderAudioMessage('f'))!;
    expect(ctx.incoming).toBe(false);
    expect(ctx.timestamp).toBe(5);
    expect(ctx.attachment).toMatchObject({ isVoiceNote: false, duration: null, size: 0 });
  });

  it('is null until the audio is on disk, and for unknown messages', () => {
    installRedux([{ id: 'dl', attachments: [voiceNote({ path: undefined })] }, { id: 'img', attachments: [{ contentType: 'image/jpeg', path: 'x' }] }]);
    expect(signal.audioContext(renderAudioMessage('dl'))).toBeNull();
    expect(signal.audioContext(renderAudioMessage('img'))).toBeNull();
    expect(signal.audioContext(renderAudioMessage('missing'))).toBeNull();
    expect(signal.audioContext(document.createElement('div'))).toBeNull();
  });

  it('copes with Signal not having loaded yet', () => {
    expect(signal.audioContext(renderAudioMessage('m1'))).toBeNull();
  });
});

describe('readAudio', () => {
  it('fetches the decrypted file through Signal’s attachment:// protocol', async () => {
    installRedux([{ id: 'm1', attachments: [voiceNote()] }]);
    const fetch = vi.fn(async () => new Response(new Uint8Array([1, 2, 3])));
    vi.stubGlobal('fetch', fetch);
    expect([...(await signal.readAudio('m1'))]).toEqual([1, 2, 3]);
    // Windows path separators become slashes; the key and type are URL-encoded.
    expect(fetch).toHaveBeenCalledWith('attachment://v2/ab/abcdef?key=k%2B%2F%3D&size=1234&contentType=audio%2Faac');
    vi.unstubAllGlobals();
  });

  it('defaults to version 1', async () => {
    installRedux([{ id: 'm1', attachments: [voiceNote({ version: undefined })] }]);
    const fetch = vi.fn(async () => new Response(''));
    vi.stubGlobal('fetch', fetch);
    await signal.readAudio('m1');
    expect((fetch.mock.calls[0] as unknown as [string])[0]).toMatch(/^attachment:\/\/v1\//);
    vi.unstubAllGlobals();
  });

  it('explains failures', async () => {
    installRedux([{ id: 'm1', attachments: [voiceNote()] }, { id: 'dl', attachments: [voiceNote({ path: undefined })] }]);
    await expect(signal.readAudio('dl')).rejects.toThrow(/hasn’t finished downloading/);
    await expect(signal.readAudio('nope')).rejects.toThrow(/hasn’t finished downloading/);
    vi.stubGlobal('fetch', async () => new Response('', { status: 404 }));
    await expect(signal.readAudio('m1')).rejects.toThrow('(404)');
    vi.unstubAllGlobals();
  });
});

describe('settings helpers', () => {
  it('finds the settings pane and Signal’s own page buttons', () => {
    expect(signal.prefsPane()).toBeUndefined();
    const { pane, nav } = renderSettings(['General', 'Privacy']);
    expect(signal.prefsPane()).toBe(pane);
    const ours = document.createElement('button');
    ours.dataset.harmonic = 'nav';
    nav.append(ours);
    expect(signal.prefsButtons().map(b => b.textContent)).toEqual(['General', 'Privacy']);
  });

  it('opens Settings with Signal’s own tab', () => {
    const tab = document.createElement('button');
    tab.dataset.testid = 'NavTabsItem--Settings';
    const click = vi.fn();
    tab.addEventListener('click', click);
    document.body.append(tab);
    signal.openSignalSettings();
    expect(click).toHaveBeenCalled();
    tab.remove();
    expect(() => signal.openSignalSettings()).not.toThrow();
  });
});
