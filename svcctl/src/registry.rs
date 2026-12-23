//! stacks.toml: a strict TOML subset (sections, strings, arrays of strings, comments).
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, PartialEq)]
pub enum Member {
    Unit(String),
    Socket(String),
    Timer(String),
    Compose { project: String, service: Option<String> },
    Container(String),
    App(String),
}

#[derive(Debug, Default, Clone)]
pub struct Stack {
    pub id: String,
    pub title: String,
    pub members: Vec<Member>,
    pub requires: Vec<String>,
    pub health: Option<String>,
    /// not drawn in the panel; CLI and MCP still see it
    pub hidden: bool,
}

#[derive(Debug, Default)]
pub struct Registry {
    /// in file order
    pub stacks: Vec<Stack>,
    pub compose: BTreeMap<String, String>,
}

enum Value {
    Str(String),
    List(Vec<String>),
    Bool(bool),
}

/// Cuts off a comment outside quotes.
fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

fn parse_string(s: &str) -> Option<(String, &str)> {
    let rest = s.trim_start().strip_prefix('"')?;
    let end = rest.find('"')?;
    if rest[..end].contains('\\') {
        return None; // escape sequences are not supported
    }
    Some((rest[..end].to_string(), &rest[end + 1..]))
}

fn parse_value(s: &str) -> Option<Value> {
    let s = s.trim();
    if s == "true" || s == "false" {
        return Some(Value::Bool(s == "true"));
    }
    if let Some(mut body) = s.strip_prefix('[').and_then(|b| b.strip_suffix(']')) {
        let mut out = Vec::new();
        loop {
            body = body.trim_start();
            if body.is_empty() {
                return Some(Value::List(out));
            }
            let (v, rest) = parse_string(body)?;
            out.push(v);
            let rest = rest.trim_start();
            if rest.is_empty() {
                return Some(Value::List(out));
            }
            body = rest.strip_prefix(',')?;
        }
    }
    let (v, rest) = parse_string(s)?;
    rest.trim().is_empty().then_some(Value::Str(v))
}

fn parse_member(s: &str) -> Option<Member> {
    let (kind, name) = s.split_once(':')?;
    // the name is passed to systemctl/docker as an argument: it must not look like an option
    if name.is_empty() || name.starts_with('-') || name.contains(char::is_whitespace) {
        return None;
    }
    let n = name.to_string();
    Some(match kind {
        "unit" => Member::Unit(n),
        "socket" => Member::Socket(n),
        "timer" => Member::Timer(n),
        "container" => Member::Container(n),
        "app" => Member::App(n),
        "compose" => match name.split_once('/') {
            Some((p, s)) if !p.is_empty() && !s.is_empty() => Member::Compose {
                project: p.into(),
                service: Some(s.into()),
            },
            Some(_) => return None,
            None => Member::Compose { project: n, service: None },
        },
        _ => return None,
    })
}

impl Registry {
    pub fn parse(text: &str) -> Result<Registry, String> {
        enum Section {
            None,
            Compose,
            Stack(usize),
        }
        let mut reg = Registry::default();
        let mut section = Section::None;
        let mut seen = HashSet::new();
        let mut lines = text.lines().enumerate();
        while let Some((i, raw)) = lines.next() {
            let n = i + 1;
            let mut line = strip_comment(raw).trim().to_string();
            if line.is_empty() {
                continue;
            }
            let err = |m: &str| format!("line {n}: {m}");
            if line.starts_with('[') {
                let name = line
                    .strip_prefix('[')
                    .and_then(|l| l.strip_suffix(']'))
                    .ok_or_else(|| err("unclosed section"))?;
                if !seen.insert(name.to_string()) {
                    return Err(err("duplicate section"));
                }
                section = if name == "compose" {
                    Section::Compose
                } else if let Some(id) = name.strip_prefix("stack.").filter(|s| !s.is_empty()) {
                    reg.stacks.push(Stack {
                        id: id.into(),
                        title: id.into(),
                        ..Default::default()
                    });
                    Section::Stack(reg.stacks.len() - 1)
                } else {
                    return Err(err("unknown section"));
                };
                continue;
            }
            // multi-line array
            if line.split_once('=').is_some_and(|(_, v)| v.trim_start().starts_with('[')) {
                while !line.ends_with(']') {
                    let (_, more) = lines.next().ok_or_else(|| err("unclosed array"))?;
                    line.push_str(strip_comment(more).trim());
                }
            }
            let (key, val) = line.split_once('=').ok_or_else(|| err("expected key = value"))?;
            let (key, val) = (key.trim(), parse_value(val).ok_or_else(|| err("invalid value"))?);
            match (&section, key, val) {
                (Section::Compose, k, Value::Str(v)) => {
                    reg.compose.insert(k.into(), v);
                }
                (Section::Stack(s), "title", Value::Str(v)) => reg.stacks[*s].title = v,
                (Section::Stack(s), "hidden", Value::Bool(v)) => reg.stacks[*s].hidden = v,
                (Section::Stack(s), "health", Value::Str(v)) => reg.stacks[*s].health = Some(v),
                (Section::Stack(s), "requires", Value::List(v)) => reg.stacks[*s].requires = v,
                (Section::Stack(s), "members", Value::List(v)) => {
                    for m in v {
                        let parsed = parse_member(&m).ok_or_else(|| err(&format!("invalid member '{m}'")))?;
                        reg.stacks[*s].members.push(parsed);
                    }
                }
                _ => return Err(err(&format!("unknown key or type: {key}"))),
            }
        }
        reg.validate()?;
        Ok(reg)
    }

    pub fn stack(&self, id: &str) -> Option<&Stack> {
        self.stacks.iter().find(|s| s.id == id)
    }

    fn validate(&self) -> Result<(), String> {
        for s in &self.stacks {
            if s.id == "other" {
                return Err("stack name 'other' is reserved".into());
            }
            if s.members.is_empty() {
                return Err(format!("stack {}: no members", s.id));
            }
            for m in &s.members {
                if let Member::Compose { project, .. } = m {
                    if !self.compose.contains_key(project) {
                        return Err(format!("stack {}: no [compose] path for {project}", s.id));
                    }
                }
            }
            self.start_order(&s.id)?;
        }
        Ok(())
    }

    /// Stacks in start order: dependencies first, `id` itself last.
    pub fn start_order(&self, id: &str) -> Result<Vec<String>, String> {
        fn visit(r: &Registry, id: &str, path: &mut Vec<String>, out: &mut Vec<String>) -> Result<(), String> {
            if out.iter().any(|x| x == id) {
                return Ok(());
            }
            if path.iter().any(|x| x == id) {
                return Err(format!("requires cycle: {} -> {id}", path.join(" -> ")));
            }
            let s = r.stack(id).ok_or_else(|| format!("unknown stack in requires: {id}"))?;
            path.push(id.into());
            for dep in &s.requires {
                visit(r, dep, path, out)?;
            }
            path.pop();
            out.push(id.into());
            Ok(())
        }
        let mut out = Vec::new();
        visit(self, id, &mut Vec::new(), &mut out)?;
        Ok(out)
    }
}
