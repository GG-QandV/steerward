//! Ending a program by exact PIDs. Services do not come here: they have `stop`.
use crate::{browser, programs, systemd};
use std::path::Path;
use std::process::Command;

/// The session collapses without these: no button for them and the command refuses.
pub fn protected(name: &str) -> bool {
    const EXACT: [&str; 16] = [
        "cinnamon", "cinnamon-session", "cinnamon-session-binary", "cinnamon-launcher", "Xorg", "Xwayland",
        "systemd", "dbus-daemon", "dbus-broker", "pipewire", "wireplumber", "pulseaudio", "lightdm", "sshd",
        "gnome-keyring-daemon", "svcctl",
    ];
    EXACT.contains(&name)
        || ["csd-", "xdg-", "at-spi", "ibus", "pipewire-", "systemd-"].iter().any(|p| name.starts_with(p))
}

/// PIDs of a program or browser with exactly this name, as listed in the panel.
pub fn pids(proc_root: &Path, services: &[String], name: &str) -> Vec<u32> {
    if let Some(u) = browser::collect(proc_root).remove(name) {
        return u.pids;
    }
    programs::collect(proc_root, services)
        .into_iter()
        .find(|p| p.name == name)
        .map(|p| p.pids)
        .unwrap_or_default()
}

fn signal(sig: &str, pids: &[u32]) {
    let _ = Command::new("kill").arg(sig).arg("--").args(pids.iter().map(u32::to_string)).output();
}

fn alive(pids: &[u32]) -> Vec<u32> {
    pids.iter()
        .copied()
        .filter(|p| {
            // a zombie is no longer running
            std::fs::read_to_string(format!("/proc/{p}/status"))
                .is_ok_and(|s| !s.lines().any(|l| l.starts_with("State:") && l.contains('Z')))
        })
        .collect()
}

/// SIGTERM; with `force` — SIGKILL. Err((code, text)): 2 unknown, 3 forbidden, 4 did not exit.
pub fn kill(name: &str, force: bool) -> Result<String, (u8, String)> {
    if protected(name) {
        return Err((3, format!("{name}: system process, not killing it")));
    }
    let mut targets = pids(Path::new("/proc"), &systemd::own_services(), name);
    // never touch ourselves or the caller
    let me = std::process::id();
    let parent = std::os::unix::process::parent_id();
    targets.retain(|p| *p > 1 && *p != me && *p != parent);
    if targets.is_empty() {
        return Err((2, format!("no such program: {name}")));
    }
    signal(if force { "-KILL" } else { "-TERM" }, &targets);
    for _ in 0..10 {
        if alive(&targets).is_empty() {
            return Ok(format!("{name}: processes ended: {}", targets.len()));
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let left = alive(&targets).len();
    Err((4, format!("{name}: {left} of {} did not exit — press again to force kill", targets.len())))
}
