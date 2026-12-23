//! Start, stop, restart, logs and autostart. All access to the machine goes through `Sys`.
use crate::docker::Container;
use crate::registry::{Member, Registry, Stack};
use crate::status::{matches, unit_name, State, StackStatus};

pub trait Sys {
    /// Current state of every stack in the registry.
    fn statuses(&self) -> Vec<StackStatus>;
    fn containers(&self) -> Result<Vec<Container>, String>;
    /// `ActiveState` of a unit.
    fn unit_active(&self, unit: &str) -> String;
    /// Run a command with a timeout; returns the combined output.
    fn run(&self, argv: &[String], timeout_s: u32) -> Result<String, String>;
    fn sleep_ms(&self, ms: u64);
}

#[derive(Debug, PartialEq)]
pub enum Fail {
    /// code 2
    BadArg(String),
    /// code 3: refused by a rule
    Refused(String),
    /// code 4: the command ran or failed, but the state was not confirmed
    NotConfirmed(String),
    /// code 5
    Timeout(String),
}

impl Fail {
    pub fn code(&self) -> u8 {
        match self {
            Fail::BadArg(_) => 2,
            Fail::Refused(_) => 3,
            Fail::NotConfirmed(_) => 4,
            Fail::Timeout(_) => 5,
        }
    }
    pub fn message(&self) -> &str {
        match self {
            Fail::BadArg(m) | Fail::Refused(m) | Fail::NotConfirmed(m) | Fail::Timeout(m) => m,
        }
    }
}

const POLL_MS: u64 = 500;
pub const READY_S: u64 = 180;
pub const STOP_S: u64 = 30;

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

fn expand(path: &str) -> String {
    match (path.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => path.to_string(),
    }
}

fn target<'a>(reg: &'a Registry, id: &str) -> Result<&'a Stack, Fail> {
    if id == "other" {
        return Err(Fail::Refused("'Other' is display only: add the service to the registry".into()));
    }
    let s = reg.stack(id).ok_or_else(|| Fail::BadArg(format!("no such stack: {id}")))?;
    if s.members.iter().any(|m| matches!(m, Member::App(_))) {
        return Err(Fail::Refused(format!("{id}: managing programs is not implemented yet")));
    }
    Ok(s)
}

/// Stacks that need `id`, directly or through others.
pub fn dependents(reg: &Registry, id: &str) -> Vec<String> {
    reg.stacks
        .iter()
        .filter(|s| s.id != id)
        .filter(|s| reg.start_order(&s.id).is_ok_and(|o| o.iter().any(|x| x == id)))
        .map(|s| s.id.clone())
        .collect()
}

fn status_of<S: Sys + ?Sized>(sys: &S, id: &str) -> Option<StackStatus> {
    sys.statuses().into_iter().find(|s| s.id == id)
}

/// Start order of members: sockets, containers, services, timers. Stop goes in reverse.
fn rank(m: &Member) -> u8 {
    match m {
        Member::Socket(_) => 0,
        Member::Compose { .. } | Member::Container(_) => 1,
        Member::Unit(_) => 2,
        Member::Timer(_) => 3,
        Member::App(_) => 4,
    }
}

fn start_members<S: Sys + ?Sized>(reg: &Registry, sys: &S, stack: &Stack) -> Result<(), Fail> {
    let mut members: Vec<&Member> = stack.members.iter().collect();
    members.sort_by_key(|m| rank(m));
    let fail = |e: String| Fail::NotConfirmed(format!("{}: {e}", stack.id));
    for m in members {
        match m {
            Member::Unit(_) | Member::Socket(_) | Member::Timer(_) => {
                let name = unit_name(m).unwrap_or_default();
                sys.run(&argv(&["systemctl", "--user", "start", "--", &name]), 60).map_err(fail)?;
            }
            Member::Compose { project, service } => {
                let all = sys.containers().map_err(fail)?;
                let found = matches(m, &all);
                if found.is_empty() {
                    let dir = reg.compose.get(project).map(|d| expand(d)).unwrap_or_default();
                    let mut cmd = argv(&["docker", "compose", "--project-directory", &dir, "-f"]);
                    cmd.push(format!("{dir}/docker-compose.yml"));
                    cmd.extend(argv(&["-p", project, "up", "-d", "--no-recreate"]));
                    if let Some(s) = service {
                        cmd.extend(argv(&["--no-deps", s]));
                    }
                    sys.run(&cmd, 180).map_err(fail)?;
                } else {
                    let mut cmd = argv(&["docker", "start"]);
                    cmd.extend(found.iter().filter(|c| c.state != "running").map(|c| c.id.clone()));
                    if cmd.len() > 2 {
                        sys.run(&cmd, 60).map_err(fail)?;
                    }
                }
            }
            Member::Container(n) => {
                sys.run(&argv(&["docker", "start", n]), 60).map_err(fail)?;
            }
            Member::App(_) => {}
        }
    }
    Ok(())
}

