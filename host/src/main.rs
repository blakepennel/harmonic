// No console window in release builds; logs go to the data dir.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Harmonic host: starts Signal Desktop with a loopback DevTools port and runs plugins in it.
//! Signal's files are never modified, so Signal updates can't break or remove Harmonic.

mod backend;
mod bridge;
mod cdp;
mod download;
mod logging;
mod manifest;
mod net;
mod platform;
mod state;
mod store;
#[cfg(test)]
mod testing;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use state::App;

#[cfg(windows)]
pub const PLATFORM: &str = "windows";
#[cfg(target_os = "macos")]
pub const PLATFORM: &str = "macos";
#[cfg(all(unix, not(target_os = "macos")))]
pub const PLATFORM: &str = "linux";

const TITLE: &str = "Harmonic for Signal";

/// The port Signal's DevTools server is listening on, if it is.
fn devtools_port() -> Option<u16> {
    let text = std::fs::read_to_string(platform::signal_data_dir().join("DevToolsActivePort")).ok()?;
    let port: u16 = text.lines().next()?.trim().parse().ok()?;
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)).ok()?;
    Some(port)
}

fn wait_for_port(timeout: Duration) -> Option<u16> {
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        if let Some(p) = devtools_port() {
            return Some(p);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    None
}

fn launch(in_tray: bool) -> Option<u16> {
    let _ = std::fs::remove_file(platform::signal_data_dir().join("DevToolsActivePort"));
    // Port 0: Chromium picks a random free port on 127.0.0.1 and writes it to DevToolsActivePort.
    let mut args = vec!["--remote-debugging-port=0"];
    if in_tray {
        args.push("--start-in-tray");
    }
    if let Err(e) = platform::launch_signal(&args) {
        log::error!("couldn't start Signal: {e}");
        return None;
    }
    wait_for_port(Duration::from_secs(45))
}

/// A DevTools port for a running Signal, (re)starting it if needed.
fn ensure_signal(autostart: bool) -> Option<u16> {
    if let Some(p) = devtools_port() {
        return Some(p);
    }
    if platform::signal_running() {
        let ok = autostart
            || platform::ask(
                TITLE,
                "Signal is already running without plugins.\n\nRestart Signal now to turn them on?",
            );
        if !ok {
            return None;
        }
        platform::kill_signal();
    }
    launch(autostart)
}

/// Folders holding `plugins/` and `sdk/`: next to the binary when installed, the repo root in development.
fn app_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).find(|d| d.join("plugins").is_dir()).map(PathBuf::from)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let autostart = args.iter().any(|a| a == "--autostart");
    // `--signal-source <Signal-Desktop checkout>`: develop against Signal's staging servers.
    if let Some(repo) = args.iter().position(|a| a == "--signal-source").and_then(|i| args.get(i + 1)) {
        let full = std::fs::canonicalize(repo).unwrap_or_else(|_| repo.into());
        // canonicalize gives \\?\C:\... on Windows, which Electron doesn't accept as an app path.
        let full = full.to_string_lossy().strip_prefix(r"\\?\").map(PathBuf::from).unwrap_or(full);
        platform::set_target(platform::Target::Source(full));
    }
    let data_dir = platform::data_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    logging::init(&data_dir.join("harmonic.log"));
    log::info!("Harmonic {} starting ({PLATFORM}, {:?})", env!("CARGO_PKG_VERSION"), platform::target());

    let instance_name = match platform::target() {
        platform::Target::Installed => "HarmonicForSignal",
        platform::Target::Source(_) => "HarmonicForSignalStaging",
    };
    let instance = single_instance::SingleInstance::new(instance_name).ok();
    if instance.as_ref().is_some_and(|i| !i.is_single()) {
        // Already running: just bring Signal forward, like its own shortcut would.
        let _ = platform::launch_signal(&[]);
        return;
    }
    if platform::signal_executable().is_none() {
        let msg = match platform::target() {
            platform::Target::Installed => "Signal Desktop isn't installed in the usual place.",
            platform::Target::Source(_) => {
                "That Signal-Desktop checkout has no Electron yet. Run `pnpm install` in it first."
            }
        };
        platform::alert(TITLE, msg);
        return;
    }

    let root = app_root();
    let mut plugin_roots = vec![data_dir.join("plugins-installed")];
    if let Some(r) = &root {
        plugin_roots.insert(0, r.join("plugins"));
    }
    let plugins = manifest::discover(&plugin_roots);
    let names: Vec<_> =
        plugins.iter().map(|p| format!("{} ({} {})", p.manifest.id, p.manifest.name, p.manifest.version)).collect();
    log::info!("plugins: {}", names.join(", "));
    let sdk = root.map(|r| r.join("sdk").join("python")).filter(|p| p.is_dir());
    let app = Arc::new(App::new(data_dir, sdk, plugins));

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let mut port = ensure_signal(autostart);
    while let Some(p) = port {
        if let Err(e) = rt.block_on(bridge::run(app.clone(), p)) {
            log::warn!("connection ended: {e:#}");
        }
        port = None;
        if !app.config.lock().unwrap().relaunch_after_update {
            break;
        }
        // Signal quit. If it comes back (the updater restarting it, or the user reopening it from
        // Signal's own shortcut), restart it with plugins. From a shortcut we wait ~2 minutes,
        // enough to cover an update; at login we stay resident.
        let end = if autostart { None } else { Some(Instant::now() + Duration::from_secs(120)) };
        while end.is_none_or(|e| Instant::now() < e) && port.is_none() {
            std::thread::sleep(Duration::from_secs(3));
            port = devtools_port();
            if port.is_none() && platform::signal_running() {
                log::info!("Signal restarted without plugins (update?); relaunching");
                std::thread::sleep(Duration::from_secs(3));
                platform::kill_signal();
                port = launch(false);
            }
        }
    }
    log::info!("exiting");
}
