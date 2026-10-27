//! The only OS-specific code in the host: where Signal lives and how to start it.
//! Process control, dialogs, and the keystore come from cross-platform crates.
//! macOS and Linux use each platform's standard install locations.

use std::path::PathBuf;
use std::process::Command;

use sysinfo::{ProcessesToUpdate, System};

#[cfg(windows)]
const SIGNAL_PROCESS: &str = "Signal.exe";
#[cfg(target_os = "macos")]
const SIGNAL_PROCESS: &str = "Signal";
#[cfg(all(unix, not(target_os = "macos")))]
const SIGNAL_PROCESS: &str = "signal-desktop";

pub fn signal_executable() -> Option<PathBuf> {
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
    // %APPDATA%\Signal, ~/Library/Application Support/Signal, $XDG_CONFIG_HOME/Signal
    dirs::config_dir().expect("no config dir").join("Signal")
}

/// Harmonic's own data: settings, consents, encrypted stores, logs.
pub fn data_dir() -> PathBuf {
    #[cfg(all(unix, not(target_os = "macos")))]
    return dirs::data_dir().expect("no data dir").join("harmonic");
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    return dirs::config_dir().expect("no config dir").join("Harmonic");
}

fn signal_processes(sys: &mut System) -> Vec<sysinfo::Pid> {
    sys.refresh_processes(ProcessesToUpdate::All, true);
    sys.processes_by_exact_name(SIGNAL_PROCESS.as_ref()).map(|p| p.pid()).collect()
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
