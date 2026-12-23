//! Parsing of cgroup v2 and /proc. All sizes are bytes.
use std::path::Path;

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Mem {
    pub ram: u64,
    pub cache: u64,
    pub swap: u64,
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct SysMem {
    pub mem_total: u64,
    pub mem_used: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

/// Value of field `key` in lines like `key <number> ...` (for meminfo the key has `:`).
fn field(s: &str, key: &str) -> Option<u64> {
    for line in s.lines() {
        let mut it = line.split_whitespace();
        if it.next() == Some(key) {
            return it.next().and_then(|v| v.parse().ok());
        }
    }
    None
}

/// memory.stat → (ram = anon + shmem, cache = file - shmem, not below 0).
pub fn parse_memory_stat(s: &str) -> (u64, u64) {
    let anon = field(s, "anon").unwrap_or(0);
    let shmem = field(s, "shmem").unwrap_or(0);
    let file = field(s, "file").unwrap_or(0);
    (anon.saturating_add(shmem), file.saturating_sub(shmem))
}

/// cpu.stat → value of `usage_usec`.
pub fn parse_cpu_usage_usec(s: &str) -> Option<u64> {
    field(s, "usage_usec")
}

/// /proc/meminfo (values in kB) → used = MemTotal - MemAvailable, swap_used = SwapTotal - SwapFree.
pub fn parse_meminfo(s: &str) -> SysMem {
    // meminfo values are in kB.
    let kb = |key: &str| field(s, key).unwrap_or(0).saturating_mul(1024);
    let mem_total = kb("MemTotal:");
    let mem_avail = kb("MemAvailable:");
    let swap_total = kb("SwapTotal:");
    let swap_free = kb("SwapFree:");
    SysMem {
        mem_total,
        mem_used: mem_total.saturating_sub(mem_avail),
        swap_total,
        swap_used: swap_total.saturating_sub(swap_free),
    }
}

/// First line of /proc/stat → (total, idle): total = sum of the first 8 fields, idle = idle + iowait.
pub fn parse_cpu_times(s: &str) -> Option<(u64, u64)> {
    for line in s.lines() {
        let mut it = line.split_whitespace();
        if it.next() != Some("cpu") {
            continue;
        }
        let fields: Vec<u64> = it.take(8).map(|v| v.parse()).collect::<Result<_, _>>().ok()?;
        if fields.len() < 8 {
            return None;
        }
        let total = fields.iter().fold(0u64, |acc, v| acc.saturating_add(*v));
        let idle = fields[3].saturating_add(fields[4]);
        return Some((total, idle));
    }
    None
}

/// Memory and accumulated CPU time of a cgroup. None if the directory or memory.stat is missing.
/// swap comes from memory.swap.current (no file → 0).
pub fn read_cgroup(dir: &Path) -> Option<(Mem, u64)> {
    let stat = std::fs::read_to_string(dir.join("memory.stat")).ok()?;
    let (ram, cache) = parse_memory_stat(&stat);
    let swap = std::fs::read_to_string(dir.join("memory.swap.current"))
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    let cpu = std::fs::read_to_string(dir.join("cpu.stat"))
        .ok()
        .and_then(|v| parse_cpu_usage_usec(&v))
        .unwrap_or(0);
    Some((Mem { ram, cache, swap }, cpu))
}

/// CPU share in % of all cores; 0.0 for a zero interval or zero cores.
pub fn cpu_pct(delta_usec: u64, elapsed_usec: u64, cores: usize) -> f64 {
    if elapsed_usec == 0 || cores == 0 {
        return 0.0;
    }
    delta_usec as f64 * 100.0 / (elapsed_usec as f64 * cores as f64)
}
