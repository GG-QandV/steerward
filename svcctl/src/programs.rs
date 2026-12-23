//! What makes up the memory outside services and browsers.
use std::path::Path;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Program {
    pub name: String,
    pub count: usize,
    /// RssAnon, bytes
    pub ram: u64,
    /// VmSwap, bytes
    pub swap: u64,
    pub pids: Vec<u32>,
    /// no process belongs to the current user
    pub system: bool,
}

/// true if the process is already counted in a service row: the cgroup path (contents of
/// /proc/<pid>/cgroup, after the last ':') has "/docker-" or a component equal to one of
/// `services` (names like "x.service").
pub fn in_service(cgroup_file: &str, services: &[String]) -> bool {
    let path = cgroup_file.trim().rsplit(':').next().unwrap_or("");
    path.contains("/docker-") || path.split('/').any(|part| services.iter().any(|x| x == part))
}

/// Walks `proc_root`, groups by name, sorts by ram+swap descending (ties by name).
/// Name: file name of the `exe` link without " (deleted)", else `comm` without the newline.
/// Skipped: non-pid directories; `in_service`; processes for which
/// `crate::browser::classify(exe, comm)` returned Some; status without RssAnon (kernel threads);
/// unreadable entries. Figures come from `crate::browser::parse_status`.
pub fn collect(proc_root: &Path, services: &[String]) -> Vec<Program> {
    use std::os::unix::fs::MetadataExt;
    let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    let mut by_name: std::collections::BTreeMap<String, Program> = Default::default();
    for entry in std::fs::read_dir(proc_root).into_iter().flatten().flatten() {
        if !entry.file_name().to_str().is_some_and(|n| n.parse::<u32>().is_ok()) {
            continue;
        }
        let dir = entry.path();
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok();
        let (Some(comm), Some(status)) = (read("comm"), read("status")) else { continue };
        if !status.contains("RssAnon:") || read("cgroup").is_some_and(|c| in_service(&c, services)) {
            continue;
        }
        let comm = comm.trim_end_matches('\n');
        let exe = std::fs::read_link(dir.join("exe")).ok().and_then(|t| {
            t.file_name().and_then(|n| n.to_str()).map(|n| n.trim_end_matches(" (deleted)").to_string())
        });
        if crate::browser::classify(exe.as_deref(), comm).is_some() {
            continue;
        }
        let name = exe.unwrap_or_else(|| comm.to_string());
        let (ram, swap) = crate::browser::parse_status(&status);
        let p = by_name.entry(name.clone()).or_insert(Program { name, system: true, ..Default::default() });
        if entry.metadata().ok().map(|m| m.uid()) == me {
            p.system = false;
        }
        p.count += 1;
        p.pids.extend(entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()));
        p.ram += ram;
        p.swap += swap;
    }
    let mut list: Vec<Program> = by_name.into_values().collect();
    list.sort_by(|a, b| (b.ram + b.swap).cmp(&(a.ram + a.swap)).then_with(|| a.name.cmp(&b.name)));
    list
}

/// /sys/block/zram0/mm_stat → third field (bytes of RAM used by zram).
pub fn parse_zram(text: &str) -> Option<u64> {
    text.split_whitespace().nth(2)?.parse().ok()
}

/// /proc/meminfo → SUnreclaim + KernelStack + PageTables + Percpu + VmallocUsed in bytes
/// (the file uses kB), missing field = 0.
pub fn parse_kernel(meminfo: &str) -> u64 {
    let keys = ["SUnreclaim:", "KernelStack:", "PageTables:", "Percpu:", "VmallocUsed:"];
    meminfo
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let key = it.next()?;
            keys.contains(&key).then(|| it.next()?.parse::<u64>().ok())?
        })
        .sum::<u64>()
        * 1024
}
