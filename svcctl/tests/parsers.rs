use svcctl::json::Json;
use svcctl::metrics::{cpu_pct, parse_cpu_times, parse_cpu_usage_usec, parse_meminfo, parse_memory_stat, read_cgroup, Mem, SysMem};
use svcctl::top::{parse_proc_stat, rank, snapshot, Snapshot};
use std::path::{Path, PathBuf};

// ---------- Json ----------

#[test]
fn json_scalars() {
    assert_eq!(Json::Null.render(), "null");
    assert_eq!(Json::Bool(true).render(), "true");
    assert_eq!(Json::Bool(false).render(), "false");
    assert_eq!(Json::Int(0).render(), "0");
    assert_eq!(Json::Int(u64::MAX).render(), "18446744073709551615");
}

#[test]
fn json_num_one_decimal() {
    assert_eq!(Json::Num(2.0).render(), "2.0");
    assert_eq!(Json::Num(1.26).render(), "1.3");
    assert_eq!(Json::Num(1.24).render(), "1.2");
    assert_eq!(Json::Num(-3.5).render(), "-3.5");
}

#[test]
fn json_num_nan_and_inf_are_null() {
    assert_eq!(Json::Num(f64::NAN).render(), "null");
    assert_eq!(Json::Num(f64::INFINITY).render(), "null");
    assert_eq!(Json::Num(f64::NEG_INFINITY).render(), "null");
}

#[test]
fn json_empty_containers_and_string() {
    assert_eq!(Json::Str(String::new()).render(), "\"\"");
    assert_eq!(Json::Arr(vec![]).render(), "[]");
    assert_eq!(Json::Obj(vec![]).render(), "{}");
}

#[test]
fn json_nested_compact_and_key_order() {
    let v = Json::Obj(vec![
        ("b".into(), Json::Arr(vec![Json::Int(1), Json::Num(2.5), Json::Null])),
        ("a".into(), Json::Obj(vec![])),
    ]);
    assert_eq!(v.render(), "{\"b\":[1,2.5,null],\"a\":{}}");
}

#[test]
fn json_escapes_quotes_backslash_and_named_controls() {
    let s = Json::Str("a\"b\\c\nd\re\tf".into());
    assert_eq!(s.render(), "\"a\\\"b\\\\c\\nd\\re\\tf\"");
}

#[test]
fn json_escapes_other_control_chars_as_unicode() {
    let s = Json::Str("\u{0}\u{1}\u{8}\u{c}\u{1f}".into());
    assert_eq!(s.render(), "\"\\u0000\\u0001\\u0008\\u000c\\u001f\"");
}

#[test]
fn json_keeps_cyrillic_unescaped() {
    assert_eq!(Json::Str("Γεια, κόσμε".into()).render(), "\"Γεια, κόσμε\"");
}

#[test]
fn json_escapes_keys_too() {
    let v = Json::Obj(vec![("a\"b\n".into(), Json::Int(1))]);
    assert_eq!(v.render(), "{\"a\\\"b\\n\":1}");
}

// ---------- metrics::parse_memory_stat ----------

#[test]
fn memory_stat_ordinary() {
    let s = "anon 100\nfile 1000\nshmem 200\nunevictable 0\n";
    assert_eq!(parse_memory_stat(s), (300, 800));
}

#[test]
fn memory_stat_empty_and_broken() {
    assert_eq!(parse_memory_stat(""), (0, 0));
    assert_eq!(parse_memory_stat("garbage\nno numbers\n"), (0, 0));
    assert_eq!(parse_memory_stat("anon broken\nfile 100\nshmem 10\n"), (10, 90));
}

#[test]
fn memory_stat_file_less_than_shmem_cache_is_zero() {
    assert_eq!(parse_memory_stat("anon 7\nfile 10\nshmem 50\n"), (57, 0));
}

#[test]
fn memory_stat_missing_fields_default_zero() {
    assert_eq!(parse_memory_stat("anon 5\n"), (5, 0));
    assert_eq!(parse_memory_stat("file 9\n"), (0, 9));
    assert_eq!(parse_memory_stat("shmem 3\n"), (3, 0));
}

