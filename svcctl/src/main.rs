use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};
use svcctl::actions::{self, Fail};
use svcctl::json::Json;
use svcctl::live::{self, Live};
use svcctl::{mcp, ops};
use svcctl::registry::Registry;
use svcctl::status::StackStatus;
use svcctl::{browser, kill, metrics, programs, systemd, top};

const USAGE: &str = "svcctl list|status [stack]|top  [--json] [--sample MS]
svcctl start|stop|restart <stack> [--by WHO]
svcctl logs <stack> [--tail N]
svcctl autostart [<stack> on|off]
svcctl boot
svcctl mcp
svcctl kill <program> [--force]
common option: --registry FILE";

struct Args {
    cmd: String,
    stack: Option<String>,
    json: bool,
    sample: Option<u64>,
    registry: Option<PathBuf>,
    on_off: Option<bool>,
    force: bool,
    tail: u32,
    by: String,
}

fn parse_args() -> Option<Args> {
    let mut it = std::env::args().skip(1);
    let mut a = Args { cmd: it.next()?, stack: None, json: false, sample: None, registry: None, on_off: None, force: false, tail: 100, by: "cli".into() };
    while let Some(x) = it.next() {
        match x.as_str() {
            "--json" => a.json = true,
            "--force" => a.force = true,
            "--sample" => a.sample = Some(it.next()?.parse().ok().filter(|ms| (50..=10_000).contains(ms))?),
            "--registry" => a.registry = Some(it.next()?.into()),
            "--tail" => a.tail = it.next()?.parse().ok()?,
            "--by" => a.by = it.next()?.chars().filter(|c| !c.is_control()).take(40).collect(),
            "on" if a.cmd == "autostart" && a.stack.is_some() => a.on_off = Some(true),
            "off" if a.cmd == "autostart" && a.stack.is_some() => a.on_off = Some(false),
            s if !s.starts_with('-') && a.stack.is_none() => a.stack = Some(s.into()),
            _ => return None,
        }
    }
    Some(a)
}

