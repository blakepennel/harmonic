# Harmonic Plugin Specification, v0.1

Harmonic is an unofficial plugin system for Signal Desktop. It is not affiliated with or endorsed
by Signal Messenger LLC. This document defines what a Harmonic plugin is, what it may do, and how
it talks to the host. The words MUST, SHOULD, and MAY are used as in RFC 2119.

## 1. Principles

These come from Signal's own values. They decide anything the rest of the spec leaves open.

1. **Local only.** A plugin works entirely on the device. Its only network use is fetching the
   pinned files it declares under `downloads` (§5), through the host.
2. **Your data stays yours.** Anything a plugin derives from messages (transcripts, summaries,
   indexes) is as sensitive as the messages themselves. It MUST be stored only through the
   encrypted store (§6), never in plaintext files.
3. **No telemetry, no tracking, no ads.** Plugins MUST NOT collect analytics, crash reports, or
   usage data.
4. **Don't break Signal.** Plugins MUST NOT modify Signal's files or its database. If Signal's UI
   changes, a plugin MUST fail quietly instead of crashing Signal.
5. **Honest about access.** Every permission a plugin has is shown in Settings → Plugins, in
   plain words, drawn by Harmonic rather than the plugin, so it can't be watered down.
6. **Open source.** Plugins in the official registry MUST use an OSI-approved license that is
   compatible with AGPL-3.0.

## 2. How it works

```
 Signal Desktop (unmodified)
 ┌──────────────────────────────────────────────┐
 │ isolated world:  Harmonic runtime  ◄── plugin UI scripts (ui.js)
 └──────────────▲───────────────────────────────┘
                │ Chrome DevTools Protocol (127.0.0.1, random port)
 ┌──────────────┴───────────────────────────────┐
 │ Harmonic host: launcher, settings, encrypted store, pinned downloads
 └──────────────▲───────────────────────────────┘
                │ JSON-RPC 2.0 over stdio (one process per plugin, started on demand)
          plugin backends (any language)
```

- The **host** is a native process. It starts Signal with a loopback DevTools port, injects the
  runtime and the enabled plugins' UI scripts, owns all persistent state, and runs plugin
  backends.
- The **runtime** (`harmonic.js`) runs inside Signal's isolated world. It gives each plugin a
  narrow API (§7), keeps all knowledge of Signal's DOM in one adapter, and adds a **Plugins**
  section to Signal's own Settings page.
- A **backend** is optional. It handles heavy or native work, such as speech recognition, as a
  separate process.

## 3. Package layout

```
<plugin-id>/
  plugin.json        manifest (required)
  ui.js              UI script (optional; may be built from ui.ts)
  backend/           backend sources (optional)
  requirements.txt   Python dependencies, installed into the plugin's own .venv (optional)
  README.md          what it does, what data it touches (required for the registry)
  LICENSE
```

The plugin id is lowercase `[a-z0-9-]`, 3–40 characters, and unique in the registry.

The host loads plugins from `plugins/` next to its install (bundled plugins) and from
`<data dir>/plugins-installed/` (user-installed). The data dir is `%APPDATA%\Harmonic` on
Windows, `~/Library/Application Support/Harmonic` on macOS, and `~/.local/share/harmonic` on
Linux.

## 4. Manifest (`plugin.json`)

```jsonc
{
  "manifest_version": 1,
  "id": "transcribe",
  "name": "Voice Message Transcription",
  "version": "0.2.0",                       // semver
  "description": "One sentence shown in Settings → Plugins.",
  "authors": ["Name <email>"],
  "license": "AGPL-3.0-only",               // SPDX id
  "homepage": "https://…",
  "platforms": ["windows"],                 // windows | macos | linux
  "harmonic": ">=0.1",                      // host versions this plugin supports
  "ui": { "script": "ui.js" },
  "backend": {
    "command": ["{python}", "-m", "transcribe_backend"],   // see below
    "cwd": "backend"
  },
  "permissions": { … },                     // §5
  "settings": [ … ]                         // §8
}
```