// ---------- metrics::parse_cpu_usage_usec ----------

#[test]
fn cpu_usage_ordinary() {
    assert_eq!(parse_cpu_usage_usec("usage_usec 12345\nuser_usec 1\n"), Some(12345));
    assert_eq!(parse_cpu_usage_usec("usage_usec 0\n"), Some(0));
}

#[test]
fn cpu_usage_empty_broken_missing() {
    assert_eq!(parse_cpu_usage_usec(""), None);
    assert_eq!(parse_cpu_usage_usec("user_usec 5\n"), None);
    assert_eq!(parse_cpu_usage_usec("usage_usec broken\n"), None);
    assert_eq!(parse_cpu_usage_usec("usage_usec\n"), None);
    assert_eq!(parse_cpu_usage_usec("usage_usec -1\n"), None);
}

// ---------- metrics::parse_meminfo ----------

#[test]
fn meminfo_ordinary_kb_to_bytes() {
    let s = "MemTotal:       1000 kB\nMemAvailable:    400 kB\nSwapTotal:       500 kB\nSwapFree:        200 kB\n";
    assert_eq!(
        parse_meminfo(s),
        SysMem { mem_total: 1000 * 1024, mem_used: 600 * 1024, swap_total: 500 * 1024, swap_used: 300 * 1024 }
    );
}

#[test]
fn meminfo_empty_and_broken() {
    assert_eq!(parse_meminfo(""), SysMem::default());
    assert_eq!(parse_meminfo("MemTotal: broken kB\n"), SysMem::default());
}

#[test]
fn meminfo_missing_and_saturating() {
    // No SwapFree/MemAvailable -> used = total; available above total -> 0.
    let s = "MemTotal: 100 kB\nMemAvailable: 250 kB\nSwapTotal: 10 kB\n";
    let m = parse_meminfo(s);
    assert_eq!(m.mem_total, 100 * 1024);
    assert_eq!(m.mem_used, 0);
    assert_eq!(m.swap_used, 10 * 1024);
}

// ---------- metrics::parse_cpu_times ----------

#[test]
fn cpu_times_ordinary_single_line() {
    // user nice system idle iowait irq softirq steal | guest guest_nice (not counted)
    let line = "cpu 100 0 100 800 50 0 0 0 999 999\n";
    assert_eq!(parse_cpu_times(line), Some((1050, 850)));
}

#[test]
fn cpu_times_takes_cpu_line_from_whole_file() {
    let s = "cpu 1 2 3 4 5 6 7 8\ncpu0 100 100 100 100 100 100 100 100\n";
    assert_eq!(parse_cpu_times(s), Some((36, 9)));
}

#[test]
fn cpu_times_empty_broken_truncated() {
    assert_eq!(parse_cpu_times(""), None);
    assert_eq!(parse_cpu_times("cpu0 1 2 3 4 5 6 7 8\n"), None);
    assert_eq!(parse_cpu_times("cpu 1 2 3\n"), None);
    assert_eq!(parse_cpu_times("cpu 1 2 x 4 5 6 7 8\n"), None);
    assert_eq!(parse_cpu_times("garbage\n"), None);
}

