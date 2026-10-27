// Types for Harmonic plugin UI scripts (SPEC §7). Reference with:
//   /// <reference path="../../runtime/harmonic.d.ts" />

export {};

declare global {
  const Harmonic: HarmonicGlobal;

  interface HarmonicGlobal {
    readonly version: string;
    /** Registers a plugin's UI. `setup` runs once Signal and the host are ready. */
    register(id: string, setup: (h: HarmonicPlugin) => void | { dispose?(): void }): void;
  }

  type SettingValue = string | number | boolean | null;

  interface AttachmentInfo {
    /** Stable across re-renders and devices: use it as a cache key. */
    key: string;
    contentType: string;
    isVoiceNote: boolean;
    /** Seconds, when Signal knows it. */
    duration: number | null;
    size: number;
  }

  interface MessageContext {
    messageId: string;
    incoming: boolean;
    timestamp: number;
    attachment: AttachmentInfo;
  }

  interface Decorator {
    kind: 'audio';
    /** Skip messages this returns false for. */
    match?(ctx: MessageContext): boolean;
    /** Returns the element to show under the message. Called again whenever Signal re-renders it. */
    mount(ctx: MessageContext): HTMLElement;
  }

  interface HarmonicPlugin {
    readonly id: string;
    readonly manifest: any;
    settings: {
      /** Current settings. Secrets are never included. */
      get(): Record<string, SettingValue>;
      set(key: string, value: SettingValue): Promise<void>;
      onChange(fn: (settings: Record<string, SettingValue>) => void): () => void;
    };
    messages: {
      /** Adds UI to messages. Requires the `messages: ["read"]` permission. */
      decorate(d: Decorator): { refresh(): void; dispose(): void };
    };
    attachments: {
      /** Decrypted attachment bytes as base64. Requires `attachments` for that kind. */
      read(ctx: MessageContext): Promise<string>;
    };
    backend: {
      /**
       * Calls the plugin backend. If a request needs network consent the user hasn't given,
       * the consent dialog is shown and the call is retried once.
       */
      call<T = any>(method: string, params?: unknown): Promise<T>;
      on(event: string, fn: (data: any) => void): () => void;
    };
    network: {
      /** Asks for consent to an endpoint's current destination if needed. Resolves true if allowed. */
      ensureConsent(endpoint: string): Promise<boolean>;
    };
    store: {
      get<T = unknown>(key: string): Promise<T | null>;
      set(key: string, value: unknown): Promise<void>;
      clear(): Promise<void>;
    };
    ui: {
      /** Adds a stylesheet, removed when the plugin unloads. Prefix classes with your plugin id. */
      css(text: string): void;
      /** Opens this plugin's page in Signal Settings. */
      openSettings(): void;
      theme(): 'light' | 'dark';
    };
  }
}
