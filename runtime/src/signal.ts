// Every dependency on Signal Desktop's markup and internals lives in this file. When a Signal
// update changes something, this is the only place to fix, and every plugin gets the fix.

export const SEL = {
  audio: '.module-message__audio-attachment',
  message: '[data-message-id]',
  navTabs: 'nav.NavTabs',
  settingsTab: '[data-testid="NavTabsItem--Settings"]',
  prefs: '.Preferences',
  prefsNav: '.Preferences__scroll-area',
};

const w = window as any;

/** Signal has finished starting up and drawn its main window. */
export const isReady = () => !!(w.reduxStore && document.querySelector(SEL.navTabs));

export const theme = (): 'light' | 'dark' => (document.body.classList.contains('dark-theme') ? 'dark' : 'light');

interface RawAttachment {
  contentType?: string;
  flags?: number;
  path?: string;
  version?: number;
  localKey?: string;
  size?: number;
  duration?: number;
  plaintextHash?: string;
  digest?: string;
}

interface RawMessage {
  id: string;
  type: string;
  sent_at?: number;
  timestamp?: number;
  attachments?: RawAttachment[];
}

const message = (id: string): RawMessage | undefined => w.reduxStore?.getState()?.conversations?.messagesLookup?.[id];

function audioAttachment(msg: RawMessage) {
  // Only attachments that are on disk; ones still downloading have no path yet.
  return msg.attachments?.find(a => (a.contentType || '').startsWith('audio/') && a.path);
}

export interface AudioContext {
  messageId: string;
  incoming: boolean;
  timestamp: number;
  attachment: { key: string; contentType: string; isVoiceNote: boolean; duration: number | null; size: number };
}

/** The message and audio attachment that a rendered audio element shows. */
export function audioContext(el: Element): AudioContext | null {
  const id = (el.closest(SEL.message) as HTMLElement | null)?.dataset.messageId;
  const msg = id ? message(id) : undefined;
  const att = msg && audioAttachment(msg);
  if (!msg || !att) return null;
  return {
    messageId: msg.id,
    incoming: msg.type === 'incoming',
    timestamp: msg.sent_at ?? msg.timestamp ?? 0,
    attachment: {
      key: att.plaintextHash || att.digest || `${msg.id}:${att.path}`,
      contentType: att.contentType || 'audio/aac',
      isVoiceNote: ((att.flags ?? 0) & 1) === 1,
      duration: typeof att.duration === 'number' ? att.duration : null,
      size: att.size ?? 0,
    },
  };
}

/** Decrypted bytes of a message's audio attachment, via Signal's own attachment:// protocol. */
export async function readAudio(messageId: string): Promise<Uint8Array> {
  const msg = message(messageId);
  const att = msg && audioAttachment(msg);
  if (!att?.path) throw new Error('This audio hasn’t finished downloading.');
  const path = att.path.split('\\').join('/');
  const url =
    `attachment://v${att.version || 1}/${path}?key=${encodeURIComponent(att.localKey || '')}` +
    `&size=${att.size}&contentType=${encodeURIComponent(att.contentType || '')}`;
  const res = await fetch(url);
  if (!res.ok) throw new Error(`Couldn’t read the attachment (${res.status}).`);
  return new Uint8Array(await res.arrayBuffer());
}

// ---- Settings ----

export const openSignalSettings = () => (document.querySelector(SEL.settingsTab) as HTMLElement | null)?.click();

/** The pane right of Settings' page list, where Signal draws the selected page. */
export const prefsPane = () => document.querySelector(SEL.prefs)?.children[1] as HTMLElement | undefined;

/** Signal's own page buttons, for cloning: they carry its current styling. */
export const prefsButtons = () =>
  [...document.querySelectorAll<HTMLButtonElement>(`${SEL.prefsNav} > button`)].filter(b => !b.dataset.harmonic);