`{python}` in `backend.command` is the plugin's own `.venv` interpreter if it has one, else
`python` (Windows) or `python3` on `PATH`. The host puts the Python SDK on `PYTHONPATH`.
Backends in other languages give their executable path relative to the plugin folder.

## 5. Permissions

Permissions are declared up front. The host and runtime enforce them at every boundary they
control, and every permission is shown to the user in Settings → Plugins.

| Permission | Value | Grants |
|---|---|---|
| `messages` | `["read"]` | Metadata of messages rendered on screen (id, direction, timestamps, attachment info). |
| `attachments` | e.g. `["audio"]` | Decrypted bytes of attachments of those kinds, through `h.attachments.read`. |
| `storage` | `true` | An encrypted key-value store and a secrets store (§6). |
| `downloads` | URL prefixes | Pinned file downloads (models, data) through the host. See below. |

### Downloads

`downloads` lists HTTPS URL prefixes. A backend asks the host for a file with `files.download`
(§9), giving the URL, its SHA-256, and a path inside the plugin's data folder. The host fetches
only from a declared prefix, refuses anything whose hash doesn't match, and never writes outside
that folder. This is how a local-only plugin gets its models without network access of its own,
and the sources are listed in Settings → Plugins.

**Enforcement status (v0.1):** all plugin UI scripts share one JavaScript world inside Signal, so
the runtime's per-plugin checks (permissions, plugin ids on host requests) stop honest mistakes,
not a hostile UI script. Planned for v0.2: each plugin's UI in its own isolated world
(`Page.createIsolatedWorld`) with its own host binding, so the host knows which plugin is
asking.

For backends, the host's pinned downloads are the only sanctioned path to the network.
Backends still run as normal processes, so a malicious backend could open sockets directly. For
v0.1, review in the registry stands in for a sandbox. Planned for v0.2: OS sandboxes with no
direct network access (AppContainer on Windows, `sandbox-exec` on macOS, `bwrap --unshare-net`
on Linux). Then the host becomes the only route out.

Online services (a plugin sending data to a server the user picks, after explicit, revocable,
per-server consent) are designed but not part of this version of the standard. They live on the
`online-services` branch until their design is settled.

## 6. Storage

- **Settings** (non-secret values from the settings schema) are stored as plaintext JSON in the
  host's data directory. Settings MUST NOT contain message content.
- **Encrypted store**: a per-plugin key-value store, encrypted with the OS keystore. On Windows
  this is DPAPI, which Signal Desktop also uses for its own database key. macOS (Keychain) and
  Linux (libsecret) are planned. If no keystore is available, the host fails closed: it refuses
  to store anything instead of writing plaintext.
- **Secrets** (settings of type `secret`, such as API keys) go into the encrypted store. The
  runtime can write them but never reads them back. Only the plugin's backend can retrieve them.

## 7. UI script API

A UI script registers itself:

```js
Harmonic.register('transcribe', (h) => {
  // set up…
  return { dispose() { /* clean up */ } };   // optional
});
```

`h` provides:

| API | Description |
|---|---|
| `h.id`, `h.manifest` | Identity. |
| `h.settings.get()` | Current settings (secrets excluded). |
| `h.settings.onChange(fn)` | Called with the new settings after any change. |
| `h.settings.set(key, value)` | Change a plain setting. |
| `h.messages.decorate({ kind, match?, mount })` | Attach UI to messages. Requires `messages: ["read"]`. `kind`: `"audio"`. `mount(ctx)` returns an element to insert. `ctx = { messageId, incoming, timestamp, attachment: { key, contentType, isVoiceNote, duration, size } }`. The runtime re-mounts after Signal re-renders. Returns `{ refresh(), dispose() }`; `refresh` re-runs `match` and `mount` everywhere (after a setting changes, say). |
| `h.attachments.read(ctx)` | Decrypted attachment bytes, base64. Requires the `attachments` permission for that kind. |
| `h.backend.call(method, params)` | Call the plugin's backend. Returns a Promise. |
| `h.backend.on(event, fn)` | Receive events the backend sends. |
| `h.store.get(key)` / `set(key, value)` / `clear()` | Encrypted store. Requires `storage`. |
| `h.ui.css(text)` | Add a stylesheet that is removed on dispose. Prefix your classes with your plugin id. |
| `h.ui.openSettings()` | Open this plugin's page in Signal Settings. |
| `h.ui.theme()` | `"light"` or `"dark"`. |

