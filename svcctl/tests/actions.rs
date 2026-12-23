use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use svcctl::actions::{self, Fail, Sys};
use svcctl::docker::Container;
use svcctl::registry::Registry;
use svcctl::status::{build, unit_name, Host};
use svcctl::systemd::Unit;

const REG: &str = r#"
[compose]
db = "~/db"
app = "~/app"
[stack.db]
members = ["compose:db"]
[stack.app]
members = ["compose:app/web", "unit:helper", "timer:helper-tick", "socket:helper-sock"]
requires = ["db"]
[stack.svc]
members = ["timer:svc-tick", "unit:svc", "socket:svc-sock"]
[stack.prog]
members = ["app:someprog"]
"#;

#[derive(Clone)]
struct UnitFake {
    active: String,
    enabled: bool,
}

#[derive(Default)]
struct Inner {
    units: HashMap<String, UnitFake>,
    containers: Vec<Container>,
    calls: Vec<Vec<String>>,
    policies: HashMap<String, String>,
    no_start_units: HashSet<String>,
    no_stop_units: HashSet<String>,
    no_up_projects: HashSet<String>,
    no_start_containers: HashSet<String>,
    next_id: usize,
}

struct FakeSys {
    reg: Registry,
    inner: RefCell<Inner>,
}

impl FakeSys {
    fn new(text: &str) -> Self {
        let reg = Registry::parse(text).unwrap();
        let mut inner = Inner::default();
        for s in &reg.stacks {
            for m in &s.members {
                if let Some(name) = unit_name(m) {
                    inner.units.entry(name).or_insert_with(|| UnitFake {
                        active: "inactive".to_string(),
                        enabled: false,
                    });
                }
            }
        }
        FakeSys {
            reg,
            inner: RefCell::new(inner),
        }
    }

    fn calls(&self) -> Vec<Vec<String>> {
        self.inner.borrow().calls.clone()
    }

    fn clear_calls(&self) {
        self.inner.borrow_mut().calls.clear();
    }

    fn add_container(&self, c: Container) {
        let mut inner = self.inner.borrow_mut();
        inner
            .policies
            .entry(c.id.clone())
            .or_insert_with(|| "no".to_string());
        inner.containers.push(c);
    }

    fn block_stop_unit(&self, name: &str) {
        self.inner.borrow_mut().no_stop_units.insert(name.to_string());
    }

    fn block_up(&self, project: &str) {
        self.inner.borrow_mut().no_up_projects.insert(project.to_string());
    }
}

fn container(id: &str, name: &str, state: &str, project: &str, service: &str) -> Container {
    Container {
        id: id.to_string(),
        name: name.to_string(),
        state: state.to_string(),
        status: if state == "running" {
            "Up 1 min".to_string()
        } else {
            "Exited (0) 1 min ago".to_string()
        },
        project: project.to_string(),
        service: service.to_string(),
    }
}

impl Sys for FakeSys {
    fn statuses(&self) -> Vec<svcctl::status::StackStatus> {
        let inner = self.inner.borrow();
        let units: HashMap<String, Unit> = inner
            .units
            .iter()
            .map(|(name, u)| {
                (
                    name.clone(),
                    Unit {
                        load: "loaded".to_string(),
                        active: u.active.clone(),
                        cgroup: String::new(),
                    },
                )
            })
            .collect();
        let host = Host {
            containers: Some(inner.containers.clone()),
            units: Some(units),
            cgroup_root: PathBuf::from("/nonexistent"),
        };
        build(&self.reg, &host, &[], &|_| true)
    }

    fn containers(&self) -> Result<Vec<Container>, String> {
        Ok(self.inner.borrow().containers.clone())
    }

    fn unit_active(&self, unit: &str) -> String {
        self.inner
            .borrow()
            .units
            .get(unit)
            .map(|u| u.active.clone())
            .unwrap_or_else(|| "inactive".to_string())
    }