fn wait_ready<S: Sys + ?Sized>(sys: &S, id: &str) -> Result<(), Fail> {
    let mut last = State::Unknown;
    for _ in 0..(READY_S * 1000 / POLL_MS) {
        match status_of(sys, id) {
            Some(s) if s.state == State::Running => return Ok(()),
            Some(s) if s.state == State::Failed => {
                return Err(Fail::NotConfirmed(format!("{id}: state is failed")))
            }
            Some(s) => last = s.state,
            None => {}
        }
        sys.sleep_ms(POLL_MS);
    }
    Err(Fail::Timeout(format!("{id}: not ready after {READY_S} s (state {})", last.as_str())))
}

/// Start: dependencies first, each until ready. Returns what was actually started.
pub fn start<S: Sys + ?Sized>(reg: &Registry, sys: &S, id: &str) -> Result<Vec<String>, Fail> {
    target(reg, id)?;
    let order = reg.start_order(id).map_err(Fail::BadArg)?;
    for dep in &order {
        target(reg, dep)?;
    }
    let mut started = Vec::new();
    for dep in &order {
        if status_of(sys, dep).is_some_and(|s| s.state == State::Running) {
            continue;
        }
        let stack = target(reg, dep)?;
        start_members(reg, sys, stack)?;
        wait_ready(sys, dep)
            .map_err(|e| if dep == id { e } else { Fail::NotConfirmed(format!("dependency did not start — {}", e.message())) })?;
        started.push(dep.clone());
    }
    Ok(started)
}

/// Stack members that are still running (timers and sockets included).
fn still_up<S: Sys + ?Sized>(sys: &S, stack: &Stack) -> Result<Vec<String>, String> {
    let all = if stack.members.iter().any(|m| matches!(m, Member::Compose { .. } | Member::Container(_))) {
        sys.containers()?
    } else {
        Vec::new()
    };
    let mut up = Vec::new();
    for m in &stack.members {
        match unit_name(m) {
            Some(name) => {
                if matches!(sys.unit_active(&name).as_str(), "active" | "activating" | "reloading" | "deactivating") {
                    up.push(name);
                }
            }
            None => up.extend(
                matches(m, &all)
                    .iter()
                    .filter(|c| matches!(c.state.as_str(), "running" | "restarting" | "paused"))
                    .map(|c| c.name.clone()),
            ),
        }
    }
    Ok(up)
}

fn stop_members<S: Sys + ?Sized>(sys: &S, stack: &Stack) -> Result<(), Fail> {
    // timers and sockets first, otherwise they bring the service back
    let mut members: Vec<&Member> = stack.members.iter().rev().collect();
    members.sort_by_key(|m| match m {
        Member::Timer(_) => 0,
        Member::Socket(_) => 1,
        Member::Unit(_) => 2,
        _ => 3,
    });
    let fail = |e: String| Fail::NotConfirmed(format!("{}: {e}", stack.id));
    for m in members {
        match unit_name(m) {
            Some(name) => {
                sys.run(&argv(&["systemctl", "--user", "stop", "--", &name]), 60).map_err(fail)?;
            }
            None => {
                let all = sys.containers().map_err(fail)?;
                let mut cmd = argv(&["docker", "stop"]);
                cmd.extend(
                    matches(m, &all)
                        .iter()
                        .filter(|c| matches!(c.state.as_str(), "running" | "restarting" | "paused"))
                        .map(|c| c.id.clone()),
                );
                if cmd.len() > 2 {
                    sys.run(&cmd, 60).map_err(fail)?;
                }
            }
        }
    }
    for _ in 0..(STOP_S * 1000 / POLL_MS) {
        if still_up(sys, stack).map_err(fail)?.is_empty() {
            clear_failed(sys, stack);
            return Ok(());
        }
        sys.sleep_ms(POLL_MS);
    }
    let left = still_up(sys, stack).map_err(fail)?;
    Err(Fail::Timeout(format!("{}: did not stop: {}", stack.id, left.join(", "))))
}

/// Some services exit with an error on SIGTERM and stay `failed` although they were stopped on
/// request: clear the mark so the stack counts as stopped and can be started again.
fn clear_failed<S: Sys + ?Sized>(sys: &S, stack: &Stack) {
    for m in &stack.members {
        if let Some(name) = unit_name(m) {
            if sys.unit_active(&name) == "failed" {
                let _ = sys.run(&argv(&["systemctl", "--user", "reset-failed", "--", &name]), 15);
            }
        }
    }
}

/// Stops own members only; refused while a dependent stack is running (or unknown).
pub fn stop<S: Sys + ?Sized>(reg: &Registry, sys: &S, id: &str) -> Result<(), Fail> {
    let stack = target(reg, id)?;
    let deps = dependents(reg, id);
    let now = sys.statuses();
    let busy: Vec<String> = deps
        .into_iter()
        .filter(|d| now.iter().any(|s| s.id == *d && s.state != State::Stopped))
        .collect();
    if !busy.is_empty() {
        return Err(Fail::Refused(format!("{id} is needed by: {} — stop those first", busy.join(", "))));
    }
    stop_members(sys, stack)
}

