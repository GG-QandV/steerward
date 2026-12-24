# Steerward

A compact Cinnamon panel applet and a CLI / MCP server (`svcctl`, Rust, no external crates) to
watch and control the services on your Linux desktop: systemd user units, Docker containers and
Compose projects, grouped into stacks.

[License: Apache 2.0](LICENSE)

![The applet menu and its panel label](docs/screenshot.png)

*Stack names in the screenshot are demo data.*

## What it shows

- **Panel label:** CPU load, used RAM and swap, with percentages.
- **Memory:** services, browser, programs, zram, kernel, cache and the rest. The rows add up to the
  total; available RAM is shown next to it.
- **Software and services:** per-stack CPU, RAM and swap, start / stop / restart / logs and an
  autostart toggle. Browser processes are summed per browser. Your largest programs get a `kill`
  button.
- The list folds by clicking its title, scrolls with the wheel or a thin slider, and the corner
  under it drags to change its height. Both choices are remembered.
- **Top CPU** consumers and the load of every processor, to spot uneven distribution.
- A gear button opens the config file.

The command line tool is called `svcctl`; the applet id and the config directory use `svcpanel`.

## Requirements

Linux with systemd and cgroup v2, Cinnamon (tested on 6.8), a recent Rust toolchain
(tested on 1.97), Docker with Compose (for container stacks).

## Install

```sh
git clone https://github.com/GG-QandV/steerward && cd steerward
cargo build --release --manifest-path svcctl/Cargo.toml
install -Dm755 svcctl/target/release/svcctl ~/.local/bin/svcctl
install -Dm644 stacks.example.toml ~/.config/svcpanel/stacks.toml   # then edit it
ln -s "$PWD/applet/svcpanel@gg" ~/.local/share/cinnamon/applets/
applet/panel.sh add
```

To start the marked stacks at login, run `svcctl boot` from a user unit or an autostart entry.

## Configuration

One file, `~/.config/svcpanel/stacks.toml`; the gear button in the menu opens it. It defines the
stacks, their members and titles; rows follow the order in the file. `hidden = true` removes a
stack's row from the menu while its memory stays in the totals and agents still see it.
Changes apply on the next refresh; a mistake is reported in the menu with its line number.

## For agents

```
svcctl list | status [stack] | top          # add --json for machine-readable output
svcctl start | stop | restart <stack>
svcctl logs <stack> [--tail N]
svcctl autostart [<stack> on|off]
svcctl kill <program> [--force]
svcctl mcp                                  # MCP server over stdio
```

The MCP server exposes `svc_list`, `svc_status`, `svc_start`, `svc_stop`, `svc_restart`,
`svc_logs` and a read-only `svc_autostart`. `kill` and changing autostart are not exposed.

## Safety

- Only stacks listed in your registry can be started or stopped. No `down`, `rm` or `prune`.
- A stack is not stopped while a running stack depends on it.
- `kill` sends SIGTERM to exact PIDs (SIGKILL only with `--force`) and refuses session processes.
  Unsaved data in a force-killed program is lost.

## Footprint

Measured on the author's machine (Cinnamon 6.8, five remove/add cycles, before the foldable list
was added):

- Applet instance inside Cinnamon: about 0.2 MB with the menu closed, about 0.4 MB with it open.
  The cached JavaScript module and stylesheet stay loaded in Cinnamon and are not included.
- Menu closed: no extra processes. Menu open: two short `svcctl` calls every 3 s
  (peak about 32 MB for `status`, which runs `docker ps`; about 3 MB for `top`).

## Tests

```sh
cargo test --manifest-path svcctl/Cargo.toml
cjs applet/tests/lib_test.js
```

The design notes are in [SPEC.md](SPEC.md).

## License

Copyright 2026 GG-QandV. Licensed under the [Apache License, Version 2.0](LICENSE).
