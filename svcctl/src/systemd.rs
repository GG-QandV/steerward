use std::collections::HashMap;
use std::process::Command;

#[derive(Debug, Default, Clone)]
pub struct Unit {
    pub load: String,
    pub active: String,
    pub cgroup: String,
}

/// One `systemctl --user show` call for all names (with .service/.socket/.timer suffix).
pub fn show(names: &[String]) -> Result<HashMap<String, Unit>, String> {
    if names.is_empty() {
        return Ok(HashMap::new());
    }
    let out = Command::new("timeout")
        .args(["5", "systemctl", "--user", "show", "-p", "Id,LoadState,ActiveState,ControlGroup", "--"])
        .args(names)
        .output()
        .map_err(|e| format!("systemctl: {e}"))?;
    if !out.status.success() {
        return Err(format!("systemctl show: code {:?}", out.status.code()));
    }
    Ok(parse(&String::from_utf8_lossy(&out.stdout)))
}

pub fn parse(text: &str) -> HashMap<String, Unit> {
    text.split("\n\n")
        .filter_map(|block| {
            let mut id = String::new();
            let mut u = Unit::default();
            for line in block.lines() {
                match line.split_once('=')? {
                    ("Id", v) => id = v.into(),
                    ("LoadState", v) => u.load = v.into(),
                    ("ActiveState", v) => u.active = v.into(),
                    ("ControlGroup", v) => u.cgroup = v.into(),
                    _ => {}
                }
            }
            (!id.is_empty()).then_some((id, u))
        })
        .collect()
}

/// Active user services. Cheaper than `show` over all unit files.
pub fn active_services() -> Vec<String> {
    let Ok(out) = Command::new("timeout")
        .args(["5", "systemctl", "--user", "list-units", "--type=service", "--state=active", "--plain", "--no-legend"])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_whitespace().next().map(String::from))
        .collect()
}

/// *.service names from ~/.config/systemd/user (without name@.service templates).
pub fn own_services() -> Vec<String> {
    let Ok(home) = std::env::var("HOME") else { return Vec::new() };
    let Ok(dir) = std::fs::read_dir(format!("{home}/.config/systemd/user")) else { return Vec::new() };
    let mut names: Vec<String> = dir
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".service") && !n.ends_with("@.service"))
        .collect();
    names.sort();
    names
}
