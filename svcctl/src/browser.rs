//! Memory of browser processes. CPU is counted over the same pids from the `top` snapshots.
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Usage {
    /// PSS (own memory plus a share of the shared) of all processes, bytes; without smaps_rollup — RssAnon
    pub ram: u64,
    /// SwapPss (without smaps_rollup — VmSwap), bytes
    pub swap: u64,
    pub pids: Vec<u32>,
}

/// Exact executable name → browser name to show.
fn by_name(name: &str) -> Option<&'static str> {
    match name {
        "chrome" | "chrome-bin" => Some("Chrome"),
        "chromium" | "chromium-browser" => Some("Chromium"),
        "firefox" | "firefox-bin" => Some("Firefox"),
        "brave" | "brave-browser" => Some("Brave"),
        "msedge" => Some("Edge"),
        "opera" => Some("Opera"),
        "vivaldi-bin" => Some("Vivaldi"),
        _ => None,
    }
}

/// Browser name to show. `exe` is the file name from /proc/<pid>/exe (without " (deleted)"),
/// `comm` is /proc/<pid>/comm without the newline. exe is checked first, then comm.
/// chrome, chrome-bin → "Chrome"; chromium, chromium-browser → "Chromium"; firefox,
/// firefox-bin → "Firefox"; brave, brave-browser → "Brave"; msedge → "Edge"; opera → "Opera";
/// vivaldi-bin → "Vivaldi". Everything else (chrome-devtools, chrome_crashpad too) → None.
pub fn classify(exe: Option<&str>, comm: &str) -> Option<&'static str> {
    if let Some(exe) = exe {
        let base = exe.rsplit('/').next().unwrap_or(exe);
        let base = base.strip_suffix(" (deleted)").unwrap_or(base);
        if let Some(name) = by_name(base) {
            return Some(name);
        }
    }
    by_name(comm.trim_end_matches(['\n', '\r']))
}

/// Value of field `key` (with `:`) in lines like `key: <number> kB`.
fn field(text: &str, key: &str) -> u64 {
    for line in text.lines() {
        let mut it = line.split_whitespace();
        if it.next() == Some(key) {
            return it.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        }
    }
    0
}

/// Text of /proc/<pid>/status → (RssAnon, VmSwap) in bytes (the file uses kB); missing field → 0.
pub fn parse_status(text: &str) -> (u64, u64) {
    let ram = field(text, "RssAnon:").saturating_mul(1024);
    let swap = field(text, "VmSwap:").saturating_mul(1024);
    (ram, swap)
}

/// Text of /proc/<pid>/smaps_rollup → (Pss_Anon + Pss_Shmem, SwapPss) in bytes.
/// None if there are no PSS fields.
pub fn parse_smaps(text: &str) -> Option<(u64, u64)> {
    if !text.contains("Pss_Anon:") {
        return None;
    }
    let ram = field(text, "Pss_Anon:").saturating_add(field(text, "Pss_Shmem:"));
    Some((ram.saturating_mul(1024), field(text, "SwapPss:").saturating_mul(1024)))
}

/// Walks `proc_root` (normally /proc): pid directories, classification by exe/comm, sums per
/// browser; pids ascending. Unreadable and vanished entries are skipped, exe may be unreadable.
pub fn collect(proc_root: &Path) -> BTreeMap<&'static str, Usage> {
    let mut result: BTreeMap<&'static str, Usage> = BTreeMap::new();
    let entries = match std::fs::read_dir(proc_root) {
        Ok(entries) => entries,
        Err(_) => return result,
    };
    let mut dirs: Vec<(u32, std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Ok(pid) = name.parse::<u32>() else { continue };
        dirs.push((pid, entry.path()));
    }
    dirs.sort_by_key(|(pid, _)| *pid);
    for (pid, dir) in dirs {
        let Ok(comm_raw) = std::fs::read_to_string(dir.join("comm")) else { continue };
        let comm = comm_raw.trim_end_matches(['\n', '\r']);
        let exe = std::fs::read_link(dir.join("exe")).ok().and_then(|target| {
            target
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.strip_suffix(" (deleted)").unwrap_or(name).to_owned())
        });
        let Some(browser) = classify(exe.as_deref(), comm) else { continue };
        let Ok(status) = std::fs::read_to_string(dir.join("status")) else { continue };
        // the kernel's precise figure; if unreadable, the approximate one from status
        let (ram, swap) = std::fs::read_to_string(dir.join("smaps_rollup"))
            .ok()
            .and_then(|t| parse_smaps(&t))
            .unwrap_or_else(|| parse_status(&status));
        let usage = result.entry(browser).or_default();
        usage.ram = usage.ram.saturating_add(ram);
        usage.swap = usage.swap.saturating_add(swap);
        usage.pids.push(pid);
    }
    for usage in result.values_mut() {
        usage.pids.sort_unstable();
    }
    result
}