// ---------- metrics::read_cgroup ----------

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("svcctl-parsers-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    fn write(&self, name: &str, content: &str) {
        std::fs::write(self.0.join(name), content).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn read_cgroup_ordinary() {
    let d = TempDir::new("full");
    d.write("memory.stat", "anon 100\nfile 1000\nshmem 200\n");
    d.write("memory.swap.current", "42\n");
    d.write("cpu.stat", "usage_usec 777\nuser_usec 1\n");
    assert_eq!(read_cgroup(d.path()), Some((Mem { ram: 300, cache: 800, swap: 42 }, 777)));
}

#[test]
fn read_cgroup_no_swap_file_is_zero() {
    let d = TempDir::new("noswap");
    d.write("memory.stat", "anon 10\nfile 30\nshmem 5\n");
    d.write("cpu.stat", "usage_usec 7\n");
    assert_eq!(read_cgroup(d.path()), Some((Mem { ram: 15, cache: 25, swap: 0 }, 7)));
}

#[test]
fn read_cgroup_no_cpu_stat_is_zero() {
    let d = TempDir::new("nocpu");
    d.write("memory.stat", "anon 1\nfile 2\nshmem 0\n");
    assert_eq!(read_cgroup(d.path()), Some((Mem { ram: 1, cache: 2, swap: 0 }, 0)));
}

#[test]
fn read_cgroup_missing_dir_or_memory_stat_is_none() {
    let d = TempDir::new("empty");
    assert_eq!(read_cgroup(d.path()), None);
    assert_eq!(read_cgroup(&std::env::temp_dir().join("svcctl-parsers-no-such-dir-xyz")), None);
}

// ---------- metrics::cpu_pct ----------

#[test]
fn cpu_pct_ordinary() {
    assert!((cpu_pct(500_000, 1_000_000, 2) - 25.0).abs() < 1e-9);
    assert!((cpu_pct(1_000_000, 1_000_000, 1) - 100.0).abs() < 1e-9);
    assert!(cpu_pct(0, 1_000_000, 4).abs() < 1e-9);
}

#[test]
fn cpu_pct_zero_guards() {
    assert_eq!(cpu_pct(100, 0, 4), 0.0);
    assert_eq!(cpu_pct(100, 1000, 0), 0.0);
    assert_eq!(cpu_pct(0, 0, 0), 0.0);
}

// ---------- top::parse_proc_stat ----------

#[test]
fn proc_stat_ordinary() {
    // After comm: state ppid pgrp session tty tpgid flags minflt cminflt majflt cmajflt utime stime
    let line = "123 (bash) S 1 123 123 0 -1 4194560 100 0 0 0 10 5 0 0";
    assert_eq!(parse_proc_stat(line), Some(("bash".to_string(), 15)));
}

#[test]
fn proc_stat_comm_with_spaces() {
    let line = "42 (my proc name) R 1 42 42 0 -1 0 0 0 0 0 7 3";
    assert_eq!(parse_proc_stat(line), Some(("my proc name".to_string(), 10)));
}

#[test]
fn proc_stat_comm_with_brackets_and_spaces() {
    // comm spans from the first '(' to the last ')'
    let line = "42 (my (weird) proc) R 1 42 42 0 -1 0 0 0 0 0 7 3";
    assert_eq!(parse_proc_stat(line), Some(("my (weird) proc".to_string(), 10)));
    let line2 = "7 ((x)) S 1 7 7 0 -1 0 0 0 0 0 1 2";
    assert_eq!(parse_proc_stat(line2), Some(("(x)".to_string(), 3)));
}

#[test]
fn proc_stat_empty_and_broken() {
    assert_eq!(parse_proc_stat(""), None);
    assert_eq!(parse_proc_stat("123 bash S 1 2 3"), None);
    assert_eq!(parse_proc_stat("123 (bash S 1"), None);
    assert_eq!(parse_proc_stat("123 )bash( S 1"), None);
    assert_eq!(parse_proc_stat("123 (bash)"), None);
    assert_eq!(parse_proc_stat("123 (bash) S 1 2"), None);
    assert_eq!(parse_proc_stat("123 (bash) S 1 1 1 1 1 1 1 1 1 1 x 5"), None);
    assert_eq!(parse_proc_stat("123 (bash) S 1 1 1 1 1 1 1 1 1 1 5 x"), None);
    assert_eq!(parse_proc_stat("abc (bash) S 1 1 1 1 1 1 1 1 1 1 5 5"), None);
}

#[test]
fn snapshot_contains_own_process() {
    let s = snapshot();
    assert!(s.contains_key(&std::process::id()), "snapshot must contain the current process");
    let (comm, _) = s[&std::process::id()].clone();
    assert!(!comm.is_empty());
}

// ---------- top::rank ----------

fn snap(entries: &[(u32, &str, u64)]) -> Snapshot {
    entries.iter().map(|(pid, comm, ticks)| (*pid, (comm.to_string(), *ticks))).collect()
}

#[test]
fn rank_ordinary_descending() {
    let before = snap(&[(1, "a", 0), (2, "b", 0)]);
    let after = snap(&[(1, "a", 100), (2, "b", 50)]);
    // denom = 1.0 * 100 * 2 = 200
    assert_eq!(rank(&before, &after, 1.0, 100, 2, 5), vec![("a".to_string(), 50.0), ("b".to_string(), 25.0)]);
}

#[test]
fn rank_aggregates_same_comm_across_pids() {
    let before = snap(&[(1, "svc", 0), (2, "svc", 0), (3, "other", 0)]);
    let after = snap(&[(1, "svc", 30), (2, "svc", 70), (3, "other", 50)]);
    // svc: 100 -> 50.0; other: 50 -> 25.0
    assert_eq!(rank(&before, &after, 1.0, 100, 2, 5), vec![("svc".to_string(), 50.0), ("other".to_string(), 25.0)]);
}

#[test]
fn rank_skips_disappeared_and_new_pids() {
    let before = snap(&[(1, "gone", 0), (2, "stay", 10)]);
    let after = snap(&[(2, "stay", 60), (3, "new", 1000)]);
    assert_eq!(rank(&before, &after, 1.0, 100, 1, 5), vec![("stay".to_string(), 50.0)]);
}

#[test]
fn rank_skips_reused_pid_with_different_comm() {
    let before = snap(&[(1, "old", 0)]);
    let after = snap(&[(1, "new", 100)]);
    assert_eq!(rank(&before, &after, 1.0, 100, 1, 5), Vec::<(String, f64)>::new());
}

#[test]
fn rank_excludes_zero_delta() {
    let before = snap(&[(1, "idle", 50), (2, "shrunk", 100)]);
    let after = snap(&[(1, "idle", 50), (2, "shrunk", 10)]);
    assert_eq!(rank(&before, &after, 1.0, 100, 1, 5), Vec::<(String, f64)>::new());
}

#[test]
fn rank_tie_breaks_by_name() {
    let before = snap(&[(1, "zeta", 0), (2, "alpha", 0), (3, "mid", 0)]);
    let after = snap(&[(1, "zeta", 50), (2, "alpha", 50), (3, "mid", 100)]);
    assert_eq!(
        rank(&before, &after, 1.0, 100, 1, 5),
        vec![("mid".to_string(), 100.0), ("alpha".to_string(), 50.0), ("zeta".to_string(), 50.0)]
    );
}

#[test]
fn rank_truncates_to_n() {
    let before = snap(&[(1, "a", 0), (2, "b", 0), (3, "c", 0)]);
    let after = snap(&[(1, "a", 30), (2, "b", 20), (3, "c", 10)]);
    assert_eq!(rank(&before, &after, 1.0, 100, 1, 2), vec![("a".to_string(), 30.0), ("b".to_string(), 20.0)]);
    assert_eq!(rank(&before, &after, 1.0, 100, 1, 0), Vec::<(String, f64)>::new());
}

#[test]
fn rank_zero_guards() {
    let before = snap(&[(1, "a", 0)]);
    let after = snap(&[(1, "a", 100)]);
    assert!(rank(&before, &after, 0.0, 100, 1, 5).is_empty());
    assert!(rank(&before, &after, -1.0, 100, 1, 5).is_empty());
    assert!(rank(&before, &after, f64::NAN, 100, 1, 5).is_empty());
    assert!(rank(&before, &after, 1.0, 0, 1, 5).is_empty());
    assert!(rank(&before, &after, 1.0, 100, 0, 5).is_empty());
    assert!(rank(&Snapshot::new(), &Snapshot::new(), 1.0, 100, 1, 5).is_empty());
}