    fn run(&self, argv: &[String], _timeout_s: u32) -> Result<String, String> {
        let mut inner = self.inner.borrow_mut();
        inner.calls.push(argv.to_vec());
        if argv.is_empty() {
            return Ok(String::new());
        }
        match argv[0].as_str() {
            "systemctl" if argv.len() >= 4 && argv[1] == "--user" => {
                let verb = argv[2].as_str();
                let name = argv[argv.len() - 1].clone();
                let blocked_start = inner.no_start_units.contains(&name);
                let blocked_stop = inner.no_stop_units.contains(&name);
                let unit = inner
                    .units
                    .entry(name.clone())
                    .or_insert_with(|| UnitFake {
                        active: "inactive".to_string(),
                        enabled: false,
                    });
                match verb {
                    "start" => {
                        if !blocked_start {
                            unit.active = "active".to_string();
                        }
                    }
                    "stop" => {
                        if !blocked_stop {
                            unit.active = "inactive".to_string();
                        }
                    }
                    "enable" => unit.enabled = true,
                    "disable" => unit.enabled = false,
                    "is-enabled" => {
                        return Ok(if unit.enabled {
                            "enabled\n".to_string()
                        } else {
                            "disabled\n".to_string()
                        })
                    }
                    _ => {}
                }
                Ok(String::new())
            }
            "docker" if argv.len() >= 2 => match argv[1].as_str() {
                "start" => {
                    let blocked = inner.no_start_containers.clone();
                    for arg in &argv[2..] {
                        if blocked.contains(arg) {
                            continue;
                        }
                        for c in inner.containers.iter_mut() {
                            if (c.id == *arg || c.name == *arg) && !blocked.contains(&c.id) {
                                c.state = "running".to_string();
                                c.status = "Up".to_string();
                            }
                        }
                    }
                    Ok(String::new())
                }
                "stop" => {
                    for arg in &argv[2..] {
                        for c in inner.containers.iter_mut() {
                            if c.id == *arg || c.name == *arg {
                                c.state = "exited".to_string();
                                c.status = "Exited (0)".to_string();
                            }
                        }
                    }
                    Ok(String::new())
                }
                "update" => {
                    if argv.len() >= 4 {
                        let policy = argv[2]
                            .strip_prefix("--restart=")
                            .unwrap_or(&argv[2])
                            .to_string();
                        inner.policies.insert(argv[3].clone(), policy);
                    }
                    Ok(String::new())
                }
                "inspect" => {
                    let id = argv[argv.len() - 1].clone();
                    Ok(format!(
                        "{}\n",
                        inner.policies.get(&id).map(|s| s.as_str()).unwrap_or("no")
                    ))
                }
                "logs" => Ok("fake logs\n".to_string()),
                "compose" => {
                    let project = argv
                        .iter()
                        .position(|a| a == "-p")
                        .and_then(|i| argv.get(i + 1))
                        .cloned()
                        .unwrap_or_default();
                    let service = argv
                        .iter()
                        .position(|a| a == "--no-deps")
                        .and_then(|i| argv.get(i + 1))
                        .cloned();
                    if inner.no_up_projects.contains(&project) {
                        return Ok(String::new());
                    }
                    let svc = service.unwrap_or_else(|| "main".to_string());
                    if let Some(c) = inner
                        .containers
                        .iter_mut()
                        .find(|c| c.project == project && c.service == svc)
                    {
                        c.state = "running".to_string();
                        c.status = "Up".to_string();
                    } else {
                        inner.next_id += 1;
                        let id = format!("{project}-{svc}-{}", inner.next_id);
                        let name = id.clone();
                        inner.policies.insert(id.clone(), "no".to_string());
                        inner.containers.push(Container {
                            id,
                            name,
                            state: "running".to_string(),
                            status: "Up".to_string(),
                            project,
                            service: svc,
                        });
                    }
                    Ok(String::new())
                }
                _ => Ok(String::new()),
            },
            "journalctl" => Ok("fake journal\n".to_string()),
            _ => Ok(String::new()),
        }
    }

    fn sleep_ms(&self, _ms: u64) {}
}

fn setup() -> (Registry, FakeSys) {
    let reg = Registry::parse(REG).unwrap();
    (reg, FakeSys::new(REG))
}

fn has_token(call: &[String], token: &str) -> bool {
    call.iter().any(|a| a == token)
}

fn idx_where(calls: &[Vec<String>], pred: impl Fn(&Vec<String>) -> bool) -> Option<usize> {
    calls.iter().position(pred)
}

