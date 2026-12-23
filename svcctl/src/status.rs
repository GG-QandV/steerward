//! Combines registry, systemd, Docker and cgroups into stack states. Read only.
use crate::docker::Container;
use crate::metrics::{self, Mem};
use crate::registry::{Member, Registry, Stack};
use crate::systemd::Unit;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Running,
    Stopped,
    Partial,
    Starting,
    Failed,
    Unknown,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Running => "running",
            State::Stopped => "stopped",
            State::Partial => "partial",
            State::Starting => "starting",
            State::Failed => "failed",
            State::Unknown => "unknown",
        }
    }
}

#[derive(Debug)]
pub struct StackStatus {
    pub id: String,
    pub title: String,
    pub hidden: bool,
    pub state: State,
    /// "ok" | "fail" | "none"
    pub health: &'static str,
    pub requires: Vec<String>,
    /// cgroup directories of running members
    pub cgroups: Vec<PathBuf>,
    pub mem: Option<Mem>,
    pub cpu_usec: Option<u64>,
    pub error: Option<String>,
}

/// Machine snapshot. `None` — the source is unavailable.
pub struct Host {
    pub containers: Option<Vec<Container>>,
    pub units: Option<HashMap<String, Unit>>,
    pub cgroup_root: PathBuf,
}

pub fn unit_name(m: &Member) -> Option<String> {
    match m {
        Member::Unit(n) => Some(format!("{n}.service")),
        Member::Socket(n) => Some(format!("{n}.socket")),
        Member::Timer(n) => Some(format!("{n}.timer")),
        _ => None,
    }
}

/// All unit names to ask systemd about (registry + own).
pub fn unit_names(reg: &Registry, own: &[String]) -> Vec<String> {
    let mut all: Vec<String> = reg.stacks.iter().flat_map(|s| s.members.iter().filter_map(unit_name)).collect();
    all.extend(own.iter().cloned());
    all.sort();
    all.dedup();
    all
}

