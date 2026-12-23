use svcctl::browser::{classify, collect, parse_status, Usage};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ---------- classify ----------

#[test]
fn classify_all_names_via_exe() {
    assert_eq!(classify(Some("chrome"), ""), Some("Chrome"));
    assert_eq!(classify(Some("chrome-bin"), ""), Some("Chrome"));
    assert_eq!(classify(Some("chromium"), ""), Some("Chromium"));
    assert_eq!(classify(Some("chromium-browser"), ""), Some("Chromium"));
    assert_eq!(classify(Some("firefox"), ""), Some("Firefox"));
    assert_eq!(classify(Some("firefox-bin"), ""), Some("Firefox"));
    assert_eq!(classify(Some("brave"), ""), Some("Brave"));
    assert_eq!(classify(Some("brave-browser"), ""), Some("Brave"));
    assert_eq!(classify(Some("msedge"), ""), Some("Edge"));
    assert_eq!(classify(Some("opera"), ""), Some("Opera"));
    assert_eq!(classify(Some("vivaldi-bin"), ""), Some("Vivaldi"));
}

#[test]
fn classify_all_names_via_comm() {
    assert_eq!(classify(None, "chrome"), Some("Chrome"));
    assert_eq!(classify(None, "chrome-bin"), Some("Chrome"));
    assert_eq!(classify(None, "chromium"), Some("Chromium"));
    assert_eq!(classify(None, "chromium-browser"), Some("Chromium"));
    assert_eq!(classify(None, "firefox"), Some("Firefox"));
    assert_eq!(classify(None, "firefox-bin"), Some("Firefox"));
    assert_eq!(classify(None, "brave"), Some("Brave"));
    assert_eq!(classify(None, "brave-browser"), Some("Brave"));
    assert_eq!(classify(None, "msedge"), Some("Edge"));
    assert_eq!(classify(None, "opera"), Some("Opera"));
    assert_eq!(classify(None, "vivaldi-bin"), Some("Vivaldi"));
}

#[test]
fn classify_exe_priority_over_comm() {
    assert_eq!(classify(Some("firefox"), "chrome"), Some("Firefox"));
    assert_eq!(classify(Some("chrome-bin"), "firefox"), Some("Chrome"));
    assert_eq!(classify(Some("msedge"), "opera"), Some("Edge"));
}

#[test]
fn classify_falls_back_to_comm_when_exe_unknown_or_missing() {
    assert_eq!(classify(None, "brave"), Some("Brave"));
    assert_eq!(classify(Some("unknown"), "firefox"), Some("Firefox"));
    assert_eq!(classify(Some(""), "opera"), Some("Opera"));
}

#[test]
fn classify_deleted_suffix_on_exe() {
    assert_eq!(classify(Some("chrome (deleted)"), ""), Some("Chrome"));
    assert_eq!(classify(Some("firefox (deleted)"), "chrome"), Some("Firefox"));
}

#[test]
fn classify_refusals() {
    assert_eq!(classify(Some("chrome-devtools"), ""), None);
    assert_eq!(classify(Some("chrome_crashpad"), ""), None);
    assert_eq!(classify(None, "chrome-devtools"), None);
    assert_eq!(classify(None, "chrome_crashpad"), None);
    assert_eq!(classify(Some("chrome-devtools"), "chrome_crashpad"), None);
    assert_eq!(classify(None, ""), None);
    assert_eq!(classify(Some(""), ""), None);
    assert_eq!(classify(None, "bash"), None);
    assert_eq!(classify(Some("bash"), "bash"), None);
    assert_eq!(classify(None, "vivaldi"), None);
    assert_eq!(classify(None, "msedge-stable"), None);
    assert_eq!(classify(None, "chromium-browser-bin"), None);
    assert_eq!(classify(None, "Chrome"), None);
}

// ---------- parse_status ----------

#[test]
fn parse_status_ordinary_kb_to_bytes() {
    let s = "Name:\tchrome\nRssAnon:\t   1024 kB\nVmSwap:\t     12 kB\nThreads:\t3\n";
    assert_eq!(parse_status(s), (1024 * 1024, 12 * 1024));
}

#[test]
fn parse_status_missing_fields_are_zero() {
    assert_eq!(parse_status("RssAnon:\t100 kB\n"), (100 * 1024, 0));
    assert_eq!(parse_status("VmSwap:\t7 kB\n"), (0, 7 * 1024));
    assert_eq!(parse_status("Name:\tfirefox\n"), (0, 0));
    assert_eq!(parse_status(""), (0, 0));
}

#[test]
fn parse_status_broken_values_are_zero() {
    assert_eq!(parse_status("RssAnon:\tbroken kB\nVmSwap:\t5 kB\n"), (0, 5 * 1024));
    assert_eq!(parse_status("RssAnon:\nVmSwap:\tx kB\n"), (0, 0));
    assert_eq!(parse_status("garbage\nno numbers\n"), (0, 0));
}