fn assert_no_dangerous(calls: &[Vec<String>]) {
    for call in calls {
        for bad in ["down", "rm", "prune", "-v"] {
            assert!(
                !has_token(call, bad),
                "dangerous command {bad} in call {call:?}"
            );
        }
    }
}

fn code_of<T>(res: &Result<T, Fail>) -> u8 {
    match res {
        Err(e) => e.code(),
        Ok(_) => panic!("an error was expected"),
    }
}

#[test]
fn start_runs_dependencies_first() {
    let (reg, sys) = setup();
    let started = actions::start(&reg, &sys, "app").unwrap();
    assert_eq!(started, ["db", "app"]);
    let calls = sys.calls();
    let db_up = idx_where(&calls, |c| {
        has_token(c, "compose")
            && has_token(c, "up")
            && c.iter()
                .position(|a| a == "-p")
                .is_some_and(|p| c.get(p + 1).map(|s| s.as_str()) == Some("db"))
    })
    .expect("no compose up for db");
    let app_first = idx_where(&calls, |c| {
        (has_token(c, "helper.service") && has_token(c, "start"))
            || (has_token(c, "helper-sock.socket") && has_token(c, "start"))
            || (has_token(c, "compose")
                && has_token(c, "up")
                && c.iter()
                    .position(|a| a == "-p")
                    .is_some_and(|p| c.get(p + 1).map(|s| s.as_str()) == Some("app")))
    })
    .expect("app members were not started");
    assert!(db_up < app_first, "db must start before app: {calls:?}");
    assert_no_dangerous(&calls);
}

#[test]
fn start_socket_before_service_timer_last() {
    let (reg, sys) = setup();
    actions::start(&reg, &sys, "svc").unwrap();
    let calls = sys.calls();
    let pos = |unit: &str| {
        idx_where(&calls, |c| has_token(c, "systemctl") && has_token(c, "start") && has_token(c, unit))
            .unwrap_or_else(|| panic!("no start {unit} in {calls:?}"))
    };
    assert!(pos("svc-sock.socket") < pos("svc.service"), "{calls:?}");
    assert!(pos("svc.service") < pos("svc-tick.timer"), "{calls:?}");
    assert_no_dangerous(&calls);
}

#[test]
fn stop_timer_and_socket_first() {
    let (reg, sys) = setup();
    actions::start(&reg, &sys, "svc").unwrap();
    sys.clear_calls();
    actions::stop(&reg, &sys, "svc").unwrap();
    let calls = sys.calls();
    let pos = |unit: &str| {
        idx_where(&calls, |c| has_token(c, "systemctl") && has_token(c, "stop") && has_token(c, unit))
            .unwrap_or_else(|| panic!("no stop {unit} in {calls:?}"))
    };
    assert!(pos("svc-tick.timer") < pos("svc-sock.socket"), "{calls:?}");
    assert!(pos("svc-sock.socket") < pos("svc.service"), "{calls:?}");
    assert_no_dangerous(&calls);
}

#[test]
fn stop_common_stack_refused_code3_without_commands() {
    let (reg, sys) = setup();
    actions::start(&reg, &sys, "app").unwrap();
    sys.clear_calls();
    let res = actions::stop(&reg, &sys, "db");
    assert_eq!(code_of(&res), 3);
    assert!(matches!(res, Err(Fail::Refused(_))));
    assert!(sys.calls().is_empty(), "a refusal must run no commands: {:?}", sys.calls());
    assert_no_dangerous(&sys.calls());
}

#[test]
fn other_and_app_members_refused_code3() {
    let (reg, sys) = setup();
    assert_eq!(code_of(&actions::start(&reg, &sys, "other")), 3);
    assert_eq!(code_of(&actions::stop(&reg, &sys, "other")), 3);
    assert_eq!(code_of(&actions::start(&reg, &sys, "prog")), 3);
    assert_eq!(code_of(&actions::stop(&reg, &sys, "prog")), 3);
    assert_eq!(
        code_of(&actions::autostart(&reg, &sys, "other", true, &[])),
        3
    );
    assert_no_dangerous(&sys.calls());
}

