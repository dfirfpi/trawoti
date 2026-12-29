# trawoti

trawoti (track work time) is a lightweight desktop work-time tracker written in Rust with a minimal dark UI and a local SQLite database.

## Features

- Group and task management with alphabetical ordering, group removal (moving tasks to `default`), task group reassignment, and hide/unhide support
- Single-click to inspect a task; double-click a task or the running card to start/stop
- Local SQLite storage (`trawoti.db`) with low disk-write overhead (flushes on stop, switch, exit, or every 60s when dirty)
- Automatic yearly archive (`trawoti-YYYY.db`) with non-cumulative counters while keeping groups and tasks
- Defensive database validation and `.corrupted.db` recovery prompt on startup
- Single-instance lock (`trawoti.lock`) so only one instance can run at a time
- Configurable UI font family, font size (`10 px` to `16 px`), and persistent window size/position saved in SQLite `settings` with tamper validation
- Timesheet views for Today, Yesterday, This Week, and Last Week with 30-minute rounding (up/down) and manual edits
- Read-only Global view with Year, Month, Week, Group, and Task filters and daily totals

## Shortcuts

- `Ctrl+N`: Add task
- `Ctrl+G`: Add group
- `Del`: Delete selected task
- `Ctrl+1` .. `Ctrl+4`: Today, Yesterday, This Week, Last Week views
- `Ctrl+L`: Global view
- `Ctrl+,`: Font & appearance settings
- `Ctrl++` / `Ctrl+-`: Increase / decrease font size (`10`..`16` px)
- Right-click a task: Change Group / Hide / Unhide

## Dependencies

- `fltk` (with `fltk-bundled`)
- `rusqlite` (with `bundled`)

## Build

Requires Rust, `cargo-audit`, and `cargo-auditable`. For Windows cross-compilation, install the target with `make setup-cross`.

```sh
make
```

This runs dependency auditing, unit tests, and builds stripped, auditable binaries for Linux and Windows in `dist/`.