/// Restarts own members; dependents do not block it, they reconnect.
pub fn restart<S: Sys + ?Sized>(reg: &Registry, sys: &S, id: &str) -> Result<(), Fail> {
    let stack = target(reg, id)?;
    stop_members(sys, stack)?;
    start(reg, sys, id).map(|_| ())
}

pub fn logs<S: Sys + ?Sized>(reg: &Registry, sys: &S, id: &str, tail: u32) -> Result<String, Fail> {
    let stack = reg.stack(id).ok_or_else(|| Fail::BadArg(format!("no such stack: {id}")))?;
    let tail = tail.clamp(1, 200).to_string();
    let mut out = String::new();
    let mut add = |title: &str, res: Result<String, String>| {
        out.push_str(&format!("== {title}\n"));
        match res {
            Ok(t) => out.push_str(&t),
            Err(e) => out.push_str(&format!("! {e}\n")),
        }
    };
    for m in &stack.members {
        match m {
            Member::Unit(_) => {
                let name = unit_name(m).unwrap_or_default();
                let cmd = argv(&["journalctl", "--user", "-u", &name, "-n", &tail, "--no-pager"]);
                add(&name, sys.run(&cmd, 15));
            }
            Member::Compose { .. } | Member::Container(_) => {
                let all = sys.containers().map_err(Fail::NotConfirmed)?;
                for c in matches(m, &all) {
                    add(&c.name, sys.run(&argv(&["docker", "logs", "--tail", &tail, &c.id]), 15));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Actual autostart state: every service enabled, every container policy other than `no`.
pub fn autostart_state<S: Sys + ?Sized>(reg: &Registry, sys: &S, id: &str) -> bool {
    let Some(stack) = reg.stack(id) else { return false };
    let all = sys.containers().unwrap_or_default();
    let mut seen = false;
    for m in &stack.members {
        match m {
            Member::Unit(_) | Member::Socket(_) => {
                let name = unit_name(m).unwrap_or_default();
                seen = true;
                let out = sys.run(&argv(&["systemctl", "--user", "is-enabled", "--", &name]), 15);
                if !out.is_ok_and(|o| o.trim() == "enabled") {
                    return false;
                }
            }
            Member::Compose { .. } | Member::Container(_) => {
                for c in matches(m, &all) {
                    seen = true;
                    let cmd = argv(&["docker", "inspect", "-f", "{{.HostConfig.RestartPolicy.Name}}", &c.id]);
                    if !sys.run(&cmd, 15).is_ok_and(|o| !matches!(o.trim(), "" | "no")) {
                        return false;
                    }
                }
            }
            _ => {}
        }
    }
    seen
}

/// Apply the autostart policy to the members of one stack.
fn apply_autostart<S: Sys + ?Sized>(sys: &S, stack: &Stack, on: bool) -> Result<(), Fail> {
    let fail = |e: String| Fail::NotConfirmed(format!("{}: {e}", stack.id));
    for m in &stack.members {
        match m {
            Member::Unit(_) | Member::Socket(_) | Member::Timer(_) => {
                let name = unit_name(m).unwrap_or_default();
                let verb = if on { "enable" } else { "disable" };
                // a unit without [Install] cannot be enabled — `boot` will start it
                let res = sys.run(&argv(&["systemctl", "--user", verb, "--", &name]), 30);
                if !on {
                    res.map_err(fail)?;
                }
            }
            Member::Compose { .. } | Member::Container(_) => {
                let all = sys.containers().map_err(fail)?;
                let policy = if on { "--restart=unless-stopped" } else { "--restart=no" };
                for c in matches(m, &all) {
                    sys.run(&argv(&["docker", "update", policy, &c.id]), 30).map_err(fail)?;
                }
            }
            Member::App(_) => {}
        }
    }
    Ok(())
}

/// Enables together with `requires`; cannot disable while a dependent is marked.
/// `list` — marked stacks; returns the new list.
pub fn autostart<S: Sys + ?Sized>(
    reg: &Registry,
    sys: &S,
    id: &str,
    on: bool,
    list: &[String],
) -> Result<Vec<String>, Fail> {
    target(reg, id)?;
    let mut new: Vec<String> = list.to_vec();
    if on {
        for dep in reg.start_order(id).map_err(Fail::BadArg)? {
            apply_autostart(sys, target(reg, &dep)?, true)?;
            if !new.contains(&dep) {
                new.push(dep);
            }
        }
    } else {
        let busy: Vec<String> = dependents(reg, id)
            .into_iter()
            .filter(|d| list.contains(d) || autostart_state(reg, sys, d))
            .collect();
        if !busy.is_empty() {
            return Err(Fail::Refused(format!("{id} is needed at autostart by: {}", busy.join(", "))));
        }
        apply_autostart(sys, target(reg, id)?, false)?;
        new.retain(|x| x != id);
    }
    Ok(new)
}