#[test]
fn unknown_stack_code2() {
    let (reg, sys) = setup();
    assert_eq!(code_of(&actions::start(&reg, &sys, "nope")), 2);
    assert_eq!(code_of(&actions::stop(&reg, &sys, "nope")), 2);
    assert_eq!(code_of(&actions::logs(&reg, &sys, "nope", 10)), 2);
    assert_eq!(code_of(&actions::autostart(&reg, &sys, "nope", true, &[])), 2);
    assert!(sys.calls().is_empty(), "{:?}", sys.calls());
}

#[test]
fn dependency_not_up_code4_main_not_started() {
    let (reg, sys) = setup();
    sys.block_up("db");
    let res = actions::start(&reg, &sys, "app");
    assert_eq!(code_of(&res), 4);
    assert!(matches!(res, Err(Fail::NotConfirmed(_))));
    let calls = sys.calls();
    assert!(
        !calls.iter().any(|c| has_token(c, "helper.service") && has_token(c, "start")),
        "app must not be started: {calls:?}"
    );
    assert!(
        !calls.iter().any(|c| {
            has_token(c, "compose")
                && c.iter()
                    .position(|a| a == "-p")
                    .is_some_and(|p| c.get(p + 1).map(|s| s.as_str()) == Some("app"))
        }),
        "compose up app must not be called: {calls:?}"
    );
    assert_no_dangerous(&calls);
}

#[test]
fn not_stopped_code5() {
    let (reg, sys) = setup();
    actions::start(&reg, &sys, "svc").unwrap();
    sys.block_stop_unit("svc.service");
    sys.clear_calls();
    let res = actions::stop(&reg, &sys, "svc");
    assert_eq!(code_of(&res), 5);
    assert!(matches!(res, Err(Fail::Timeout(_))));
    assert!(
        sys.calls()
            .iter()
            .any(|c| has_token(c, "stop") && has_token(c, "svc.service")),
        "stop should have been sent: {:?}",
        sys.calls()
    );
    assert_no_dangerous(&sys.calls());
}

#[test]
fn already_running_not_started_again() {
    let (reg, sys) = setup();
    let first = actions::start(&reg, &sys, "app").unwrap();
    assert_eq!(first, ["db", "app"]);
    sys.clear_calls();
    let second = actions::start(&reg, &sys, "app").unwrap();
    assert!(second.is_empty(), "nothing must be started again: {second:?}");
    assert!(sys.calls().is_empty(), "there must be no commands: {:?}", sys.calls());
}

#[test]
fn compose_up_only_without_containers_with_flags() {
    let (reg, sys) = setup();
    actions::start(&reg, &sys, "app").unwrap();
    let calls = sys.calls();
    let ups: Vec<&Vec<String>> = calls
        .iter()
        .filter(|c| has_token(c, "compose") && has_token(c, "up"))
        .collect();
    assert_eq!(ups.len(), 2, "one up per stack: {calls:?}");
    for up in &ups {
        assert!(has_token(up, "--no-recreate"), "no --no-recreate: {up:?}");
    }
    let app_up = ups
        .iter()
        .find(|c| {
            c.iter()
                .position(|a| a == "-p")
                .is_some_and(|p| c[p + 1] == "app")
        })
        .expect("no up app");
    assert!(has_token(app_up, "--no-deps"), "no --no-deps: {app_up:?}");
    assert!(has_token(app_up, "web"), "no web service: {app_up:?}");
    assert_no_dangerous(&calls);

    let (reg2, sys2) = setup();
    sys2.add_container(container("db1", "db-main-1", "exited", "db", "main"));
    sys2.add_container(container("web1", "app-web-1", "exited", "app", "web"));
    actions::start(&reg2, &sys2, "app").unwrap();
    let calls2 = sys2.calls();
    assert!(
        !calls2.iter().any(|c| has_token(c, "compose") && has_token(c, "up")),
        "up is forbidden when containers exist: {calls2:?}"
    );
    assert!(
        calls2.iter().any(|c| has_token(c, "start") && has_token(c, "db1")),
        "no docker start db1: {calls2:?}"
    );
    assert!(
        calls2.iter().any(|c| has_token(c, "start") && has_token(c, "web1")),
        "no docker start web1: {calls2:?}"
    );
    assert_no_dangerous(&calls2);
}