fn registry_path(explicit: Option<PathBuf>) -> PathBuf {
    explicit.unwrap_or_else(ops::default_registry)
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

fn run_top(a: &Args) {
    let ms = a.sample.unwrap_or(1000);
    let before = top::snapshot();
    let t = Instant::now();
    std::thread::sleep(Duration::from_millis(ms));
    let after = top::snapshot();
    // USER_HZ on Linux is 100
    let secs = t.elapsed().as_secs_f64();
    let rows = top::rank(&before, &after, secs, 100, cores(), 5);
    // browsers: memory now, CPU over the same processes during the interval
    let browsers: Vec<(&str, f64, browser::Usage)> = browser::collect(std::path::Path::new("/proc"))
        .into_iter()
        .map(|(name, u)| {
            let ticks: u64 = u
                .pids
                .iter()
                .filter_map(|p| Some(after.get(p)?.1.saturating_sub(before.get(p)?.1)))
                .sum();
            (name, 100.0 * ticks as f64 / (secs * 100.0 * cores() as f64), u)
        })
        .collect();
    // memory outside services and browsers: programs, compressed swap, kernel
    let progs = programs::collect(std::path::Path::new("/proc"), &systemd::own_services());
    let zram = programs::parse_zram(&read("/sys/block/zram0/mm_stat")).unwrap_or(0);
    let kernel = programs::parse_kernel(&read("/proc/meminfo"));
    if a.json {
        let items = rows
            .into_iter()
            .map(|(n, p)| Json::Obj(vec![("name".into(), Json::Str(n)), ("cpu_pct".into(), Json::Num(p))]))
            .collect();
        let browsers = browsers
            .into_iter()
            .map(|(name, pct, u)| {
                Json::Obj(vec![
                    ("name".into(), Json::Str(name.into())),
                    ("cpu_pct".into(), Json::Num(pct)),
                    ("ram".into(), Json::Int(u.ram)),
                    ("swap".into(), Json::Int(u.swap)),
                    ("procs".into(), Json::Int(u.pids.len() as u64)),
                ])
            })
            .collect();
        let sums = |list: &[programs::Program]| {
            list.iter().fold((0, 0), |t, p| (t.0 + p.ram, t.1 + p.swap))
        };
        // the list holds only own non-system programs; the rest is one row, the sum stays the same
        let (mine, hidden): (Vec<_>, Vec<_>) = progs.iter().cloned().partition(|p| !p.system && !kill::protected(&p.name));
        let shown = mine.len().min(6);
        let prog_items = mine[..shown]
            .iter()
            .map(|p| {
                Json::Obj(vec![
                    ("name".into(), Json::Str(p.name.clone())),
                    ("procs".into(), Json::Int(p.count as u64)),
                    ("killable".into(), Json::Bool(true)),
                    ("ram".into(), Json::Int(p.ram)),
                    ("swap".into(), Json::Int(p.swap)),
                ])
            })
            .collect();
        let (tail_ram, tail_swap) = sums(&mine[shown..]);
        let (hidden_ram, hidden_swap) = sums(&hidden);
        let (other_ram, other_swap) = (tail_ram + hidden_ram, tail_swap + hidden_swap);
        let doc = Json::Obj(vec![
            ("v".into(), Json::Int(1)),
            ("programs".into(), Json::Arr(prog_items)),
            ("programs_other".into(), Json::Obj(vec![("ram".into(), Json::Int(other_ram)), ("swap".into(), Json::Int(other_swap))])),
            ("zram".into(), Json::Int(zram)),
            ("kernel".into(), Json::Int(kernel)),
            ("top".into(), Json::Arr(items)),
            ("browsers".into(), Json::Arr(browsers)),
        ]);
        println!("{}", doc.render());
    } else {
        println!("zram {}MB · kernel {}MB", zram >> 20, kernel >> 20);
        for p in progs.iter().take(6) {
            println!("program {} x{}: RAM {}MB · SW {:.2}GB", p.name, p.count, p.ram >> 20, p.swap as f64 / (1u64 << 30) as f64);
        }
        for (name, pct) in rows {
            println!("{pct:5.1}%  {name}");
        }
        for (name, pct, u) in browsers {
            println!("browser {name}: CPU {pct:.1}% · RAM {}MB · SW {:.2}GB · processes {}", u.ram >> 20, u.swap as f64 / (1u64 << 30) as f64, u.pids.len());
        }
    }
}

fn opt(v: Option<u64>) -> Json {
    v.map_or(Json::Null, Json::Int)
}

fn stack_json(s: &StackStatus, pct: Option<f64>) -> Json {
    Json::Obj(vec![
        ("id".into(), Json::Str(s.id.clone())),
        ("title".into(), Json::Str(s.title.clone())),
        ("hidden".into(), Json::Bool(s.hidden)),
        ("state".into(), Json::Str(s.state.as_str().into())),
        ("health".into(), Json::Str(s.health.into())),
        ("cpu_pct".into(), pct.map_or(Json::Null, Json::Num)),
        ("cpu_usec".into(), opt(s.cpu_usec)),
        ("ram".into(), opt(s.mem.map(|m| m.ram))),
        ("cache".into(), opt(s.mem.map(|m| m.cache))),
        ("swap".into(), opt(s.mem.map(|m| m.swap))),
        ("requires".into(), Json::Arr(s.requires.iter().cloned().map(Json::Str).collect())),
        ("cgroups".into(), Json::Arr(s.cgroups.iter().map(|p| Json::Str(p.display().to_string())).collect())),
        ("error".into(), s.error.clone().map_or(Json::Null, Json::Str)),
    ])
}

fn run_status(a: &Args, reg: &Registry) -> Result<(), (u8, String)> {
    if let Some(id) = &a.stack {
        if id != "other" && reg.stack(id).is_none() {
            return Err((2, format!("no such stack: {id}")));
        }
    }
    let mut stacks = live::statuses(reg);
    if let Some(id) = &a.stack {
        stacks.retain(|s| s.id == *id);
    }
    // the table for humans always needs CPU; JSON without --sample gives only cpu_usec (fast)
    let ms = a.sample.or((!a.json).then_some(500));
    let mut pcts = vec![None; stacks.len()];
    let mut total_cpu = None;
    if let Some(ms) = ms {
        let usec = |s: &StackStatus| s.cgroups.iter().filter_map(|g| metrics::read_cgroup(g)).map(|x| x.1).sum::<u64>();
        let before: Vec<u64> = stacks.iter().map(usec).collect();
        let c0 = metrics::parse_cpu_times(&read("/proc/stat"));
        let t = Instant::now();
        std::thread::sleep(Duration::from_millis(ms));
        let elapsed = t.elapsed().as_micros() as u64;
        for (i, s) in stacks.iter().enumerate() {
            if s.mem.is_some() {
                pcts[i] = Some(metrics::cpu_pct(usec(s).saturating_sub(before[i]), elapsed, cores()));
            }
        }
        if let (Some((t0, i0)), Some((t1, i1))) = (c0, metrics::parse_cpu_times(&read("/proc/stat"))) {
            let dt = t1.saturating_sub(t0);
            if dt > 0 {
                total_cpu = Some(100.0 * (dt - i1.saturating_sub(i0).min(dt)) as f64 / dt as f64);
            }
        }
    }
    let sys = metrics::parse_meminfo(&read("/proc/meminfo"));
    if a.json {
        let system = Json::Obj(vec![
            ("cpu_pct".into(), total_cpu.map_or(Json::Null, Json::Num)),
            ("mem_total".into(), Json::Int(sys.mem_total)),
            ("mem_used".into(), Json::Int(sys.mem_used)),
            ("swap_total".into(), Json::Int(sys.swap_total)),
            ("swap_used".into(), Json::Int(sys.swap_used)),
        ]);
        let list = stacks.iter().zip(&pcts).map(|(s, p)| stack_json(s, *p)).collect();
        let doc = Json::Obj(vec![("v".into(), Json::Int(1)), ("system".into(), system), ("stacks".into(), Json::Arr(list))]);
        println!("{}", doc.render());
    } else {
        const MB: u64 = 1 << 20;
        println!(
            "CPU {:.0}% · RAM {}/{}MB {}% · SW {:.2}GB {}%",
            total_cpu.unwrap_or(0.0),
            sys.mem_used / MB,
            sys.mem_total / MB,
            (sys.mem_used * 100).checked_div(sys.mem_total).unwrap_or(0),
            sys.swap_used as f64 / (MB * 1024) as f64,
            (sys.swap_used * 100).checked_div(sys.swap_total).unwrap_or(0)
        );
        println!("{:<18} {:<8} {:>5} {:>7} {:>5}", "STACK", "STATE", "CPU", "RAM", "SW");
        for (s, p) in stacks.iter().zip(&pcts) {
            let ram = |v: Option<u64>| v.map_or("—".into(), |b| format!("{}MB", b / MB));
            let swap = |v: Option<u64>| v.map_or("—".into(), |b| format!("{:.2}GB", b as f64 / (MB * 1024) as f64));
            println!(
                "{:<18} {:<8} {:>5} {:>7} {:>7}{}",
                s.id,
                s.state.as_str(),
                p.map_or("—".into(), |p| format!("{p:.1}%")),
                ram(s.mem.map(|m| m.ram)),
                swap(s.mem.map(|m| m.swap)),
                s.error.as_ref().map(|e| format!("  ! {e}")).unwrap_or_default()
            );
        }
        // stack rows + the rest = memory in use from the first line
        let sum = |f: fn(&metrics::Mem) -> u64| stacks.iter().filter_map(|s| s.mem.as_ref()).map(f).sum::<u64>();
        if a.stack.is_none() {
            let gb = |b: u64| format!("{:.2}GB", b as f64 / (MB * 1024) as f64);
            for (name, ram, swap) in [
                ("rest", sys.mem_used.saturating_sub(sum(|m| m.ram)), sys.swap_used.saturating_sub(sum(|m| m.swap))),
                ("total", sys.mem_used, sys.swap_used),
            ] {
                println!("{name:<18} {:<8} {:>5} {:>7} {:>7}", "", "", format!("{}MB", ram / MB), gb(swap));
            }
        }
    }
    Ok(())
}

fn run_action(a: &Args, reg: &Registry) -> Result<(), Fail> {
    let sys = Live(reg);
    let id = || a.stack.as_deref().ok_or_else(|| Fail::BadArg(USAGE.into()));
    match a.cmd.as_str() {
        "logs" => print!("{}", actions::logs(reg, &sys, id()?, a.tail)?),
        "autostart" if a.stack.is_none() => {
            for s in &reg.stacks {
                println!("{:<18} {}", s.id, if actions::autostart_state(reg, &sys, &s.id) { "on" } else { "off" });
            }
        }
        cmd => println!("{}", ops::perform(reg, cmd, a.stack.as_deref(), a.on_off, &a.by)?),
    }
    Ok(())
}

fn run(a: &Args) -> Result<(), (u8, String)> {
    if a.cmd == "top" {
        run_top(a);
        return Ok(());
    }
    if a.cmd == "kill" {
        let name = a.stack.as_deref().ok_or((2, USAGE.to_string()))?;
        let res = kill::kill(name, a.force);
        ops::journal(&a.by, &format!("kill {name}"), res.as_ref().map_or_else(|e| e.1.as_str(), |m| m.as_str()));
        return res.map(|m| println!("{m}"));
    }
    let known = ["list", "status", "start", "stop", "restart", "logs", "autostart", "boot", "mcp"];
    if !known.contains(&a.cmd.as_str()) {
        return Err((2, USAGE.into()));
    }
    let path = registry_path(a.registry.clone());
    if a.cmd == "mcp" {
        mcp::serve(&path);
        return Ok(());
    }
    let reg = ops::load(&path).map_err(|e| (2, e))?;
    if a.cmd == "status" {
        return run_status(a, &reg);
    }
    if a.cmd != "list" {
        return run_action(a, &reg).map_err(|e| (e.code(), e.message().to_string()));
    }
    if a.json {
        let items = reg
            .stacks
            .iter()
            .map(|s| {
                Json::Obj(vec![
                    ("id".into(), Json::Str(s.id.clone())),
                    ("title".into(), Json::Str(s.title.clone())),
                    ("requires".into(), Json::Arr(s.requires.iter().cloned().map(Json::Str).collect())),
                ])
            })
            .collect();
        println!("{}", Json::Obj(vec![("v".into(), Json::Int(1)), ("stacks".into(), Json::Arr(items))]).render());
    } else {
        for s in &reg.stacks {
            println!("{:<18} {}", s.id, s.title);
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let Some(args) = parse_args() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, msg)) => {
            eprintln!("{msg}");
            ExitCode::from(code)
        }
    }
}
