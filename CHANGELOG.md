# Changelog

## [1.3.2] - 2026-12-29

- Fixed SQLite database creation and singleton locking when running directly from Linux Samba/CIFS, NFS, or GVFS network shares.
- Added `Remove Group...` (reassigning tasks to `default`), right-click `Change Group...` on tasks, and session memory for the last used group when adding tasks.

## [1.3.1] - 2026-12-29

- Switched to high-readability UI and monospace fonts (`Verdana` / `DejaVu Sans`, `Consolas` / `DejaVu Sans Mono`) with improved contrast and Windows GDI bold face matching.
- Added configurable font family selector and UI font size (`10`..`16` px) via `Settings` (`Ctrl+,`, `Ctrl++`, `Ctrl+-`), persisted in SQLite `settings` with strict tamper validation against allowed keys and values.
- Persisted main window size and position (`win_w`, `win_h`, `win_x`, `win_y`) in SQLite `settings` when closing the application.
- Fixed right-click `Hide` / `Unhide` popup menu immediately closing on Windows.

## [1.3.0] - 2026-12-29

- Switched storage backend to SQLite (`trawoti.db`) with defensive validation and `.corrupted.db` recovery.
- Added minimal disk-write buffering (flushes on stop/switch, exit, or every 60s when dirty).
- Added automatic yearly archiving (`trawoti-YYYY.db`) and cross-year Yesterday / Last Week support.
- Added Views & Timesheet window: Today, Yesterday, This Week, Last Week (30m round up/down, manual edit, add entry), and read-only Global filter view with daily totals.
- Replaced legacy FLTK menus/dropdowns with custom dark-themed popups and dropdown pills.
- Ordered groups and tasks alphabetically (by group, then task).
- Enforced single-instance execution with an OS file lock (`trawoti.lock`).

## [1.0.0]

- Initial Rust rewrite with dark UI, groups, hidden tasks, and JSON storage.