#[test]
fn autostart_on_includes_requires() {
    let (reg, sys) = setup();
    sys.add_container(container("db1", "db-main-1", "running", "db", "main"));
    sys.add_container(container("web1", "app-web-1", "running", "app", "web"));
    let list = actions::autostart(&reg, &sys, "app", true, &[]).unwrap();
    assert_eq!(list, ["db", "app"]);
    let calls = sys.calls();
    assert!(
        calls.iter().any(|c| has_token(c, "enable") && has_token(c, "helper.service")),
        "no enable helper: {calls:?}"
    );
    for id in ["db1", "web1"] {
        assert!(
            calls
                .iter()
                .any(|c| has_token(c, "update") && has_token(c, "--restart=unless-stopped") && has_token(c, id)),
            "no docker update for {id}: {calls:?}"
        );
    }
    assert!(actions::autostart_state(&reg, &sys, "app"));
    assert_no_dangerous(&sys.calls());
}

#[test]
fn autostart_off_refused_when_dependent_marked() {
    let (reg, sys) = setup();
    sys.add_container(container("web1", "app-web-1", "running", "app", "web"));
    let marked = vec!["db".to_string(), "app".to_string()];
    let res = actions::autostart(&reg, &sys, "db", false, &marked);
    assert_eq!(code_of(&res), 3);
    assert!(matches!(res, Err(Fail::Refused(_))));
    assert!(
        sys.calls().is_empty(),
        "a refusal must run no commands: {:?}",
        sys.calls()
    );

    let list = actions::autostart(&reg, &sys, "app", false, &marked).unwrap();
    assert_eq!(list, ["db"]);
    let calls = sys.calls();
    assert!(
        calls.iter().any(|c| has_token(c, "disable") && has_token(c, "helper.service")),
        "no disable helper: {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|c| has_token(c, "update") && has_token(c, "--restart=no") && has_token(c, "web1")),
        "no docker update --restart=no: {calls:?}"
    );
    assert_no_dangerous(&calls);
}

#[test]
fn logs_tail_clamped_to_200() {
    let (reg, sys) = setup();
    sys.add_container(container("web1", "app-web-1", "running", "app", "web"));
    let out = actions::logs(&reg, &sys, "app", 5000).unwrap();
    assert!(out.contains("helper.service"), "no unit section: {out}");
    let calls = sys.calls();
    let log_calls: Vec<&Vec<String>> = calls
        .iter()
        .filter(|c| has_token(c, "journalctl") || (has_token(c, "docker") && has_token(c, "logs")))
        .collect();
    assert!(!log_calls.is_empty(), "no log calls: {calls:?}");
    for c in &log_calls {
        assert!(has_token(c, "200"), "tail not capped at 200: {c:?}");
        assert!(!has_token(c, "5000"), "raw tail slipped through: {c:?}");
    }
    let docker_logs = log_calls
        .iter()
        .find(|c| has_token(c, "docker"))
        .expect("no docker logs");
    let tail_pos = docker_logs.iter().position(|a| a == "--tail").unwrap();
    assert_eq!(docker_logs[tail_pos + 1], "200");

    sys.clear_calls();
    actions::logs(&reg, &sys, "app", 5).unwrap();
    let calls = sys.calls();
    assert!(
        calls.iter().any(|c| has_token(c, "docker") && has_token(c, "logs") && has_token(c, "5")),
        "a small tail must pass unchanged: {calls:?}"
    );
    assert_no_dangerous(&calls);
}

#[test]
fn no_dangerous_commands_anywhere() {
    let (reg, sys) = setup();
    actions::start(&reg, &sys, "app").unwrap();
    actions::logs(&reg, &sys, "app", 999).unwrap();
    actions::autostart(&reg, &sys, "app", true, &[]).unwrap();
    actions::stop(&reg, &sys, "app").unwrap();
    actions::autostart(&reg, &sys, "app", false, &["db".to_string()]).unwrap();
    let calls = sys.calls();
    assert!(!calls.is_empty(), "calls should have been recorded");
    assert_no_dangerous(&calls);
}
