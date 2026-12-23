use std::fs;
use svcctl::programs::{collect, in_service, parse_kernel, parse_zram};

#[test]
fn services_are_recognised_by_cgroup() {
    let own = vec!["a.service".to_string()];
    assert!(in_service("0::/system.slice/docker-abc.scope\n", &own));
    assert!(in_service("0::/user.slice/app.slice/a.service", &own));
    assert!(!in_service("0::/user.slice/app.slice/aa.service", &own));
    assert!(!in_service("", &own));
}

#[test]
fn zram_and_kernel_parsing() {
    assert_eq!(parse_zram("10 5 4096 0 0"), Some(4096));
    assert_eq!(parse_zram("10"), None);
    assert_eq!(parse_kernel("SUnreclaim: 2 kB\nPageTables: 3 kB\nSlab: 100 kB\n"), 5 * 1024);
    assert_eq!(parse_kernel(""), 0);
}

#[test]
fn collect_groups_and_skips() {
    let root = std::env::temp_dir().join(format!("svcctl-prog-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let add = |pid: &str, comm: &str, status: &str, cgroup: &str| {
        let d = root.join(pid);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
        fs::write(d.join("status"), status).unwrap();
        fs::write(d.join("cgroup"), cgroup).unwrap();
    };
    add("1", "node", "RssAnon: 10 kB\nVmSwap: 1 kB\n", "0::/x");
    add("2", "node", "RssAnon: 20 kB\n", "0::/x");
    add("3", "big", "RssAnon: 100 kB\n", "0::/x");
    add("4", "svc", "RssAnon: 999 kB\n", "0::/a.service");
    add("5", "chrome", "RssAnon: 999 kB\n", "0::/x");
    add("6", "kthread", "Name: k\n", "0::/x");
    add("self", "no", "RssAnon: 1 kB\n", "0::/x");
    let list = collect(&root, &["a.service".to_string()]);
    let names: Vec<_> = list.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["big", "node"]);
    assert_eq!((list[1].count, list[1].ram, list[1].swap), (2, 30 * 1024, 1024));
    fs::remove_dir_all(&root).unwrap();
}