// ---------- collect ----------

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("svcctl-browser-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    /// Fake pid directory: comm, status, optionally a symlink exe -> exe_target.
    fn pid(&self, pid: u32, comm: &str, status: Option<&str>, exe_target: Option<&str>) {
        let dir = self.0.join(pid.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("comm"), comm).unwrap();
        if let Some(status) = status {
            std::fs::write(dir.join("status"), status).unwrap();
        }
        if let Some(target) = exe_target {
            std::os::unix::fs::symlink(target, dir.join("exe")).unwrap();
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn status(rss_kb: u64, swap_kb: u64) -> String {
    format!("RssAnon:\t{rss_kb} kB\nVmSwap:\t{swap_kb} kB\n")
}

#[test]
fn collect_aggregates_by_browser_and_sorts_pids() {
    let d = TempDir::new("aggregate");
    // Created in reverse order: pids in the result must be ascending.
    d.pid(100, "chrome\n", Some(&status(300, 30)), Some("/usr/bin/chrome"));
    d.pid(90, "chrome\n", Some(&status(100, 10)), None); // no exe — by comm
    d.pid(200, "firefox\n", Some(&status(500, 0)), Some("/usr/lib/firefox/firefox-bin"));
    d.pid(300, "bash\n", Some(&status(999, 999)), Some("/bin/bash")); // not a browser
    // A non-pid directory with browser files is ignored.
    let fake = d.path().join("not-a-pid");
    std::fs::create_dir_all(&fake).unwrap();
    std::fs::write(fake.join("comm"), "chrome\n").unwrap();
    std::fs::write(fake.join("status"), status(12345, 12345)).unwrap();
    std::os::unix::fs::symlink("/usr/bin/chrome", fake.join("exe")).unwrap();

    let mut expected: BTreeMap<&'static str, Usage> = BTreeMap::new();
    expected.insert(
        "Chrome",
        Usage { ram: 400 * 1024, swap: 40 * 1024, pids: vec![90, 100] },
    );
    expected.insert("Firefox", Usage { ram: 500 * 1024, swap: 0, pids: vec![200] });
    assert_eq!(collect(d.path()), expected);
}

#[test]
fn collect_exe_priority_deleted_and_no_exe() {
    let d = TempDir::new("priority");
    // exe wins over comm; the " (deleted)" suffix of the link target is cut off.
    d.pid(10, "unknown\n", Some(&status(10, 1)), Some("/usr/bin/firefox (deleted)"));
    // no exe — classified by comm.
    d.pid(11, "chromium-browser\n", Some(&status(20, 2)), None);
    // exe exists but is not a browser, comm is — fall back to comm.
    d.pid(12, "brave\n", Some(&status(30, 3)), Some("/usr/bin/something-else"));

    let got = collect(d.path());
    assert_eq!(got.get("Firefox"), Some(&Usage { ram: 10 * 1024, swap: 1024, pids: vec![10] }));
    assert_eq!(got.get("Chromium"), Some(&Usage { ram: 20 * 1024, swap: 2 * 1024, pids: vec![11] }));
    assert_eq!(got.get("Brave"), Some(&Usage { ram: 30 * 1024, swap: 3 * 1024, pids: vec![12] }));
    assert_eq!(got.len(), 3);
}

#[test]
fn collect_skips_unreadable_entries() {
    let d = TempDir::new("skip");
    // No status — skipped.
    d.pid(20, "chrome\n", None, Some("/usr/bin/chrome"));
    // No comm — skipped.
    let dir = d.path().join("21");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("status"), status(1, 1)).unwrap();
    // A complete browser pid next to them is present.
    d.pid(22, "opera\n", Some(&status(7, 0)), None);

    let got = collect(d.path());
    assert_eq!(got.len(), 1);
    assert_eq!(got.get("Opera"), Some(&Usage { ram: 7 * 1024, swap: 0, pids: vec![22] }));
}

#[test]
fn collect_missing_root_is_empty() {
    assert!(collect(&std::env::temp_dir().join("svcctl-browser-no-such-dir-xyz")).is_empty());
    let d = TempDir::new("empty");
    assert!(collect(d.path()).is_empty());
}

#[test]
fn smaps_pss_parsing() {
    let text = "Rss: 100 kB\nPss_Anon: 10 kB\nPss_File: 7 kB\nPss_Shmem: 2 kB\nSwap: 9 kB\nSwapPss: 4 kB\n";
    assert_eq!(svcctl::browser::parse_smaps(text), Some((12 * 1024, 4 * 1024)));
    assert_eq!(svcctl::browser::parse_smaps("Rss: 100 kB\n"), None);
}