UI scripts MUST NOT touch Signal internals (`reduxStore`, `ConversationController`, etc.)
directly. If the API lacks something a plugin needs, add it to the runtime so every plugin
shares the fix when Signal changes.

## 8. Settings schema

`settings` is an array of fields. The runtime renders them on the plugin's page in Signal
Settings, using Signal's own components.

```jsonc
{ "key": "model", "type": "select", "label": "Speech model", "description": "…",
  "default": "small", "section": "Model",
  "options": [ ["small", "Small — balanced"], ["medium", "Medium — accurate, slow"] ],
  "visible_if": { "provider": "local" } }
```

| `type` | Extra fields |
|---|---|
| `toggle` | — |
| `select` | `options: [value, label]` |
| `segmented` | `options` (2–4 short choices). Drawn as Signal’s dropdown, like `select`. |
| `number` | `min`, `max` |
| `text` | `placeholder` |
| `secret` | `placeholder`. Stored encrypted, never sent back to the UI. |
| `action` | `method`: a backend method called when the button is pressed. `button`: its text. `confirm`: optional text. A string result is shown next to the button. |

`visible_if` shows a field only while other settings have the given values (a list means any
of them).

## 9. Backend protocol

Backends speak JSON-RPC 2.0 over stdin and stdout, one JSON object per line, UTF-8. stderr goes
to the plugin's log.

Host → backend:

| Message | Kind | Params |
|---|---|---|
| `initialize` | request | `{ plugin_id, harmonic_version, platform, data_dir, settings }`. Sent first. |
| `settings.changed` | notification | `{ settings }` |
| `shutdown` | notification | The backend should exit promptly. |
| *any method* | request | Forwarded from `h.backend.call`. |

Backend → host:

| Message | Kind | Params / result |
|---|---|---|
| `event` | notification | `{ name, data }` → delivered to `h.backend.on(name)` |
| `store.get` | request | `{ key }` → value, or `null` if unset |
| `store.set` | request | `{ key, value }` → `null`. `value` is any JSON value. |
| `store.clear` | request | `{}` → `null`. Clears this plugin's store, but not its secrets. |
| `secrets.get` | request | `{ key }` → value or `null` |
| `files.download` | request | `{ url, sha256, dest }` → `{ path }`. Fetches a pinned file into the plugin's data folder (§5, Downloads). Returns at once if `dest` exists. |
| `log` | notification | `{ level, message }` |

A Python helper lives in `sdk/python/harmonic_backend.py`.

On Windows, a thread blocked reading a synchronous pipe blocks every other call on that handle,
and each DLL the backend loads later queries the standard handles. A backend that reads stdin
on a thread must read from a duplicate and point the standard input handle elsewhere, or lazy
imports hang. The Python SDK does this.

## 10. Compatibility with Signal updates

- Everything that depends on Signal's markup or internals lives in `runtime/src/signal.ts`.
  When Signal changes, that file is the only place to fix, and every plugin gets the fix.
- Signal's files are never modified. The host starts Signal with a loopback-only DevTools port
  and attaches to it, so Signal updates can't remove Harmonic, and Harmonic can't corrupt Signal.
- Plugins declare the Signal version they were tested on in their README. Planned: the runtime
  checks that its adapters still match and turns off decorations that no longer match, rather
  than guessing.

## 11. On-device inference

Plugins that run models SHOULD use a portable runtime, so one set of model files works on every
platform Harmonic targets, desktop and mobile. The reference plugins use ONNX Runtime. Models are
fetched with `files.download` and pinned by SHA-256. See `docs/inference-engine.md` for the
evaluation behind this choice.

## 12. Versioning

This spec uses semantic versioning. `manifest_version` increases only for breaking manifest
changes. The host refuses plugins whose `harmonic` range it doesn't satisfy.
