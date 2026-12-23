//! Changing actions for CLI and MCP: shared lock, log, autostart list.
use crate::actions::{self, Fail};
use crate::live::Live;
use crate::registry::Registry;
use std::path::PathBuf;

fn home(rel: &str) -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rel)
}

fn config_dir() -> PathBuf {
    std::env::var_os("SVCPANEL_CONFIG").map(Into::into).unwrap_or_else(|| home(".config/svcpanel"))
}

fn state_dir() -> PathBuf {
    std::env::var_os("SVCPANEL_STATE").map(Into::into).unwrap_or_else(|| home(".local/state/svcpanel"))
}

pub fn default_registry() -> PathBuf {
    std::env::var_os("SVCCTL_REGISTRY").map(Into::into).unwrap_or_else(|| config_dir().join("stacks.toml"))
}

pub fn load(path: &std::path::Path) -> Result<Registry, String> {
    let fail = |e: String| format!("registry {}: {e}", path.display());
    let text = std::fs::read_to_string(path).map_err(|e| fail(e.to_string()))?;
    Registry::parse(&text).map_err(fail)
}

/// The list of marked stacks: `stacks = ["a", "b"]`.
pub fn read_autostart() -> Vec<String> {
    let text = std::fs::read_to_string(config_dir().join("autostart.toml")).unwrap_or_default();
    text.split('"').skip(1).step_by(2).map(String::from).collect()
}

fn write_autostart(list: &[String]) -> std::io::Result<()> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir)?;
    let items: Vec<String> = list.iter().map(|s| format!("\"{s}\"")).collect();
    std::fs::write(dir.join("autostart.toml"), format!("stacks = [{}]\n", items.join(", ")))
}

/// One changing call at a time: the second one is refused, it does not wait.
fn lock() -> Result<std::fs::File, Fail> {
    let fail = |e: std::io::Error| Fail::NotConfirmed(format!("lock: {e}"));
    let dir = state_dir();
    std::fs::create_dir_all(&dir).map_err(fail)?;
    let file = std::fs::File::create(dir.join("lock")).map_err(fail)?;
    file.try_lock().map_err(|_| Fail::Refused("busy: another action is running".into()))?;
    Ok(file)
}

pub fn journal(by: &str, what: &str, result: &str) {
    use std::io::Write;
    let _ = std::fs::create_dir_all(state_dir());
    let clean = |s: &str| s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(state_dir().join("actions.log")) {
        let _ = writeln!(f, "{secs}\t{}\t{}\t{}", clean(by), clean(what), clean(result));
    }
}

/// `cmd`: start | stop | restart | autostart | boot. `on` is for autostart only.
pub fn perform(reg: &Registry, cmd: &str, stack: Option<&str>, on: Option<bool>, by: &str) -> Result<String, Fail> {
    let sys = Live(reg);
    let bad = || Fail::BadArg(format!("{cmd}: missing argument"));
    let id = || stack.ok_or_else(bad);
    let _guard = lock()?;
    let res = match cmd {
        "start" => id().and_then(|id| actions::start(reg, &sys, id)).map(|started| {
            if started.is_empty() { "already running".into() } else { format!("started: {}", started.join(", ")) }
        }),
        "stop" => id().and_then(|id| actions::stop(reg, &sys, id)).map(|()| "stopped".into()),
        "restart" => id().and_then(|id| actions::restart(reg, &sys, id)).map(|()| "restarted".into()),
        "autostart" => {
            let on = on.ok_or_else(bad)?;
            actions::autostart(reg, &sys, id()?, on, &read_autostart()).and_then(|list| {
                write_autostart(&list).map_err(|e| Fail::NotConfirmed(format!("autostart list: {e}")))?;
                Ok(format!("marked: {}", list.join(", ")))
            })
        }
        "boot" => {
            let failed: Vec<String> = read_autostart()
                .iter()
                .filter_map(|s| actions::start(reg, &sys, s).err().map(|e| format!("{s}: {}", e.message())))
                .collect();
            if failed.is_empty() { Ok("autostart done".into()) } else { Err(Fail::NotConfirmed(failed.join("; "))) }
        }
        _ => Err(Fail::BadArg(format!("unknown action: {cmd}"))),
    };
    let what = format!("{cmd} {}", stack.unwrap_or(""));
    match &res {
        Ok(msg) => journal(by, &what, msg),
        Err(e) => journal(by, &what, e.message()),
    }
    res
}
