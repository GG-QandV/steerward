//! The real machine: state collection and command execution.
use crate::actions::Sys;
use crate::docker::{self, Container};
use crate::registry::Registry;
use crate::status::{self, Host, StackStatus};
use crate::{health, systemd};
use std::collections::{HashMap, HashSet};
use std::process::Command;

/// Docker, systemd and HTTP checks are queried in parallel.
pub fn statuses(reg: &Registry) -> Vec<StackStatus> {
    let (containers, own, units, healthy) = std::thread::scope(|sc| {
        let docker = sc.spawn(|| docker::list().ok());
        let checks: Vec<_> = reg
            .stacks
            .iter()
            .filter_map(|s| s.health.as_deref())
            .map(|url| (url, sc.spawn(move || health::check(url))))
            .collect();
        let mut own = systemd::own_services();
        let active: HashSet<String> = systemd::active_services().into_iter().collect();
        own.retain(|n| active.contains(n));
        let units = systemd::show(&status::unit_names(reg, &own)).ok();
        let healthy: HashMap<&str, bool> =
            checks.into_iter().map(|(url, h)| (url, h.join().unwrap_or(false))).collect();
        (docker.join().ok().flatten(), own, units, healthy)
    });
    let host = Host { containers, units, cgroup_root: "/sys/fs/cgroup".into() };
    status::build(reg, &host, &own, &|url| healthy.get(url).copied().unwrap_or(false))
}

pub struct Live<'a>(pub &'a Registry);

impl Sys for Live<'_> {
    fn statuses(&self) -> Vec<StackStatus> {
        statuses(self.0)
    }
    fn containers(&self) -> Result<Vec<Container>, String> {
        docker::list()
    }
    fn unit_active(&self, unit: &str) -> String {
        systemd::show(&[unit.to_string()])
            .ok()
            .and_then(|m| m.get(unit).map(|u| u.active.clone()))
            .unwrap_or_else(|| "unknown".into())
    }
    fn run(&self, argv: &[String], timeout_s: u32) -> Result<String, String> {
        let out = Command::new("timeout")
            .arg(timeout_s.to_string())
            .args(argv)
            .output()
            .map_err(|e| format!("{}: {e}", argv[0]))?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        if out.status.success() {
            Ok(text)
        } else {
            let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
            Err(format!("{} {}: code {:?} {last}", argv[0], argv.get(1).map_or("", String::as_str), out.status.code()))
        }
    }
    fn sleep_ms(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}