pub fn matches<'a>(m: &Member, all: &'a [Container]) -> Vec<&'a Container> {
    all.iter()
        .filter(|c| match m {
            Member::Compose { project, service } => {
                c.project == *project && service.as_ref().is_none_or(|s| c.service == *s)
            }
            Member::Container(n) => c.name == *n,
            _ => false,
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Up,
    Down,
    Starting,
    Failed,
    Unknown,
}

fn container_part(c: &Container) -> Part {
    match c.state.as_str() {
        "running" if c.status.contains("(unhealthy)") => Part::Failed,
        "running" if c.status.contains("(health: starting)") => Part::Starting,
        "running" => Part::Up,
        "restarting" => Part::Failed,
        _ => Part::Down,
    }
}

fn unit_part(u: &Unit) -> Part {
    match u.active.as_str() {
        "active" | "reloading" => Part::Up,
        "activating" => Part::Starting,
        "failed" => Part::Failed,
        _ if u.load == "not-found" => Part::Unknown,
        _ => Part::Down,
    }
}

fn combine(parts: &[Part]) -> State {
    let has = |p| parts.contains(&p);
    if parts.is_empty() || has(Part::Unknown) {
        State::Unknown
    } else if has(Part::Failed) {
        State::Failed
    } else if has(Part::Starting) {
        State::Starting
    } else if has(Part::Up) && has(Part::Down) {
        State::Partial
    } else if has(Part::Up) {
        State::Running
    } else {
        State::Stopped
    }
}

fn collect(host: &Host, stack: &Stack) -> (State, Vec<PathBuf>, Option<String>) {
    let mut parts = Vec::new();
    let mut groups = Vec::new();
    let mut error = None;
    // sockets and timers do not decide the state if there is anything else
    let only_triggers = stack.members.iter().all(|m| matches!(m, Member::Socket(_) | Member::Timer(_)));
    for m in &stack.members {
        match m {
            Member::Compose { .. } | Member::Container(_) => match &host.containers {
                None => {
                    parts.push(Part::Unknown);
                    error = Some("docker unavailable".into());
                }
                Some(all) => {
                    let found = matches(m, all);
                    if found.is_empty() {
                        parts.push(Part::Down);
                    }
                    for c in found {
                        parts.push(container_part(c));
                        if c.state == "running" {
                            groups.push(host.cgroup_root.join(format!("system.slice/docker-{}.scope", c.id)));
                        }
                    }
                }
            },
            Member::Unit(_) | Member::Socket(_) | Member::Timer(_) => {
                let name = unit_name(m).unwrap_or_default();
                match host.units.as_ref().and_then(|u| u.get(&name)) {
                    None => {
                        parts.push(Part::Unknown);
                        error = Some(format!("no data about {name}"));
                    }
                    Some(u) => {
                        if matches!(m, Member::Unit(_)) || only_triggers {
                            parts.push(unit_part(u));
                        }
                        if u.load == "not-found" {
                            error = Some(format!("{name} not found"));
                        }
                        if !u.cgroup.is_empty() {
                            groups.push(host.cgroup_root.join(u.cgroup.trim_start_matches('/')));
                        }
                    }
                }
            }
            Member::App(id) => {
                parts.push(Part::Unknown);
                error = Some(format!("app:{id} — program state is not read yet"));
            }
        }
    }
    (combine(&parts), groups, error)
}

fn measure(groups: &[PathBuf]) -> (Option<Mem>, Option<u64>) {
    let mut mem = Mem::default();
    let mut cpu = 0;
    let mut any = false;
    for (m, c) in groups.iter().filter_map(|g| metrics::read_cgroup(g)) {
        mem.ram += m.ram;
        mem.cache += m.cache;
        mem.swap += m.swap;
        cpu += c;
        any = true;
    }
    (any.then_some(mem), any.then_some(cpu))
}

/// Everything running but not described in the registry.
fn leftovers(reg: &Registry, host: &Host, own: &[String]) -> Option<Stack> {
    let claimed_units: HashSet<String> = reg.stacks.iter().flat_map(|s| s.members.iter().filter_map(unit_name)).collect();
    let claimed: HashSet<&str> = host
        .containers
        .iter()
        .flat_map(|all| reg.stacks.iter().flat_map(|s| &s.members).flat_map(|m| matches(m, all)))
        .map(|c| c.id.as_str())
        .collect();
    let mut members: Vec<Member> = own
        .iter()
        .filter(|n| !claimed_units.contains(*n))
        .filter(|n| host.units.as_ref().and_then(|u| u.get(*n)).is_some_and(|u| u.active == "active"))
        .filter_map(|n| n.strip_suffix(".service").map(|s| Member::Unit(s.into())))
        .collect();
    members.extend(
        host.containers
            .iter()
            .flatten()
            .filter(|c| c.state == "running" && !claimed.contains(c.id.as_str()))
            .map(|c| Member::Container(c.name.clone())),
    );
    (!members.is_empty()).then(|| Stack {
        id: "other".into(),
        title: "Other".into(),
        members,
        ..Default::default()
    })
}

/// `check` — HTTP check (replaced in tests). Called only for running stacks.
pub fn build(reg: &Registry, host: &Host, own: &[String], check: &dyn Fn(&str) -> bool) -> Vec<StackStatus> {
    let other = leftovers(reg, host, own);
    reg.stacks
        .iter()
        .chain(other.iter())
        .map(|s| {
            let (mut state, cgroups, error) = collect(host, s);
            let mut health = "none";
            if let (State::Running, Some(url)) = (state, &s.health) {
                if check(url) {
                    health = "ok";
                } else {
                    health = "fail";
                    state = State::Partial;
                }
            }
            let (mem, cpu_usec) = measure(&cgroups);
            StackStatus {
                id: s.id.clone(),
                title: s.title.clone(),
                hidden: s.hidden,
                state,
                health,
                requires: s.requires.clone(),
                cgroups,
                mem,
                cpu_usec,
                error,
            }
        })
        .collect()
}
