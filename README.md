<a name="top"></a>
[![Harmonic: local-first, encrypted plugins for Signal Desktop](docs/banner.svg)](#top)
[![CI](https://github.com/blakepennel/harmonic/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/blakepennel/harmonic/actions/workflows/ci.yml)
[![version](https://img.shields.io/badge/version-0.1.0-3A6EF0)](#top)
[![OS](https://img.shields.io/badge/OS-Windows%2C%20macOS%2C%20Linux-0078D4)](#install-windows)
[![mobile](https://img.shields.io/badge/mobile-in_progress-3DDC84)](#roadmap)
[![language](https://img.shields.io/badge/language-Rust%2C%20TypeScript-B7410E)](#layout)
[![plugins](https://img.shields.io/badge/plugin_backends-any_language-8957E5)](#writing-a-plugin)
[![storage](https://img.shields.io/badge/storage-AES--256--GCM-1F883D)](#about)
[![telemetry](https://img.shields.io/badge/telemetry-none-2EA043)](#about)
[![spec](https://img.shields.io/badge/spec-manifest_v1-1D76DB)](SPEC.md)
[![getting started](https://img.shields.io/badge/getting_started-guide-1D76DB)](#install-windows)
[![License](https://img.shields.io/badge/license-AGPL--3.0-blue)](LICENSE)

**Plugins for Signal Desktop that keep Signal's promises: everything runs on your device, everything a plugin saves is encrypted, and there's no telemetry.**

> [!NOTE]
> Harmonic is an independent project. It is not made by, endorsed by, or affiliated with Signal
> Messenger.

> [!WARNING]
> **Preview release (0.1).** Harmonic is used day to day only on Windows with Signal Desktop 8.x.
> The macOS and Linux builds compile and pass the test suite in CI, but nobody runs them daily
> yet. Harmonic extends Signal unofficially, so a Signal update can break plugins until Harmonic
> ships a fix. Your Signal account and messages are never at risk: Signal's files are never
> changed, and starting Signal from its own shortcut runs it without Harmonic.

## Table of Contents
- [About](#about)
- [Install (Windows)](#install-windows)
- [Layout](#layout)
- [Writing a plugin](#writing-a-plugin)
- [Development](#development)
- [Roadmap](#roadmap)
- [License](#license)

## About

**Harmonic** is an open standard for Signal Desktop plugins ([SPEC.md](SPEC.md)) and the
reference host that runs them. Its first plugin, **Voice Message Transcription**, adds a
Transcribe button to voice messages and turns speech into text on your own computer.

<p align="center">
  <img src="docs/screenshots/settings-plugins.png" alt="Settings, Plugins in Signal Desktop" width="49%">
  <img src="docs/screenshots/settings-transcribe.png" alt="The transcription plugin's settings" width="49%">
</p>

- **Signal's files are never touched.** Harmonic starts Signal with a loopback-only DevTools
  port, attaches to it, and adds plugins to the running window. Signal updates can't break the
  install, and uninstalling leaves Signal exactly as it was.
- **Settings live in Signal.** Plugins appear under **Settings → Plugins**, drawn with Signal's
  own components, icon font, and themes.
- **Local first.** Plugins run on your computer. The only downloads are the files a plugin
  declares up front (such as speech models), fetched by Harmonic and checked against pinned
  SHA-256 hashes.
- **Online services only with consent.** A plugin can offer an online option, but its requests go
  through Harmonic's network gate, and only after you allow that plugin to reach that exact
  server. You can revoke it any time in Settings.
- **Encrypted.** Plugin data is sealed with AES-256-GCM. The key is kept by the operating system
  (Windows Credential Manager, macOS Keychain, Linux Secret Service), the way Signal protects its
  own database key.
- **Multi-platform.** The host builds for Windows, macOS, and Linux, and on-device models use a
  single portable format, so the same plugins and model files carry over to mobile
  ([why](docs/inference-engine.md)).

## Install (Windows)

Needs [Signal Desktop](https://signal.org/download/), Rust, Node.js, and Python 3.10+.

```powershell
.\install.ps1
```

Then open Signal from the **Signal (Harmonic)** shortcut. Use `-NoAutostart` if you don't want
Signal to start with plugins at login. `.\uninstall.ps1` removes the shortcuts, and
`-RemoveData` also deletes settings, plugin data, and the encryption key.

Windows is the primary supported platform. macOS and Linux builds are produced and checked in CI,
with an installer to follow.

## Layout

| Folder | What |
|---|---|
| `host/` | Rust. Launches Signal, attaches, injects, runs plugin backends, the encrypted store, pinned downloads. |
| `runtime/` | TypeScript, injected into Signal. The plugin API and Settings → Plugins. Every Signal-specific selector lives in `runtime/src/signal.ts`. |
| `plugins/transcribe/` | Voice Message Transcription: TypeScript UI, Python backend. |
| `sdk/python/` | A small helper for Python backends, with protocol tests. |
| `docs/` | Design notes, such as the inference engine evaluation. |

## Writing a plugin

A plugin is a folder with a `plugin.json` manifest, an optional UI script, and an optional
backend in any language that speaks JSON-RPC over stdio. Settings are declared in the manifest,
and Harmonic draws their page in Signal's style. Start with [SPEC.md](SPEC.md), and use
`plugins/transcribe` as the worked example.

```js
Harmonic.register('my-plugin', h => {
  h.messages.decorate({
    kind: 'audio',
    mount(ctx) {
      const b = document.createElement('button');
      b.textContent = 'Do something';
      b.onclick = () => h.backend.call('work', { key: ctx.attachment.key });
      return b;
    },
  });
});
```

## Development

```powershell
npm --prefix runtime install
npm --prefix runtime run build        # runtime/dist/harmonic.js and plugins/*/ui.js
cargo build --manifest-path host/Cargo.toml
host\target\debug\harmonic.exe        # logs to the console and %APPDATA%\Harmonic\harmonic.log
```

The runtime is compiled into the host, so rebuild the host after changing it.

### Tests

Each part has its own suite, and CI runs all of them on Windows, macOS, and Linux.

```powershell
npm --prefix runtime test             # runtime and plugin UI, in a simulated Signal (Vitest + jsdom)
npm --prefix runtime run coverage     # the same, with a coverage report
cargo test --manifest-path host/Cargo.toml   # host; starts real Python backends, so needs Python
python -m unittest discover -s sdk/python/tests
python -m unittest discover -s plugins/transcribe/backend/tests
```

The host's tests never touch your OS keystore or network: they use a throwaway key, temporary
folders, and local mock servers. Python backends can be tested the same way with
`sdk/python/harmonic_testing.py`, a fake host that runs the backend as a real process.

### Against Signal's staging servers

Develop against a Signal-Desktop source checkout instead of your real Signal. Source builds talk
to Signal's staging servers, a separate set of accounts, and keep their data in
`Signal-development`. Harmonic then keeps its own data in `Harmonic-staging`.

```powershell
git clone https://github.com/signalapp/Signal-Desktop.git
cd Signal-Desktop; pnpm install --frozen-lockfile; pnpm run generate; cd ..
host\target\debug\harmonic.exe --signal-source Signal-Desktop
```

Link it to a staging phone app, such as Signal-Android's `playStagingDebug` build in an emulator.

## Roadmap

- **Mobile.** Signal's phone apps can't be extended from outside, so mobile support means a
  Harmonic build of Signal for iOS (first) and Android, with the same plugins and the same
  models.
- **Isolation.** Today all plugin UI scripts share one JavaScript world in Signal, and backends
  are ordinary processes, so registry review stands in for a sandbox. v0.2 plans per-plugin
  isolated worlds and OS sandboxes for backends.

Extending Signal through DevTools is unofficial. Harmonic keeps every dependency on Signal's
internals in one file, so a Signal update means one fix, but an update can still break a plugin
until that fix ships.

## License

AGPL-3.0 (see [LICENSE](LICENSE)). Contributions will need the [Contributor Agreement](CLA.md),
which is waiting on a legal review; until then, issues are welcome but pull requests can't be
accepted. See [CONTRIBUTING.md](CONTRIBUTING.md).
