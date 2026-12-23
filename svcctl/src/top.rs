//! Top CPU consumers by process name.
use std::collections::HashMap;

/// pid → (comm, utime+stime in ticks)
pub type Snapshot = HashMap<u32, (String, u64)>;

/// Line of /proc/<pid>/stat → (comm, utime+stime). comm may contain spaces and parentheses:
/// take from the first '(' to the last ')'.
pub fn parse_proc_stat(line: &str) -> Option<(String, u64)> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    if close <= open {
        return None;
    }
    // A numeric pid must precede '('.
    line[..open].trim().parse::<u32>().ok()?;
    let comm = line[open + 1..close].to_string();
    // After comm: fields 3.. (state, ppid, ...); utime is field 14, stime is field 15.
    let mut rest = line[close + 1..].split_whitespace();
    let utime: u64 = rest.nth(11)?.parse().ok()?;
    let stime: u64 = rest.next()?.parse().ok()?;
    Some((comm, utime.saturating_add(stime)))
}

/// Snapshot of all processes from /proc; those that vanish while reading are skipped.
pub fn snapshot() -> Snapshot {
    let mut out = Snapshot::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return out;
    };
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        if let Some(v) = parse_proc_stat(&text) {
            out.insert(pid, v);
        }
    }
    out
}

/// Sums deltas by comm (only pids present in both snapshots with the same comm), returns
/// up to `n` rows (name, % of all cores) descending, ties by name; zeros are excluded.
pub fn rank(
    before: &Snapshot,
    after: &Snapshot,
    secs: f64,
    ticks_per_sec: u64,
    cores: usize,
    n: usize,
) -> Vec<(String, f64)> {
    if n == 0 || cores == 0 || ticks_per_sec == 0 || !secs.is_finite() || secs <= 0.0 {
        return Vec::new();
    }
    let mut by_comm: HashMap<String, u64> = HashMap::new();
    for (pid, (comm_after, ticks_after)) in after {
        let Some((comm_before, ticks_before)) = before.get(pid) else {
            continue;
        };
        if comm_before != comm_after {
            continue;
        }
        let delta = ticks_after.saturating_sub(*ticks_before);
        let entry = by_comm.entry(comm_after.clone()).or_insert(0);
        *entry = entry.saturating_add(delta);
    }
    let denom = secs * ticks_per_sec as f64 * cores as f64;
    let mut rows: Vec<(String, f64)> = by_comm
        .into_iter()
        .filter(|(_, delta)| *delta > 0)
        .map(|(name, delta)| (name, delta as f64 * 100.0 / denom))
        .filter(|(_, pct)| *pct > 0.0)
        .collect();
    rows.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(n);
    rows
}
