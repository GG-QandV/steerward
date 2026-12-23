use std::collections::HashMap;
use svcctl::docker;
use svcctl::registry::{Member, Registry};
use svcctl::status::{build, Host, State};
use svcctl::systemd;

const REG: &str = r#"
[compose]
db = "~/db"
app = "~/app"   # comment
[stack.db]
members = ["compose:db"]
[stack.app]
title = "App # not a comment"
members = [
  "compose:app/web",   # web
  "unit:helper", "timer:helper-tick",
]
requires = ["db"]
health = "http://127.0.0.1:1/health"
"#;

fn parse_err(text: &str) -> String {
    Registry::parse(text).expect_err("an error was expected")
}

#[test]
fn real_registry_parses_and_orders() {
    let r = Registry::parse(include_str!("../../stacks.example.toml")).unwrap();
    let order = r.start_order("app").unwrap();
    assert_eq!(order, ["db", "cache", "app"]);
}

#[test]
fn parses_members_comments_and_multiline() {
    let r = Registry::parse(REG).unwrap();
    let app = r.stack("app").unwrap();
    assert_eq!(app.title, "App # not a comment");
    assert_eq!(app.members.len(), 3);
    assert_eq!(app.members[0], Member::Compose { project: "app".into(), service: Some("web".into()) });
}

#[test]
fn rejects_bad_input_with_line_numbers() {
    assert!(parse_err("[stack.a]\nmembers = [\"unit:x\"]\nwhat = \"y\"").starts_with("line 3"));
    assert!(parse_err("[stack.a]\nmembers = [\"unit:--now\"]").contains("invalid member"));
    assert!(parse_err("[stack.a]\nmembers = [\"unit:a b\"]").contains("invalid member"));
    assert!(parse_err("[stack.a]\nmembers = [\"unit:x\"").contains("unclosed"));
    assert!(parse_err("[stack.a]\nmembers = [\"compose:nodir\"]").contains("path for"));
    assert!(parse_err("[stack.a]\nmembers = []").contains("no members"));
    assert!(parse_err("[stack.other]\nmembers = [\"unit:x\"]").contains("reserved"));
}

#[test]
fn rejects_cycles_and_unknown_requires() {
    let cycle = "[stack.a]\nmembers=[\"unit:a\"]\nrequires=[\"b\"]\n[stack.b]\nmembers=[\"unit:b\"]\nrequires=[\"a\"]";
    assert!(parse_err(cycle).contains("cycle"));
    assert!(parse_err("[stack.a]\nmembers=[\"unit:a\"]\nrequires=[\"z\"]").contains("unknown"));
}

fn host(containers: &str, units: &str) -> Host {
    Host {
        containers: Some(docker::parse(containers)),
        units: Some(systemd::parse(units)),
        cgroup_root: "/nonexistent".into(),
    }
}

const WEB_UP: &str = "a\tapp-web-1\trunning\tUp 1 min\tapp\tweb\nb\tstray\trunning\tUp\t\t\n";
const HELPER_UP: &str = "Id=helper.service\nLoadState=loaded\nActiveState=active\nControlGroup=\n\nId=helper-tick.timer\nLoadState=loaded\nActiveState=inactive\nControlGroup=\n";

fn state_of(h: &Host, id: &str, healthy: bool) -> State {
    let r = Registry::parse(REG).unwrap();
    build(&r, h, &[], &|_| healthy).into_iter().find(|s| s.id == id).unwrap().state
}

#[test]
fn states_from_members() {
    assert_eq!(state_of(&host(WEB_UP, HELPER_UP), "app", true), State::Running);
    assert_eq!(state_of(&host(WEB_UP, HELPER_UP), "db", true), State::Stopped);
    // a stopped timer does not make a stack partial, a stopped service does
    let down = HELPER_UP.replace("ActiveState=active", "ActiveState=inactive");
    assert_eq!(state_of(&host(WEB_UP, &down), "app", true), State::Partial);
}

#[test]
fn failed_health_is_not_green() {
    assert_eq!(state_of(&host(WEB_UP, HELPER_UP), "app", false), State::Partial);
    let sick = "a\tw\trunning\tUp (unhealthy)\tapp\tweb\n";
    assert_eq!(state_of(&host(sick, HELPER_UP), "app", true), State::Failed);
}

#[test]
fn unreachable_docker_is_unknown_not_stopped() {
    let mut h = host("", HELPER_UP);
    h.containers = None;
    assert_eq!(state_of(&h, "db", true), State::Unknown);
    let h = Host { containers: Some(Vec::new()), units: Some(HashMap::new()), cgroup_root: "/x".into() };
    assert_eq!(state_of(&h, "app", true), State::Unknown);
}

#[test]
fn unclaimed_running_goes_to_other() {
    let r = Registry::parse(REG).unwrap();
    let all = build(&r, &host(WEB_UP, HELPER_UP), &[], &|_| true);
    let other = all.iter().find(|s| s.id == "other").expect("no 'Other'");
    assert_eq!(other.state, State::Running);
}

#[test]
fn hidden_flag_is_read_and_reaches_status() {
    let text = "[stack.a]\nmembers = [\"unit:a\"]\nhidden = true  # not in the panel\n[stack.b]\nmembers = [\"unit:b\"]";
    let r = Registry::parse(text).unwrap();
    assert!(r.stack("a").unwrap().hidden);
    assert!(!r.stack("b").unwrap().hidden);
    let all = build(&r, &host("", ""), &[], &|_| true);
    assert_eq!(all.iter().map(|s| s.hidden).collect::<Vec<_>>(), [true, false]);
}

#[test]
fn hidden_must_be_a_bare_boolean() {
    assert!(parse_err("[stack.a]\nmembers = [\"unit:a\"]\nhidden = \"true\"").starts_with("line 3"));
    assert!(parse_err("[stack.a]\nmembers = [\"unit:a\"]\nhidden = yes").starts_with("line 3"));
}
