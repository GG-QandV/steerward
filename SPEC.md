# Steerward design notes

## Goal

See, start and stop the services of one machine from the Cinnamon panel or from an AI agent,
without going into their repositories.

## Architecture

```
agents ── CLI / MCP (stdio) ──┐
                              ▼
                     svcctl (Rust): registry, actions, metrics
                        ├─ systemctl --user
                        ├─ docker (compose start/stop/up)
                        ├─ /sys/fs/cgroup, /proc
                        └─ HTTP health checks
                              ▲
Cinnamon applet (CJS) ────────┘  drawing and svcctl calls only
```

No daemon, port, token or sudo. State is always read from systemd and Docker, so the panel and
the agents see the same thing.

## Registry

`~/.config/svcpanel/stacks.toml` (see `stacks.example.toml`). The unit of control is a stack.
Members: `unit:`, `socket:`, `timer:`, `compose:<project>[/<service>]`, `container:`.
`requires` names the stacks it needs. Compose directories are written down in the registry, so
removed containers can still be recreated.

Rules:

1. Start: dependencies first (recursively, waiting until ready), then members.
2. Stop: own members only, in reverse order; timers and sockets first, or they bring the service back.
3. A shared stack is not stopped while a running stack depends on it.
4. Running things that are not in the registry are shown under "Other".
5. A registry error or a `requires` cycle is refused at once, with the line number.

## Metrics

| Figure | Source |
|---|---|
| Stack RAM | `memory.stat`: `anon` + `shmem` of the member cgroups |
| Stack swap | `memory.swap.current` |
| Stack CPU | delta of `usage_usec` in `cpu.stat`, % of all cores |
| Total RAM / swap | `/proc/meminfo`: `MemTotal − MemAvailable`, `SwapTotal − SwapFree` |
| Browsers | `smaps_rollup` PSS, summed over all processes of one browser |
| zram, kernel | `/sys/block/zram0/mm_stat`, `/proc/meminfo` |
| CPU total and per core | `/proc/stat` |

A stopped stack shows "—", not zero.

## Agent contract

`status --json`:

```json
{"v":1,"stacks":[{"id":"app","state":"running","health":"ok","cpu_pct":0.2,
"ram":1234,"swap":0,"requires":["db","cache"],"error":null}]}
```

`ram` and `swap` are bytes. `cpu_pct` is present only with `--sample MS`. `state` is one of
`running | stopped | partial | starting | failed | unknown`.
Exit codes: 0 ok, 2 bad argument, 3 refused by a rule, 4 not confirmed, 5 timeout.

- An action succeeds only after the state is checked, not on the command's exit code.
- Docker: `compose start` for an existing container; `up -d --no-recreate` only if it is missing.
- `down`, `rm`, `prune`, `-v` and arbitrary commands are not implemented.
- One shared lock for changing actions; a second call is refused.
- Actions are logged to `~/.local/state/svcpanel/actions.log`.
- Timeouts: health check 2 s, command 30 s, readiness 180 s.

## Applet

- The collapsed applet reads `/proc/stat` and `/proc/meminfo` every 3 s and spawns nothing.
- While the menu is open it calls `status --json` and `top --json` every 3 s, asynchronously.
- Stop, restart and kill need a second press.

## Autostart

A toggle per stack. Units are enabled or disabled, containers get
`--restart=unless-stopped` or `no`, and the list is kept in `~/.config/svcpanel/autostart.toml`
for `svcctl boot`.

## Not done / not verified

- `app:` members (launching desktop programs) are not implemented.
- `kill` has unit tests for refusals only; it has not been exercised on live processes.
- Tested on one machine: Linux Mint, Cinnamon 6.8, X11.
