//! The only OS-specific code in the host: where Signal lives and how to start it.
//! Process control, dialogs, and the keystore come from cross-platform crates.
//! macOS and Linux use each platform's standard install locations.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use sysinfo::{ProcessesToUpdate, System};

/// Which Signal Desktop Harmonic runs: the installed app, or a development build run from a
/// Signal-Desktop source checkout. A source build talks to Signal's staging servers and keeps
/// its data in a separate profile, so development never touches a real account.
#[derive(Debug, Clone)]
pub enum Target {
    Installed,
    Source(PathBuf),
}

static TARGET: OnceLock<Target> = OnceLock::new();

pub fn set_target(t: Target) {
    let _ = TARGET.set(t);
}

pub fn target() -> &'static Target {
    TARGET.get_or_init(|| Target::Installed)
}

fn electron_in(repo: &Path) -> PathBuf {
    let dist = repo.join("node_modules/electron/dist");
    #[cfg(windows)]
    return dist.join("electron.exe");
    #[cfg(target_os = "macos")]
    return dist.join("Electron.app/Contents/MacOS/Electron");
    #[cfg(all(unix, not(target_os = "macos")))]
    return dist.join("electron");
}

#[cfg(windows)]
const SIGNAL_PROCESS: &str = "Signal.exe";
#[cfg(target_os = "macos")]
const SIGNAL_PROCESS: &str = "Signal";
#[cfg(all(unix, not(target_os = "macos")))]
const SIGNAL_PROCESS: &str = "signal-desktop";

pub fn signal_executable() -> Option<PathBuf> {
    if let Target::Source(repo) = target() {
        return Some(electron_in(repo)).filter(|p| p.exists());
    }
    #[cfg(windows)]
    let candidates = vec![dirs::data_local_dir()?.join("Programs/signal-desktop/Signal.exe")];
    #[cfg(target_os = "macos")]
    let candidates = vec![PathBuf::from("/Applications/Signal.app/Contents/MacOS/Signal")];
    // Flatpak and Snap installs are not detected.
    #[cfg(all(unix, not(target_os = "macos")))]
    let candidates = vec![
        PathBuf::from("/opt/Signal/signal-desktop"),
        PathBuf::from("/usr/bin/signal-desktop"),
    ];
    candidates.into_iter().find(|p| p.exists())
}

/// Signal's user-data directory, where Chromium writes DevToolsActivePort.
pub fn signal_data_dir() -> PathBuf {
    // %APPDATA%\Signal, ~/Library/Application Support/Signal, $XDG_CONFIG_HOME/Signal.
    // Source builds use their "development" storage profile (config/development.json).
    let name = match target() {
        Target::Installed => "Signal",
        Target::Source(_) => "Signal-development",
    };
    dirs::config_dir().expect("no config dir").join(name)
}

/// Harmonic's own data: settings, consents, encrypted stores, logs.
pub fn data_dir() -> PathBuf {
    #[cfg(all(unix, not(target_os = "macos")))]
    let dir = dirs::data_dir().expect("no data dir").join("harmonic");
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let dir = dirs::config_dir().expect("no config dir").join("Harmonic");
    // Staging data (settings, transcripts) never mixes with a real account's.
    match target() {
        Target::Installed => dir,
        Target::Source(_) => dir.with_file_name(format!("{}-staging", dir.file_name().unwrap().to_string_lossy())),
    }
}

fn signal_processes(sys: &mut System) -> Vec<sysinfo::Pid> {
    sys.refresh_processes(ProcessesToUpdate::All, true);
    match target() {
        Target::Installed => sys.processes_by_exact_name(SIGNAL_PROCESS.as_ref()).map(|p| p.pid()).collect(),
        // Only this checkout's Electron: other Electron apps are none of our business.
        Target::Source(repo) => {
            let exe = electron_in(repo);
            sys.processes().values().filter(|p| p.exe() == Some(exe.as_path())).map(|p| p.pid()).collect()
        }
    }
}

pub fn signal_running() -> bool {
    !signal_processes(&mut System::new()).is_empty()
}

pub fn kill_signal() {
    let mut sys = System::new();
    for pid in signal_processes(&mut sys) {
        if let Some(p) = sys.process(pid) {
            p.kill();
        }
    }
    for _ in 0..50 {
        if !signal_running() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

pub fn launch_signal(args: &[&str]) -> std::io::Result<()> {
    let exe = signal_executable().ok_or_else(|| std::io::Error::other("Signal Desktop not found"))?;
    let mut cmd = Command::new(exe);
    if let Target::Source(repo) = target() {
        cmd.arg(repo).current_dir(repo);
    }
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: Signal must outlive the host.
        cmd.creation_flags(0x0000_0008 | 0x0000_0200);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn().map(|_| ())
}

pub fn ask(title: &str, text: &str) -> bool {
    rfd::MessageDialog::new()
        .set_title(title)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

pub fn alert(title: &str, text: &str) {
    rfd::MessageDialog::new()
        .set_title(title)
        .set_description(text)
        .set_level(rfd::MessageLevel::Error)
        .show();
}

/// Keep plugin backends from flashing a console window on Windows.
pub fn hide_console(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    #[cfg(not(windows))]
    let _ = cmd;
}
