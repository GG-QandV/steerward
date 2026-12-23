//! MCP server over stdio (JSON-RPC 2.0, one message per line). No port, no daemon.
use crate::actions;
use crate::json::Json;
use crate::live::{self, Live};
use crate::ops;
use crate::registry::Registry;
use std::io::{BufRead, Write};
use std::path::Path;

fn obj(pairs: Vec<(&str, Json)>) -> Json {
    Json::Obj(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn s(v: &str) -> Json {
    Json::Str(v.to_string())
}

const TOOLS: [(&str, &str, bool); 7] = [
    ("svc_list", "List the service stacks of this machine and their dependencies", false),
    ("svc_status", "Stack states: state, health, RAM and swap in MB. stack is optional", false),
    ("svc_start", "Start a stack with its dependencies and wait until it is ready", true),
    ("svc_stop", "Stop a stack. Refused while a running stack depends on it", true),
    ("svc_restart", "Restart a stack", true),
    ("svc_logs", "Last log lines of a stack (tail up to 200)", true),
    ("svc_autostart", "Which stacks come up after login (read only)", false),
];

fn tools() -> Json {
    let list = TOOLS
        .iter()
        .map(|(name, description, needs_stack)| {
            let mut props = Vec::new();
            if *needs_stack || *name == "svc_status" {
                props.push(("stack", obj(vec![("type", s("string")), ("description", s("id from svc_list"))])));
            }
            if *name == "svc_logs" {
                props.push(("tail", obj(vec![("type", s("integer"))])));
            }
            let required = if *needs_stack { vec![s("stack")] } else { Vec::new() };
            obj(vec![
                ("name", s(name)),
                ("description", s(description)),
                ("inputSchema", obj(vec![("type", s("object")), ("properties", obj(props)), ("required", Json::Arr(required))])),
            ])
        })
        .collect();
    obj(vec![("tools", Json::Arr(list))])
}

fn mb(v: Option<u64>) -> Json {
    v.map_or(Json::Null, |b| Json::Int(b >> 20))
}

/// Run a tool. Err is the text for `isError`.
pub fn call(reg: &Registry, name: &str, args: &Json, by: &str) -> Result<String, String> {
    let stack = args.get("stack").and_then(Json::as_str);
    let known = |id: &str| id == "other" || reg.stack(id).is_some();
    if let Some(id) = stack.filter(|id| !known(id)) {
        return Err(format!("no such stack: {id}"));
    }
    let strings = |v: &[String]| Json::Arr(v.iter().map(|x| s(x)).collect());
    match name {
        "svc_list" => Ok(Json::Arr(
            reg.stacks
                .iter()
                .map(|x| obj(vec![("id", s(&x.id)), ("title", s(&x.title)), ("requires", strings(&x.requires))]))
                .collect(),
        )
        .render()),
        "svc_status" => Ok(Json::Arr(
            live::statuses(reg)
                .iter()
                .filter(|x| stack.is_none_or(|id| x.id == id))
                .map(|x| {
                    obj(vec![
                        ("id", s(&x.id)),
                        ("state", s(x.state.as_str())),
                        ("health", s(x.health)),
                        ("ram_mb", mb(x.mem.map(|m| m.ram))),
                        ("swap_mb", mb(x.mem.map(|m| m.swap))),
                        ("error", x.error.as_deref().map_or(Json::Null, s)),
                    ])
                })
                .collect(),
        )
        .render()),
        "svc_autostart" => {
            let sys = Live(reg);
            Ok(Json::Obj(
                reg.stacks
                    .iter()
                    .map(|x| (x.id.clone(), Json::Bool(actions::autostart_state(reg, &sys, &x.id))))
                    .collect(),
            )
            .render())
        }
        "svc_logs" => {
            let tail = args.get("tail").and_then(Json::as_u64).unwrap_or(50).min(200) as u32;
            let id = stack.ok_or("stack is required")?;
            actions::logs(reg, &Live(reg), id, tail).map_err(|e| e.message().to_string())
        }
        "svc_start" | "svc_stop" | "svc_restart" => {
            let id = stack.ok_or("stack is required")?;
            ops::perform(reg, &name[4..], Some(id), None, by)
                .map_err(|e| format!("code {}: {}", e.code(), e.message()))
        }
        _ => Err(format!("no such tool: {name}")),
    }
}

fn reply(id: &Json, result: Json) -> Json {
    obj(vec![("jsonrpc", s("2.0")), ("id", id.clone()), ("result", result)])
}

fn error(id: &Json, code: i64, message: &str) -> Json {
    // Json has no negative integers: the code is sent as a fraction without losing the value
    obj(vec![("jsonrpc", s("2.0")), ("id", id.clone()), ("error", obj(vec![("code", Json::Signed(code)), ("message", s(message))]))])
}

/// Reply to one message; None — a notification, nothing to answer.
pub fn handle(registry: &Path, line: &str, by: &mut String) -> Option<String> {
    let Ok(msg) = Json::parse(line) else {
        return Some(error(&Json::Null, -32700, "parse error").render());
    };
    let method = msg.get("method").and_then(Json::as_str).unwrap_or("");
    let id = msg.get("id")?;
    let params = msg.get("params");
    let out = match method {
        "initialize" => {
            if let Some(name) = params.and_then(|p| p.get("clientInfo")).and_then(|c| c.get("name")).and_then(Json::as_str) {
                if std::env::var_os("SVCCTL_AGENT").is_none() {
                    *by = name.chars().take(40).collect();
                }
            }
            let version = params.and_then(|p| p.get("protocolVersion")).and_then(Json::as_str).unwrap_or("2024-11-05");
            reply(id, obj(vec![
                ("protocolVersion", s(version)),
                ("capabilities", obj(vec![("tools", obj(vec![]))])),
                ("serverInfo", obj(vec![("name", s("svcctl")), ("version", s(env!("CARGO_PKG_VERSION")))])),
            ]))
        }
        "ping" => reply(id, obj(vec![])),
        "tools/list" => reply(id, tools()),
        "tools/call" => {
            let name = params.and_then(|p| p.get("name")).and_then(Json::as_str).unwrap_or("");
            let empty = Json::Obj(Vec::new());
            let args = params.and_then(|p| p.get("arguments")).unwrap_or(&empty);
            // the registry is read on every call: edits show up without restarting the agent
            let res = ops::load(registry).and_then(|reg| call(&reg, name, args, by));
            let (text, failed) = match res {
                Ok(t) => (t, false),
                Err(e) => (e, true),
            };
            reply(id, obj(vec![
                ("content", Json::Arr(vec![obj(vec![("type", s("text")), ("text", Json::Str(text))])])),
                ("isError", Json::Bool(failed)),
            ]))
        }
        _ => error(id, -32601, "method not found"),
    };
    Some(out.render())
}

pub fn serve(registry: &Path) {
    let mut by = std::env::var("SVCCTL_AGENT").unwrap_or_else(|_| "mcp".into());
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(out) = handle(registry, &line, &mut by) {
            let mut w = stdout.lock();
            if writeln!(w, "{out}").and_then(|()| w.flush()).is_err() {
                break;
            }
        }
    }
}
