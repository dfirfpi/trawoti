use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};

use crate::date::{MAX_DAY_SECS, SimpleDate, round_down_30m, round_up_30m};

pub const GLOBAL_RESERVED: &str = "#global";
pub const GROUPS_RESERVED: &str = "#groups";
pub const DEFAULT_GROUP: &str = "default";
pub const ALL_GROUPS: &str = "All";
pub const HIDDEN_FILTER: &str = "hidden";
pub const STORAGE_FILE: &str = "trawoti.db";
pub const CORRUPTED_BACKUP_FILE: &str = ".corrupted.db";
pub const MAX_TASK_LEN: usize = 20;
pub const MAX_GROUP_LEN: usize = 20;
pub const MIN_FONT_SIZE: i32 = 10;
pub const MAX_FONT_SIZE: i32 = 16;
pub const DEFAULT_FONT_SIZE: i32 = 12;
pub const DEFAULT_FONT_FAMILY: &str = "Default";

pub const DEFAULT_WIN_W: i32 = 408;
pub const DEFAULT_WIN_H: i32 = 564;
pub const MIN_WIN_W: i32 = 388;
pub const MIN_WIN_H: i32 = 428;
pub const MAX_WIN_W: i32 = 7680;
pub const MAX_WIN_H: i32 = 4320;
pub const MIN_WIN_POS: i32 = -16_384;
pub const MAX_WIN_POS: i32 = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowGeometry {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub w: i32,
    pub h: i32,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            w: DEFAULT_WIN_W,
            h: DEFAULT_WIN_H,
        }
    }
}

/// Strict allowlist of permitted `font_family` values in the SQLite `settings` table.
/// Any tampered value outside this list is rejected as corrupted on startup.
pub const ALLOWED_FONT_FAMILIES: &[&str] = &[
    "Default",
    "Arial",
    "Calibri",
    "Cantarell",
    "Consolas",
    "Courier New",
    "DejaVu Sans",
    "DejaVu Sans Mono",
    "DejaVu Serif",
    "Georgia",
    "Helvetica Neue",
    "Inter",
    "Lato",
    "Liberation Mono",
    "Liberation Sans",
    "Liberation Serif",
    "Menlo",
    "Nimbus Sans",
    "Noto Sans",
    "Noto Sans Mono",
    "Quicksand",
    "Segoe UI",
    "Tahoma",
    "Trebuchet MS",
    "Ubuntu",
    "Verdana",
];

pub fn is_allowed_font_family(name: &str) -> bool {
    ALLOWED_FONT_FAMILIES.contains(&name)
}

/// Case-insensitive alphabetical comparator with deterministic tie-breaker.
pub fn cmp_alpha(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

const SQLITE_HEADER_MAGIC: &[u8; 16] = b"SQLite format 3\0";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterMode {
    All,
    Group(String),
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// OS / filesystem error preventing opening `trawoti.db`.
    Io(String),
    /// Database file is unreadable as SQLite or violates integrity/schema constraints.
    Corrupted(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditOp {
    RoundUp30m,
    RoundDown30m,
    Manual(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub group: String,
    pub hidden: bool,
}

impl Default for Task {
    fn default() -> Self {
        Self {
            group: DEFAULT_GROUP.to_string(),
            hidden: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GlobalFilter {
    pub year: i32,
    pub month: Option<u8>,
    pub week_range: Option<(SimpleDate, SimpleDate)>,
    pub group: Option<String>,
    pub task: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerRow {
    pub date: SimpleDate,
    pub group: String,
    pub task: String,
    pub seconds: u64,
}

pub struct TaskStore {
    db_path: PathBuf,
    conn: Connection,
    pub year: i32,
    pub font_size: i32,
    pub font_family: String,
    pub win_geometry: WindowGeometry,
    pub groups: BTreeSet<String>,
    pub tasks: BTreeMap<String, Task>,
    /// Active year's daily entries: `date -> (task_name -> seconds)`.
    pub entries: BTreeMap<SimpleDate, BTreeMap<String, u64>>,
    /// In-memory dirty set flushed lazily to minimize SSD/disk writes.
    dirty_entries: BTreeSet<(SimpleDate, String)>,
    pub running_task: Option<String>,
}

impl TaskStore {
    /// Defensively opens and validates `trawoti.db`, or initializes a fresh database on first run.
    /// Automatically archives and rolls over to `now.year` if a year change is detected.
    pub fn load(path: &Path, now: SimpleDate) -> Result<Self, LoadError> {
        let mut is_legacy_wal = false;
        let exists = match fs::metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(LoadError::Io(describe_io_error(path, "access", &e))),
            Ok(meta) if meta.is_dir() => {
                return Err(LoadError::Io(format!(
                    "Cannot open '{}': path is a directory, not a regular file.",
                    path.display()
                )));
            }
            Ok(meta) if !meta.is_file() => {
                return Err(LoadError::Io(format!(
                    "Cannot open '{}': path exists but is not a regular file.",
                    path.display()
                )));
            }
            Ok(meta) => {
                // Verify read permission and SQLite3 header magic before passing to SQLite
                let mut f = File::open(path)
                    .map_err(|e| LoadError::Io(describe_io_error(path, "open", &e)))?;
                if meta.len() == 0 {
                    return Err(LoadError::Corrupted(format!(
                        "Database file '{}' is empty (0 bytes).",
                        path.display()
                    )));
                }
                let mut hdr = [0u8; 20];
                if f.read_exact(&mut hdr).is_err() || &hdr[0..16] != SQLITE_HEADER_MAGIC {
                    return Err(LoadError::Corrupted(format!(
                        "File '{}' is not a valid SQLite 3 database.",
                        path.display()
                    )));
                }
                // SQLite header bytes 18 & 19 equal 2 when the DB was left in WAL mode
                is_legacy_wal = hdr[18] == 2 || hdr[19] == 2;
                true
            }
        };

        if !exists {
            return Self::create_fresh_file(path, now.year, true).map_err(LoadError::Io);
        }

        if is_legacy_wal && is_network_or_fuse_path(path) {
            migrate_wal_db_via_local_temp(path).map_err(LoadError::Io)?;
        }

        let conn = open_existing_db_connection(path)?;

        let (
            db_year,
            font_size,
            font_family,
            win_geometry,
            groups,
            tasks,
            entries,
            missing_groups_to_persist,
        ) = validate_and_read_db(&conn).map_err(LoadError::Corrupted)?;

        // Ensure `settings` table and default rows exist for older databases
        let _ = conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (
                 key   TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );",
        );
        let _ = conn.execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES ('font_size', ?1)",
            params![font_size.to_string()],
        );
        let _ = conn.execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES ('font_family', ?1)",
            params![&font_family],
        );
        let _ = conn.execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES ('win_w', ?1)",
            params![win_geometry.w.to_string()],
        );
        let _ = conn.execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES ('win_h', ?1)",
            params![win_geometry.h.to_string()],
        );

        // Persist any auto-reconciled groups that were referenced by tasks
        if !missing_groups_to_persist.is_empty() {
            for g in &missing_groups_to_persist {
                let _ = conn.execute("INSERT OR IGNORE INTO groups (name) VALUES (?1)", params![g]);
            }
        }

        let mut store = Self {
            db_path: path.to_path_buf(),
            conn,
            year: db_year,
            font_size,
            font_family,
            win_geometry,
            groups,
            tasks,
            entries,
            dirty_entries: BTreeSet::new(),
            running_task: None,
        };

        if now.year > store.year {
            store
                .rollover_to_year(now.year)
                .map_err(LoadError::Io)?;
        }

        Ok(store)
    }

    fn create_fresh_file(path: &Path, year: i32, with_sample: bool) -> Result<Self, String> {
        let default_geom = WindowGeometry::default();
        let conn = create_new_db_with_fallback(
            path,
            year,
            DEFAULT_FONT_SIZE,
            DEFAULT_FONT_FAMILY,
            default_geom,
            |tx_conn| {
                tx_conn.execute(
                    "INSERT OR IGNORE INTO groups (name) VALUES (?1)",
                    params![DEFAULT_GROUP],
                )?;
                if with_sample {
                    tx_conn.execute(
                        "INSERT INTO tasks (name, group_name, hidden) VALUES ('sample', ?1, 0)",
                        params![DEFAULT_GROUP],
                    )?;
                }
                Ok(())
            },
        )?;

        let mut groups = BTreeSet::new();
        groups.insert(DEFAULT_GROUP.to_string());
        let mut tasks = BTreeMap::new();
        if with_sample {
            tasks.insert("sample".to_string(), Task::default());
        }

        Ok(Self {
            db_path: path.to_path_buf(),
            conn,
            year,
            font_size: DEFAULT_FONT_SIZE,
            font_family: DEFAULT_FONT_FAMILY.to_string(),
            win_geometry: default_geom,
            groups,
            tasks,
            entries: BTreeMap::new(),
            dirty_entries: BTreeSet::new(),
            running_task: None,
        })
    }

    /// Archives a corrupted `trawoti.db` to `.corrupted.db` (cleaning up WAL/SHM sidecars)
    /// and creates a brand-new empty `trawoti.db`.
    pub fn recover_corrupted_to_empty(path: &Path, year: i32) -> Result<Self, String> {
        let parent = parent_dir(path);
        let backup_path = parent.join(CORRUPTED_BACKUP_FILE);

        if let Ok(meta) = fs::metadata(&backup_path) {
            if meta.is_dir() {
                return Err(format!(
                    "Cannot create backup '{}': a directory with that name exists.",
                    backup_path.display()
                ));
            }
            fs::remove_file(&backup_path)
                .map_err(|e| describe_io_error(&backup_path, "overwrite old backup", &e))?;
        }

        fs::rename(path, &backup_path)
            .map_err(|e| describe_io_error(path, "rename corrupted database", &e))?;

        // Clean up any stale SQLite sidecars left by the corrupted file
        remove_db_sidecars(path);

        Self::create_fresh_file(path, year, false)
    }

    /// Archives the current year's `trawoti.db` as `trawoti-{old_year}.db` and opens a fresh
    /// `trawoti.db` for `new_year` with all `groups` and `tasks` propagated and counters reset to 0.
    pub fn rollover_to_year(&mut self, new_year: i32) -> Result<(), String> {
        if new_year <= self.year {
            return Ok(());
        }

        let _ = self.flush_if_dirty();
        let old_year = self.year;

        if self.db_path != Path::new(":memory:") {
            let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");

            // Swap with an in-memory connection first so the file handle is closed before rename (required on Windows!)
            let placeholder = Connection::open_in_memory()
                .map_err(|e| format!("Failed to allocate temporary DB handle: {e}"))?;
            let old_conn = std::mem::replace(&mut self.conn, placeholder);
            drop(old_conn);

            let archive_path = self.archive_path_for_year(old_year);
            if archive_path.exists() {
                let _ = fs::remove_file(&archive_path);
            }
            fs::rename(&self.db_path, &archive_path)
                .map_err(|e| describe_io_error(&self.db_path, "archive previous year DB", &e))?;
            remove_db_sidecars(&self.db_path);

            let groups_snap = self.groups.clone();
            let tasks_snap = self.tasks.clone();
            let new_conn = create_new_db_with_fallback(
                &self.db_path,
                new_year,
                self.font_size,
                &self.font_family,
                self.win_geometry,
                |tx_conn| {
                    for g in &groups_snap {
                        tx_conn.execute("INSERT INTO groups (name) VALUES (?1)", params![g])?;
                    }
                    for (name, task) in &tasks_snap {
                        tx_conn.execute(
                            "INSERT INTO tasks (name, group_name, hidden) VALUES (?1, ?2, ?3)",
                            params![name, task.group, i32::from(task.hidden)],
                        )?;
                    }
                    Ok(())
                },
            )?;

            self.conn = new_conn;
        } else {
            self.conn
                .execute(
                    "UPDATE meta SET value = ?1 WHERE key = 'year'",
                    params![new_year.to_string()],
                )
                .map_err(|e| format!("Failed to update year: {e}"))?;
            self.conn
                .execute("DELETE FROM time_entries", [])
                .map_err(|e| format!("Failed to clear entries: {e}"))?;
        }

        self.year = new_year;
        self.entries.clear();
        self.dirty_entries.clear();
        Ok(())
    }

    pub fn archive_path_for_year(&self, year: i32) -> PathBuf {
        parent_dir(&self.db_path).join(format!("trawoti-{year}.db"))
    }

    /// Flushes modified `(date, task)` counters to SQLite in a single transaction.
    /// Performs **zero disk I/O** if nothing changed since the last flush.
    pub fn flush_if_dirty(&mut self) -> Result<(), String> {
        if self.dirty_entries.is_empty() {
            return Ok(());
        }

        self.conn
            .execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| format!("Failed to start SQLite transaction: {e}"))?;

        let write_res = (|| -> rusqlite::Result<()> {
            for (date, task_name) in &self.dirty_entries {
                let secs = self
                    .entries
                    .get(date)
                    .and_then(|m| m.get(task_name))
                    .copied()
                    .unwrap_or(0);
                let iso = date.to_iso();
                if secs == 0 {
                    self.conn.execute(
                        "DELETE FROM time_entries WHERE work_date = ?1 AND task_name = ?2",
                        params![iso, task_name],
                    )?;
                } else {
                    self.conn.execute(
                        "INSERT INTO time_entries (work_date, task_name, seconds)
                         VALUES (?1, ?2, ?3)
                         ON CONFLICT(work_date, task_name) DO UPDATE SET seconds = excluded.seconds",
                        params![iso, task_name, secs as i64],
                    )?;
                }
            }
            Ok(())
        })();

        match write_res {
            Ok(()) => {
                self.conn
                    .execute_batch("COMMIT;")
                    .map_err(|e| format!("Failed to commit SQLite transaction: {e}"))?;
                self.dirty_entries.clear();
                Ok(())
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK;");
                Err(format!("Failed to write time entries: {e}"))
            }
        }
    }

    /// Updates and persists the UI `font_size` (`10..=16`) in the `settings` table.
    pub fn set_font_size(&mut self, size: i32) -> Result<i32, String> {
        if !(MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&size) {
            return Err(format!(
                "Font size {size} is out of range (must be between {MIN_FONT_SIZE} and {MAX_FONT_SIZE} px)."
            ));
        }

        self.conn
            .execute(
                "INSERT INTO settings (key, value) VALUES ('font_size', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![size.to_string()],
            )
            .map_err(|e| format!("Database error saving font_size: {e}"))?;

        self.font_size = size;
        Ok(size)
    }

    /// Updates and persists the UI `font_family` (validated against `ALLOWED_FONT_FAMILIES`)
    /// in the `settings` table.
    pub fn set_font_family(&mut self, family: &str) -> Result<String, String> {
        let trimmed = family.trim();
        if !is_allowed_font_family(trimmed) {
            return Err(format!(
                "Font '{trimmed}' is not in the allowed font list."
            ));
        }

        self.conn
            .execute(
                "INSERT INTO settings (key, value) VALUES ('font_family', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![trimmed],
            )
            .map_err(|e| format!("Database error saving font_family: {e}"))?;

        self.font_family = trimmed.to_string();
        Ok(self.font_family.clone())
    }

    /// Persists the main window size and position (`win_w`, `win_h`, `win_x`, `win_y`)
    /// into SQLite `settings` in a single transaction on application exit.
    pub fn save_window_geometry(&mut self, geom: WindowGeometry) -> Result<(), String> {
        let w = geom.w.clamp(MIN_WIN_W, MAX_WIN_W);
        let h = geom.h.clamp(MIN_WIN_H, MAX_WIN_H);
        let pos = match (geom.x, geom.y) {
            (Some(x), Some(y)) => Some((
                x.clamp(MIN_WIN_POS, MAX_WIN_POS),
                y.clamp(MIN_WIN_POS, MAX_WIN_POS),
            )),
            _ => None,
        };

        self.conn
            .execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| format!("Failed to start settings transaction: {e}"))?;

        let res = (|| -> rusqlite::Result<()> {
            self.conn.execute(
                "INSERT INTO settings (key, value) VALUES ('win_w', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![w.to_string()],
            )?;
            self.conn.execute(
                "INSERT INTO settings (key, value) VALUES ('win_h', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![h.to_string()],
            )?;
            if let Some((x, y)) = pos {
                self.conn.execute(
                    "INSERT INTO settings (key, value) VALUES ('win_x', ?1)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![x.to_string()],
                )?;
                self.conn.execute(
                    "INSERT INTO settings (key, value) VALUES ('win_y', ?1)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![y.to_string()],
                )?;
            }
            Ok(())
        })();

        match res {
            Ok(()) => {
                self.conn
                    .execute_batch("COMMIT;")
                    .map_err(|e| format!("Failed to commit window geometry: {e}"))?;
                self.win_geometry = WindowGeometry {
                    x: pos.map(|(x, _)| x),
                    y: pos.map(|(_, y)| y),
                    w,
                    h,
                };
                Ok(())
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK;");
                Err(format!("Failed saving window geometry: {e}"))
            }
        }
    }

    /// Returns all group names sorted alphabetically (case-insensitive).
    pub fn group_names(&self) -> Vec<String> {
        let mut list: Vec<String> = self.groups.iter().cloned().collect();
        list.sort_by(|a, b| cmp_alpha(a, b));
        list
    }

    /// Returns `(group, task_name)` pairs ordered alphabetically by group, then task.
    pub fn tasks_ordered(&self, group_filter: Option<&str>) -> Vec<(String, String)> {
        let mut items: Vec<(String, String)> = self
            .tasks
            .iter()
            .filter(|(_, task)| group_filter.is_none_or(|g| task.group == g))
            .map(|(name, task)| (task.group.clone(), name.clone()))
            .collect();
        items.sort_by(|a, b| cmp_alpha(&a.0, &b.0).then_with(|| cmp_alpha(&a.1, &b.1)));
        items
    }

    /// Returns visible user task names ordered alphabetically by `(group, task_name)`.
    pub fn visible_tasks(&self, filter: &FilterMode) -> Vec<String> {
        let mut items: Vec<(&str, &str)> = self
            .tasks
            .iter()
            .filter(|(_, task)| match filter {
                FilterMode::All => !task.hidden,
                FilterMode::Group(g) => !task.hidden && task.group == *g,
                FilterMode::Hidden => task.hidden,
            })
            .map(|(name, task)| (task.group.as_str(), name.as_str()))
            .collect();

        items.sort_by(|a, b| cmp_alpha(a.0, b.0).then_with(|| cmp_alpha(a.1, b.1)));
        items.into_iter().map(|(_, name)| name.to_string()).collect()
    }

    pub fn get_task(&self, name: &str) -> Option<&Task> {
        self.tasks.get(name)
    }

    pub fn is_running(&self, name: &str) -> bool {
        self.running_task.as_deref() == Some(name)
    }

    /// Total seconds worked across all tasks on `today`.
    pub fn global_day_seconds(&self, today: SimpleDate) -> u64 {
        self.entries
            .get(&today)
            .map(|m| m.values().copied().sum())
            .unwrap_or(0)
    }

    /// Seconds worked on `name` on `today`.
    pub fn task_day_seconds(&self, name: &str, today: SimpleDate) -> u64 {
        self.entries
            .get(&today)
            .and_then(|m| m.get(name))
            .copied()
            .unwrap_or(0)
    }

    /// Current-year cumulative seconds for `name` (non-cumulative across years).
    pub fn task_year_seconds(&self, name: &str) -> u64 {
        self.entries
            .values()
            .filter_map(|m| m.get(name))
            .copied()
            .sum()
    }

    /// Most recent date in the active year on which `name` has recorded time.
    pub fn task_last_worked_date(&self, name: &str) -> Option<SimpleDate> {
        self.entries
            .iter()
            .rev()
            .find(|(_, m)| m.get(name).copied().unwrap_or(0) > 0)
            .map(|(d, _)| *d)
    }

    pub fn add_group(&mut self, raw_group: &str) -> Result<String, String> {
        let group = raw_group.trim();
        validate_group_name(group)?;

        let group_lower = group.to_lowercase();
        if self.groups.iter().any(|g| g.to_lowercase() == group_lower) {
            return Err(format!("Group '{group}' already exists"));
        }

        self.conn
            .execute("INSERT INTO groups (name) VALUES (?1)", params![group])
            .map_err(|e| format!("Database error adding group '{group}': {e}"))?;

        self.groups.insert(group.to_string());
        Ok(group.to_string())
    }

    pub fn add_task(&mut self, raw_group: &str, raw_name: &str) -> Result<String, String> {
        let name = raw_name.trim();
        validate_task_name(name)?;

        let name_lower = name.to_lowercase();
        if self
            .tasks
            .keys()
            .any(|existing| existing.to_lowercase() == name_lower)
        {
            return Err(format!("Task '{name}' already exists"));
        }

        let trimmed_group = raw_group.trim();
        let group = if trimmed_group.is_empty() {
            DEFAULT_GROUP.to_string()
        } else {
            validate_group_name(trimmed_group)?;
            let grp_lower = trimmed_group.to_lowercase();
            self.groups
                .iter()
                .find(|g| g.to_lowercase() == grp_lower)
                .cloned()
                .unwrap_or_else(|| trimmed_group.to_string())
        };

        if !self.groups.contains(&group) {
            self.conn
                .execute("INSERT OR IGNORE INTO groups (name) VALUES (?1)", params![group])
                .map_err(|e| format!("Database error adding group '{group}': {e}"))?;
            self.groups.insert(group.clone());
        }

        self.conn
            .execute(
                "INSERT INTO tasks (name, group_name, hidden) VALUES (?1, ?2, 0)",
                params![name, group],
            )
            .map_err(|e| format!("Database error adding task '{name}': {e}"))?;

        self.tasks.insert(
            name.to_string(),
            Task {
                group,
                hidden: false,
            },
        );
        Ok(name.to_string())
    }

    /// Reassigns an existing task to another group (`new_group` is validated and matched
    /// case-insensitively against existing groups).
    pub fn set_task_group(&mut self, task_name: &str, new_group: &str) -> Result<String, String> {
        let Some(curr_grp) = self.tasks.get(task_name).map(|t| t.group.clone()) else {
            return Err(format!("Task '{task_name}' does not exist."));
        };

        let trimmed = new_group.trim();
        let target_group = if trimmed.is_empty() {
            DEFAULT_GROUP.to_string()
        } else {
            validate_group_name(trimmed)?;
            let lower = trimmed.to_lowercase();
            self.groups
                .iter()
                .find(|g| g.to_lowercase() == lower)
                .cloned()
                .unwrap_or_else(|| trimmed.to_string())
        };

        if curr_grp == target_group {
            return Ok(target_group);
        }

        self.conn
            .execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| format!("Failed starting transaction: {e}"))?;

        let db_res = (|| -> rusqlite::Result<()> {
            if !self.groups.contains(&target_group) {
                self.conn.execute(
                    "INSERT OR IGNORE INTO groups (name) VALUES (?1)",
                    params![&target_group],
                )?;
            }
            self.conn.execute(
                "UPDATE tasks SET group_name = ?1 WHERE name = ?2",
                params![&target_group, task_name],
            )?;
            Ok(())
        })();

        match db_res {
            Ok(()) => {
                self.conn
                    .execute_batch("COMMIT;")
                    .map_err(|e| format!("Failed committing group change: {e}"))?;
                self.groups.insert(target_group.clone());
                if let Some(task) = self.tasks.get_mut(task_name) {
                    task.group = target_group.clone();
                }
                Ok(target_group)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK;");
                Err(format!("Database error moving task '{task_name}': {e}"))
            }
        }
    }

    /// Removes a custom group (rejecting `'default'`) and moves all of its tasks to `'default'`.
    /// Returns the number of tasks reassigned to `'default'`.
    pub fn delete_group(&mut self, raw_group: &str) -> Result<usize, String> {
        let trimmed = raw_group.trim();
        if trimmed.is_empty() {
            return Err("Group name cannot be empty.".to_string());
        }
        if trimmed.eq_ignore_ascii_case(DEFAULT_GROUP) {
            return Err("The 'default' group cannot be removed.".to_string());
        }

        let Some(target) = self
            .groups
            .iter()
            .find(|g| g.eq_ignore_ascii_case(trimmed))
            .cloned()
        else {
            return Err(format!("Group '{trimmed}' does not exist."));
        };

        let moved_count = self
            .tasks
            .values()
            .filter(|t| t.group == target)
            .count();

        self.conn
            .execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| format!("Failed starting group removal transaction: {e}"))?;

        let db_res = (|| -> rusqlite::Result<()> {
            self.conn.execute(
                "INSERT OR IGNORE INTO groups (name) VALUES (?1)",
                params![DEFAULT_GROUP],
            )?;
            self.conn.execute(
                "UPDATE tasks SET group_name = ?1 WHERE group_name = ?2",
                params![DEFAULT_GROUP, &target],
            )?;
            self.conn
                .execute("DELETE FROM groups WHERE name = ?1", params![&target])?;
            Ok(())
        })();

        match db_res {
            Ok(()) => {
                self.conn
                    .execute_batch("COMMIT;")
                    .map_err(|e| format!("Failed committing group removal: {e}"))?;
                self.groups.insert(DEFAULT_GROUP.to_string());
                self.groups.remove(&target);
                for task in self.tasks.values_mut() {
                    if task.group == target {
                        task.group = DEFAULT_GROUP.to_string();
                    }
                }
                Ok(moved_count)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK;");
                Err(format!("Database error removing group '{target}': {e}"))
            }
        }
    }

    pub fn task_count_in_group(&self, group_name: &str) -> usize {
        self.tasks.values().filter(|t| t.group == group_name).count()
    }

    pub fn set_task_hidden(&mut self, selected: Option<&str>, hidden: bool) -> bool {
        let Some(name) = selected.filter(|s| !s.is_empty()) else {
            return false;
        };
        let Some(curr_hidden) = self.tasks.get(name).map(|t| t.hidden) else {
            return false;
        };
        if curr_hidden == hidden {
            return false;
        }

        if hidden && self.running_task.as_deref() == Some(name) {
            self.stop_all();
        }

        if self
            .conn
            .execute(
                "UPDATE tasks SET hidden = ?1 WHERE name = ?2",
                params![i32::from(hidden), name],
            )
            .is_err()
        {
            return false;
        }

        if let Some(task) = self.tasks.get_mut(name) {
            task.hidden = hidden;
        }
        true
    }

    pub fn toggle_task(&mut self, name: &str, now: SimpleDate) -> Result<bool, String> {
        if !self.tasks.contains_key(name) {
            return Err("Task not found".to_string());
        }

        if now.year > self.year {
            self.rollover_to_year(now.year)?;
        }

        if self.running_task.as_deref() == Some(name) {
            self.stop_all();
            Ok(false)
        } else {
            let _ = self.flush_if_dirty();
            self.running_task = Some(name.to_string());
            Ok(true)
        }
    }

    pub fn stop_all(&mut self) {
        self.running_task = None;
        let _ = self.flush_if_dirty();
    }

    /// 1-second tick: updates RAM only (`dirty_entries`) with zero disk writes!
    /// Performs automatic archival rollover if New Year midnight is crossed.
    pub fn tick(&mut self, now: SimpleDate) {
        if now.year > self.year {
            let _ = self.rollover_to_year(now.year);
        }

        if let Some(name) = self.running_task.clone()
            && self.tasks.contains_key(&name)
        {
            let day_map = self.entries.entry(now).or_default();
            let secs = day_map.entry(name.clone()).or_insert(0);
            if *secs < MAX_DAY_SECS {
                *secs += 1;
                self.dirty_entries.insert((now, name));
            }
        }
    }

    pub fn delete_task(&mut self, selected: Option<&str>) -> bool {
        let Some(name) = selected.filter(|s| !s.is_empty()) else {
            return false;
        };
        if !self.tasks.contains_key(name) {
            return false;
        }

        if self.running_task.as_deref() == Some(name) {
            self.stop_all();
        }

        if self
            .conn
            .execute("DELETE FROM tasks WHERE name = ?1", params![name])
            .is_err()
        {
            return false;
        }

        self.tasks.remove(name);
        for day_map in self.entries.values_mut() {
            day_map.remove(name);
        }
        self.dirty_entries.retain(|(_, t)| t != name);
        true
    }

    // -------------------------------------------------------------------------
    // Views & Timesheet Editing (Today, Yesterday, This Week, Last Week, Global)
    // -------------------------------------------------------------------------

    /// Editable range covers `Last Week` (Mon..Sun) through `This Week` (Mon..Sun),
    /// which encompasses `Today`, `Yesterday`, `This Week`, and `Last Week`.
    pub fn is_date_editable(date: SimpleDate, today: SimpleDate) -> bool {
        let this_mon = today.monday_of_week();
        let last_mon = this_mon.add_days(-7);
        let this_sun = this_mon.add_days(6);
        date >= last_mon && date <= this_sun
    }

    pub fn get_entry_seconds(&self, date: SimpleDate, task_name: &str) -> u64 {
        if date.year == self.year {
            return self
                .entries
                .get(&date)
                .and_then(|m| m.get(task_name))
                .copied()
                .unwrap_or(0);
        }

        let archive = self.archive_path_for_year(date.year);
        if !archive.is_file() {
            return 0;
        }
        let Ok(conn) = open_archive_db_connection(&archive) else {
            return 0;
        };
        conn.query_row(
            "SELECT seconds FROM time_entries WHERE work_date = ?1 AND task_name = ?2",
            params![date.to_iso(), task_name],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or(0)
        .max(0) as u64
    }

    /// Reads `(date, task_name) -> seconds` across `start..=end` (seamlessly bridging
    /// `trawoti-{year-1}.db` when `Yesterday` or `Last Week` crosses January 1).
    pub fn entries_in_range(
        &self,
        start: SimpleDate,
        end: SimpleDate,
    ) -> BTreeMap<(SimpleDate, String), u64> {
        let mut out = BTreeMap::new();
        if start > end {
            return out;
        }

        // 1. Active year in-memory entries
        for (date, map) in self.entries.range(start..=end) {
            for (task_name, &secs) in map {
                if secs > 0 {
                    out.insert((*date, task_name.clone()), secs);
                }
            }
        }

        // 2. Cross-year archived entries (e.g. Dec 28..31 when viewing Last Week in early Jan)
        for yr in start.year..=end.year {
            if yr == self.year {
                continue;
            }
            let archive = self.archive_path_for_year(yr);
            if !archive.is_file() {
                continue;
            }
            if let Ok(conn) = open_archive_db_connection(&archive)
                && let Ok(mut stmt) = conn.prepare(
                    "SELECT work_date, task_name, seconds FROM time_entries
                     WHERE work_date >= ?1 AND work_date <= ?2 AND seconds > 0",
                )
                && let Ok(rows) = stmt.query_map(params![start.to_iso(), end.to_iso()], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })
            {
                for row in rows.flatten() {
                    if let Some(d) = SimpleDate::from_iso(&row.0)
                        && row.2 > 0
                    {
                        out.insert((d, row.1), (row.2 as u64).min(MAX_DAY_SECS));
                    }
                }
            }
        }

        out
    }

    /// Applies one of the 3 edit operations (`RoundUp30m`, `RoundDown30m`, `Manual`)
    /// to `(date, task_name)`. Strictly restricted to `Today`, `Yesterday`, `This Week`, `Last Week`.
    pub fn apply_edit(
        &mut self,
        date: SimpleDate,
        task_name: &str,
        op: EditOp,
        today: SimpleDate,
    ) -> Result<u64, String> {
        if !Self::is_date_editable(date, today) {
            return Err(
                "Editing is only allowed for Today, Yesterday, This Week, and Last Week."
                    .to_string(),
            );
        }

        let Some(task_meta) = self.tasks.get(task_name).cloned() else {
            return Err(format!("Task '{task_name}' does not exist."));
        };

        let current = self.get_entry_seconds(date, task_name);
        let new_secs = match op {
            EditOp::RoundUp30m => round_up_30m(current),
            EditOp::RoundDown30m => round_down_30m(current),
            EditOp::Manual(val) => {
                if val > MAX_DAY_SECS {
                    return Err("Single-day task time cannot exceed 24h (86400s).".to_string());
                }
                val
            }
        };

        if date.year == self.year {
            let iso = date.to_iso();
            if new_secs == 0 {
                self.conn
                    .execute(
                        "DELETE FROM time_entries WHERE work_date = ?1 AND task_name = ?2",
                        params![iso, task_name],
                    )
                    .map_err(|e| format!("Database error deleting entry: {e}"))?;
                if let Some(day_map) = self.entries.get_mut(&date) {
                    day_map.remove(task_name);
                    if day_map.is_empty() {
                        self.entries.remove(&date);
                    }
                }
            } else {
                self.conn
                    .execute(
                        "INSERT INTO time_entries (work_date, task_name, seconds)
                         VALUES (?1, ?2, ?3)
                         ON CONFLICT(work_date, task_name) DO UPDATE SET seconds = excluded.seconds",
                        params![iso, task_name, new_secs as i64],
                    )
                    .map_err(|e| format!("Database error updating entry: {e}"))?;
                self.entries
                    .entry(date)
                    .or_default()
                    .insert(task_name.to_string(), new_secs);
            }
            self.dirty_entries
                .remove(&(date, task_name.to_string()));
        } else {
            // Cross-year edit (e.g. editing Dec 29..31 in `Last Week` during the first week of Jan)
            let archive = self.archive_path_for_year(date.year);
            if !archive.is_file() {
                return Err(format!(
                    "Archive '{}' not found for editing {}.",
                    archive.display(),
                    date.to_iso()
                ));
            }
            let conn = open_archive_db_connection(&archive)
                .map_err(|e| format!("Cannot open archive '{}': {e}", archive.display()))?;
            let _ = conn.execute("PRAGMA foreign_keys = ON;", []);
            let iso = date.to_iso();
            if new_secs == 0 {
                conn.execute(
                    "DELETE FROM time_entries WHERE work_date = ?1 AND task_name = ?2",
                    params![iso, task_name],
                )
                .map_err(|e| format!("Archive delete error: {e}"))?;
            } else {
                conn.execute(
                    "INSERT OR IGNORE INTO groups (name) VALUES (?1)",
                    params![task_meta.group],
                )
                .map_err(|e| format!("Archive group sync error: {e}"))?;
                conn.execute(
                    "INSERT OR IGNORE INTO tasks (name, group_name, hidden) VALUES (?1, ?2, ?3)",
                    params![task_name, task_meta.group, i32::from(task_meta.hidden)],
                )
                .map_err(|e| format!("Archive task sync error: {e}"))?;
                conn.execute(
                    "INSERT INTO time_entries (work_date, task_name, seconds)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(work_date, task_name) DO UPDATE SET seconds = excluded.seconds",
                    params![iso, task_name, new_secs as i64],
                )
                .map_err(|e| format!("Archive update error: {e}"))?;
            }
        }

        Ok(new_secs)
    }

    /// Discovers available years (`self.year` plus any `trawoti-YYYY.db` archives in the directory),
    /// sorted newest-first.
    pub fn available_years(&self) -> Vec<i32> {
        let mut years = BTreeSet::new();
        years.insert(self.year);

        if self.db_path != Path::new(":memory:")
            && let Ok(read_dir) = fs::read_dir(parent_dir(&self.db_path))
        {
            for entry in read_dir.flatten() {
                if let Some(fname) = entry.file_name().to_str()
                    && let Some(mid) = fname
                        .strip_prefix("trawoti-")
                        .and_then(|s| s.strip_suffix(".db"))
                    && mid.len() == 4
                    && let Ok(yr) = mid.parse::<i32>()
                    && (1970..=9999).contains(&yr)
                {
                    years.insert(yr);
                }
            }
        }

        years.into_iter().rev().collect()
    }

    /// Queries chronological ledger rows for the read-only Global View with flexible filters.
    pub fn query_global(&self, filter: &GlobalFilter) -> Vec<LedgerRow> {
        let mut rows = Vec::new();

        if filter.year == self.year {
            for (&date, day_map) in &self.entries {
                if !matches_date_filter(date, filter) {
                    continue;
                }
                for (task_name, &secs) in day_map {
                    if secs == 0 {
                        continue;
                    }
                    let grp = self
                        .tasks
                        .get(task_name)
                        .map(|t| t.group.as_str())
                        .unwrap_or(DEFAULT_GROUP);
                    if !matches_task_group_filter(task_name, grp, filter) {
                        continue;
                    }
                    rows.push(LedgerRow {
                        date,
                        group: grp.to_string(),
                        task: task_name.clone(),
                        seconds: secs,
                    });
                }
            }
        } else {
            let archive = self.archive_path_for_year(filter.year);
            if let Ok(conn) = open_archive_db_connection(&archive)
                && let Ok(mut stmt) = conn.prepare(
                    "SELECT e.work_date, COALESCE(t.group_name, 'default'), e.task_name, e.seconds
                     FROM time_entries e
                     LEFT JOIN tasks t ON t.name = e.task_name
                     WHERE e.seconds > 0
                     ORDER BY e.work_date ASC, e.task_name ASC",
                )
                && let Ok(mapped) = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })
            {
                for item in mapped.flatten() {
                    if let Some(date) = SimpleDate::from_iso(&item.0)
                        && matches_date_filter(date, filter)
                        && matches_task_group_filter(&item.2, &item.1, filter)
                        && item.3 > 0
                    {
                        rows.push(LedgerRow {
                            date,
                            group: item.1,
                            task: item.2,
                            seconds: (item.3 as u64).min(MAX_DAY_SECS),
                        });
                    }
                }
            }
        }

        rows.sort_by(|a, b| {
            a.date
                .cmp(&b.date)
                .then_with(|| cmp_alpha(&a.group, &b.group))
                .then_with(|| cmp_alpha(&a.task, &b.task))
        });
        rows
    }
}

fn matches_date_filter(date: SimpleDate, filter: &GlobalFilter) -> bool {
    if let Some(m) = filter.month
        && date.month != m
    {
        return false;
    }
    if let Some((start, end)) = filter.week_range
        && (date < start || date > end)
    {
        return false;
    }
    true
}

fn matches_task_group_filter(task_name: &str, group_name: &str, filter: &GlobalFilter) -> bool {
    if let Some(g) = &filter.group
        && group_name != g
    {
        return false;
    }
    if let Some(t) = &filter.task
        && task_name != t
    {
        return false;
    }
    true
}

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn remove_db_sidecars(db_path: &Path) {
    let base = db_path.to_string_lossy();
    let _ = fs::remove_file(format!("{base}-wal"));
    let _ = fs::remove_file(format!("{base}-shm"));
    let _ = fs::remove_file(format!("{base}-journal"));
    let _ = fs::remove_dir(format!("{base}.lock"));
}

fn configure_connection(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;",
    )?;
    // Standard rollback journal (`DELETE`) works across local filesystems AND network shares
    // (Samba/CIFS, NFS, SSHFS, GVFS) without requiring `-shm` mmap or byte-range lock upgrades.
    if conn.execute_batch("PRAGMA journal_mode = DELETE;").is_err() {
        conn.execute_batch("PRAGMA journal_mode = MEMORY;")?;
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn is_network_fstype(fstype: &str) -> bool {
    let f = fstype.to_ascii_lowercase();
    matches!(
        f.as_str(),
        "cifs"
            | "smb3"
            | "smbfs"
            | "nfs"
            | "nfs4"
            | "9p"
            | "ceph"
            | "afs"
            | "ncpfs"
            | "davfs"
            | "vboxsf"
            | "vmhgfs"
    ) || f.starts_with("fuse.")
        || f == "fuse"
        || f.starts_with("smb")
        || f.starts_with("cifs")
}

#[cfg(any(target_os = "linux", test))]
fn unescape_mount_field(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && (b'0'..=b'7').contains(&bytes[i + 1])
            && (b'0'..=b'7').contains(&bytes[i + 2])
            && (b'0'..=b'7').contains(&bytes[i + 3])
        {
            let val = ((bytes[i + 1] - b'0') << 6)
                | ((bytes[i + 2] - b'0') << 3)
                | (bytes[i + 3] - b'0');
            out.push(val);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(any(target_os = "linux", test))]
fn fstype_for_path_in_mounts(abs_path: &Path, mounts_text: &str) -> Option<String> {
    let mut best_match: Option<(usize, String)> = None;
    for line in mounts_text.lines() {
        let mut parts = line.split_whitespace();
        let Some(_dev) = parts.next() else {
            continue;
        };
        let Some(mp_raw) = parts.next() else {
            continue;
        };
        let Some(fstype) = parts.next() else {
            continue;
        };
        let mp_unescaped = unescape_mount_field(mp_raw);
        let mp_path = Path::new(&mp_unescaped);
        if abs_path.starts_with(mp_path) {
            let depth = mp_unescaped.len();
            if best_match.as_ref().is_none_or(|(best_d, _)| depth >= *best_d) {
                best_match = Some((depth, fstype.to_string()));
            }
        }
    }
    best_match.map(|(_, fs)| fs)
}

#[cfg(target_os = "linux")]
fn is_network_or_fuse_path(path: &Path) -> bool {
    let dir = parent_dir(path);
    let abs = fs::canonicalize(dir)
        .or_else(|_| std::path::absolute(dir))
        .unwrap_or_else(|_| dir.to_path_buf());
    if let Ok(mounts) = fs::read_to_string("/proc/mounts")
        && let Some(fstype) = fstype_for_path_in_mounts(&abs, &mounts)
    {
        return is_network_fstype(&fstype);
    }
    false
}

#[cfg(not(target_os = "linux"))]
fn is_network_or_fuse_path(_path: &Path) -> bool {
    false
}

#[cfg(unix)]
fn sqlite_file_uri_with_vfs(path: &Path, vfs: &str) -> io::Result<String> {
    use std::os::unix::ffi::OsStrExt;

    let abs = std::path::absolute(path)?;
    let bytes = abs.as_os_str().as_bytes();
    let mut uri = String::with_capacity(bytes.len() + 32);
    uri.push_str("file://");
    for &b in bytes {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                uri.push(b as char);
            }
            _ => {
                uri.push_str(&format!("%{b:02X}"));
            }
        }
    }
    uri.push_str("?vfs=");
    uri.push_str(vfs);
    Ok(uri)
}

#[cfg(unix)]
fn open_with_optional_unix_vfs(path: &Path, vfs: Option<&str>) -> rusqlite::Result<Connection> {
    match vfs {
        None => Connection::open(path),
        Some(vfs_name) => {
            // Safe because `InstanceLock` guarantees single-instance execution
            let _ = fs::remove_dir(format!("{}.lock", path.to_string_lossy()));
            let uri = sqlite_file_uri_with_vfs(path, vfs_name)
                .map_err(|_| rusqlite::Error::InvalidPath(path.to_path_buf()))?;
            let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                | rusqlite::OpenFlags::SQLITE_OPEN_CREATE
                | rusqlite::OpenFlags::SQLITE_OPEN_URI
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
            Connection::open_with_flags(uri, flags)
        }
    }
}

#[cfg(unix)]
fn candidate_unix_vfses(path: &Path) -> [Option<&'static str>; 3] {
    if is_network_or_fuse_path(path) {
        [Some("unix-dotfile"), Some("unix-none"), None]
    } else {
        [None, Some("unix-dotfile"), Some("unix-none")]
    }
}

/// Converts a legacy WAL-flagged DB on a network share into rollback (`DELETE`) mode via local `/tmp`.
fn migrate_wal_db_via_local_temp(path: &Path) -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("trawoti-wal-mig-{}.db", std::process::id()));
    let _ = fs::remove_file(&tmp);
    remove_db_sidecars(&tmp);

    fs::copy(path, &tmp).map_err(|e| describe_io_error(path, "copy WAL database", &e))?;
    let src_wal = PathBuf::from(format!("{}-wal", path.to_string_lossy()));
    if src_wal.is_file() {
        let dst_wal = PathBuf::from(format!("{}-wal", tmp.to_string_lossy()));
        let _ = fs::copy(&src_wal, &dst_wal);
    }

    let mig_res = (|| -> rusqlite::Result<()> {
        let c = Connection::open(&tmp)?;
        c.execute_batch("PRAGMA journal_mode = DELETE;")?;
        Ok(())
    })();

    if let Err(e) = mig_res {
        let _ = fs::remove_file(&tmp);
        remove_db_sidecars(&tmp);
        return Err(format!(
            "Failed migrating WAL database '{}' for network share: {e}",
            path.display()
        ));
    }

    fs::copy(&tmp, path).map_err(|e| describe_io_error(path, "write migrated database", &e))?;
    let _ = fs::remove_file(&tmp);
    remove_db_sidecars(&tmp);
    remove_db_sidecars(path);
    Ok(())
}

#[cfg(unix)]
fn open_existing_db_connection(path: &Path) -> Result<Connection, LoadError> {
    let candidates = candidate_unix_vfses(path);
    let mut last_err: Option<LoadError> = None;

    for vfs in candidates {
        match open_with_optional_unix_vfs(path, vfs) {
            Ok(conn) => {
                if let Err(e) = configure_connection(&conn) {
                    last_err = Some(LoadError::Io(format!(
                        "Database '{}' failed configuration: {e}",
                        path.display()
                    )));
                    continue;
                }
                return Ok(conn);
            }
            Err(e) => {
                let classified = classify_sqlite_open_err(path, &e);
                if matches!(classified, LoadError::Corrupted(_)) {
                    return Err(classified);
                }
                last_err = Some(classified);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        LoadError::Io(format!("Cannot open database '{}'.", path.display()))
    }))
}

#[cfg(not(unix))]
fn open_existing_db_connection(path: &Path) -> Result<Connection, LoadError> {
    let conn = Connection::open(path).map_err(|e| classify_sqlite_open_err(path, &e))?;
    configure_connection(&conn).map_err(|e| {
        LoadError::Corrupted(format!(
            "Database '{}' failed initialization: {e}",
            path.display()
        ))
    })?;
    Ok(conn)
}

#[cfg(unix)]
fn open_archive_db_connection(path: &Path) -> rusqlite::Result<Connection> {
    let mut last_err = None;
    for vfs in candidate_unix_vfses(path) {
        match open_with_optional_unix_vfs(path, vfs) {
            Ok(conn) => {
                let _ = configure_connection(&conn);
                return Ok(conn);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or(rusqlite::Error::InvalidQuery))
}

#[cfg(not(unix))]
fn open_archive_db_connection(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    let _ = configure_connection(&conn);
    Ok(conn)
}

#[cfg(unix)]
fn create_new_db_with_fallback<F>(
    path: &Path,
    year: i32,
    font_size: i32,
    font_family: &str,
    geom: WindowGeometry,
    seed: F,
) -> Result<Connection, String>
where
    F: Fn(&Connection) -> rusqlite::Result<()>,
{
    let candidates = candidate_unix_vfses(path);
    let mut last_err = String::new();

    for vfs in candidates {
        let attempt = (|| -> rusqlite::Result<Connection> {
            let conn = open_with_optional_unix_vfs(path, vfs)?;
            configure_connection(&conn)?;
            conn.execute_batch("BEGIN IMMEDIATE;")?;
            init_schema(&conn, year, font_size, font_family, geom)?;
            seed(&conn)?;
            conn.execute_batch("COMMIT;")?;
            Ok(conn)
        })();

        match attempt {
            Ok(conn) => return Ok(conn),
            Err(e) => {
                last_err = e.to_string();
                let _ = fs::remove_file(path);
                remove_db_sidecars(path);
            }
        }
    }

    Err(format!("Cannot create '{}': {last_err}", path.display()))
}

#[cfg(not(unix))]
fn create_new_db_with_fallback<F>(
    path: &Path,
    year: i32,
    font_size: i32,
    font_family: &str,
    geom: WindowGeometry,
    seed: F,
) -> Result<Connection, String>
where
    F: Fn(&Connection) -> rusqlite::Result<()>,
{
    let attempt = (|| -> rusqlite::Result<Connection> {
        let conn = Connection::open(path)?;
        configure_connection(&conn)?;
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        init_schema(&conn, year, font_size, font_family, geom)?;
        seed(&conn)?;
        conn.execute_batch("COMMIT;")?;
        Ok(conn)
    })();

    match attempt {
        Ok(conn) => Ok(conn),
        Err(e) => {
            let _ = fs::remove_file(path);
            remove_db_sidecars(path);
            Err(format!("Cannot create '{}': {e}", path.display()))
        }
    }
}

fn init_schema(
    conn: &Connection,
    year: i32,
    font_size: i32,
    font_family: &str,
    geom: WindowGeometry,
) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (
             key   TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS settings (
             key   TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS groups (
             name TEXT PRIMARY KEY CHECK(length(name) BETWEEN 1 AND 20)
         );
         CREATE TABLE IF NOT EXISTS tasks (
             name       TEXT PRIMARY KEY CHECK(length(name) BETWEEN 1 AND 20),
             group_name TEXT NOT NULL REFERENCES groups(name),
             hidden     INTEGER NOT NULL DEFAULT 0 CHECK(hidden IN (0, 1))
         );
         CREATE TABLE IF NOT EXISTS time_entries (
             work_date TEXT NOT NULL CHECK(length(work_date) = 10),
             task_name TEXT NOT NULL REFERENCES tasks(name) ON DELETE CASCADE,
             seconds   INTEGER NOT NULL CHECK(seconds BETWEEN 0 AND 86400),
             PRIMARY KEY (work_date, task_name)
         );",
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES ('year', ?1)",
        params![year.to_string()],
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('font_size', ?1)",
        params![font_size.to_string()],
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('font_family', ?1)",
        params![font_family],
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('win_w', ?1)",
        params![geom.w.to_string()],
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('win_h', ?1)",
        params![geom.h.to_string()],
    )?;
    if let (Some(x), Some(y)) = (geom.x, geom.y) {
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('win_x', ?1)",
            params![x.to_string()],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('win_y', ?1)",
            params![y.to_string()],
        )?;
    }
    Ok(())
}

type ValidatedDb = (
    i32,
    i32,
    String,
    WindowGeometry,
    BTreeSet<String>,
    BTreeMap<String, Task>,
    BTreeMap<SimpleDate, BTreeMap<String, u64>>,
    Vec<String>,
);

/// Runs SQLite integrity checks, verifies required tables, and strictly validates every row.
fn validate_and_read_db(conn: &Connection) -> Result<ValidatedDb, String> {
    let quick: String = conn
        .query_row("PRAGMA quick_check;", [], |r| r.get(0))
        .map_err(|e| format!("SQLite integrity check failed: {e}"))?;
    if !quick.eq_ignore_ascii_case("ok") {
        return Err(format!("SQLite integrity check reported corruption: {quick}"));
    }

    // Verify all 4 required tables exist
    let mut existing_tables = BTreeSet::new();
    {
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .map_err(|e| format!("Failed reading sqlite_master: {e}"))?;
        let names = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed reading table list: {e}"))?;
        for n in names {
            existing_tables.insert(n.map_err(|e| format!("Corrupted sqlite_master entry: {e}"))?);
        }
    }
    for req in ["meta", "groups", "tasks", "time_entries"] {
        if !existing_tables.contains(req) {
            return Err(format!("Missing required table '{req}' in trawoti.db."));
        }
    }

    // 1. Validate `meta.year`
    let year_str: String = conn
        .query_row("SELECT value FROM meta WHERE key = 'year'", [], |r| r.get(0))
        .optional()
        .map_err(|e| format!("Failed reading 'meta' table: {e}"))?
        .ok_or_else(|| "Missing 'year' entry in 'meta' table.".to_string())?;
    let db_year: i32 = year_str
        .parse()
        .map_err(|_| format!("Invalid 'year' value '{year_str}' in 'meta' table."))?;
    if !(1970..=9999).contains(&db_year) {
        return Err(format!("Out-of-range year '{db_year}' in 'meta' table."));
    }

    // 1b. Strictly validate `settings` table against tampering (allowed keys & allowed values only!)
    let mut font_size = DEFAULT_FONT_SIZE;
    let mut font_family = DEFAULT_FONT_FAMILY.to_string();
    let mut win_w = DEFAULT_WIN_W;
    let mut win_h = DEFAULT_WIN_H;
    let mut win_x: Option<i32> = None;
    let mut win_y: Option<i32> = None;

    if existing_tables.contains("settings") {
        let mut seen_keys_lower = BTreeSet::new();
        let mut stmt = conn
            .prepare("SELECT key, value FROM settings")
            .map_err(|e| format!("Malformed 'settings' table: {e}"))?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| format!("Failed reading 'settings' table: {e}"))?;
        for row in rows {
            let (k, v) = row.map_err(|e| format!("Invalid row types in 'settings' table: {e}"))?;
            if k.is_empty() {
                return Err("Empty key found in 'settings' table.".to_string());
            }
            if !seen_keys_lower.insert(k.to_lowercase()) {
                return Err(format!(
                    "Duplicate setting key '{k}' in 'settings' table (case-insensitive)."
                ));
            }
            match k.as_str() {
                "font_size" => {
                    font_size = parse_strict_i32_setting(&k, &v, MIN_FONT_SIZE, MAX_FONT_SIZE)?;
                }
                "font_family" => {
                    if !is_allowed_font_family(&v) {
                        return Err(format!(
                            "Invalid 'font_family' ('{v}') in 'settings' table (not in allowed font list)."
                        ));
                    }
                    font_family = v;
                }
                "win_w" => {
                    win_w = parse_strict_i32_setting(&k, &v, MIN_WIN_W, MAX_WIN_W)?;
                }
                "win_h" => {
                    win_h = parse_strict_i32_setting(&k, &v, MIN_WIN_H, MAX_WIN_H)?;
                }
                "win_x" => {
                    win_x = Some(parse_strict_i32_setting(&k, &v, MIN_WIN_POS, MAX_WIN_POS)?);
                }
                "win_y" => {
                    win_y = Some(parse_strict_i32_setting(&k, &v, MIN_WIN_POS, MAX_WIN_POS)?);
                }
                _ => {
                    return Err(format!(
                        "Unknown setting key '{k}' in 'settings' table."
                    ));
                }
            }
        }
    }

    if win_x.is_some() != win_y.is_some() {
        return Err(
            "Incomplete window position in 'settings' table ('win_x' and 'win_y' must both be set)."
                .to_string(),
        );
    }
    let win_geometry = WindowGeometry {
        x: win_x,
        y: win_y,
        w: win_w,
        h: win_h,
    };

    // 2. Validate `groups`
    let mut groups = BTreeSet::new();
    let mut seen_groups_lower = BTreeSet::new();
    {
        let mut stmt = conn
            .prepare("SELECT name FROM groups")
            .map_err(|e| format!("Malformed 'groups' table: {e}"))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed reading 'groups': {e}"))?;
        for row in rows {
            let g = row.map_err(|e| format!("Invalid group row (expected TEXT): {e}"))?;
            validate_group_name(&g).map_err(|r| format!("Table 'groups': {r}"))?;
            if !seen_groups_lower.insert(g.to_lowercase()) {
                return Err(format!("Duplicate group '{g}' in 'groups' (case-insensitive)."));
            }
            groups.insert(g);
        }
    }

    let mut missing_groups_to_persist = Vec::new();
    if !seen_groups_lower.contains(DEFAULT_GROUP) {
        groups.insert(DEFAULT_GROUP.to_string());
        seen_groups_lower.insert(DEFAULT_GROUP.to_string());
        missing_groups_to_persist.push(DEFAULT_GROUP.to_string());
    }

    // 3. Validate `tasks` (auto-reconciling any valid group missing from `groups`)
    let mut tasks = BTreeMap::new();
    let mut seen_tasks_lower = BTreeSet::new();
    {
        let mut stmt = conn
            .prepare("SELECT name, group_name, hidden FROM tasks")
            .map_err(|e| format!("Malformed 'tasks' table: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(|e| format!("Failed reading 'tasks': {e}"))?;

        for row in rows {
            let (name, raw_grp, hidden_int) =
                row.map_err(|e| format!("Invalid row types in 'tasks' table: {e}"))?;
            validate_task_name(&name).map_err(|r| format!("Table 'tasks': {r}"))?;
            if !seen_tasks_lower.insert(name.to_lowercase()) {
                return Err(format!("Duplicate task '{name}' in 'tasks' (case-insensitive)."));
            }
            if hidden_int != 0 && hidden_int != 1 {
                return Err(format!(
                    "Task '{name}': 'hidden' must be 0 or 1, found {hidden_int}."
                ));
            }

            let grp = if raw_grp.is_empty() {
                DEFAULT_GROUP.to_string()
            } else {
                validate_group_name(&raw_grp)
                    .map_err(|r| format!("Task '{name}': invalid group '{raw_grp}': {r}"))?;
                let lower = raw_grp.to_lowercase();
                if let Some(existing) = groups.iter().find(|g| g.to_lowercase() == lower).cloned() {
                    existing
                } else {
                    groups.insert(raw_grp.clone());
                    seen_groups_lower.insert(lower);
                    missing_groups_to_persist.push(raw_grp.clone());
                    raw_grp
                }
            };

            tasks.insert(
                name,
                Task {
                    group: grp,
                    hidden: hidden_int == 1,
                },
            );
        }
    }

    // 4. Validate `time_entries`
    let mut entries: BTreeMap<SimpleDate, BTreeMap<String, u64>> = BTreeMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT work_date, task_name, seconds FROM time_entries")
            .map_err(|e| format!("Malformed 'time_entries' table: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(|e| format!("Failed reading 'time_entries': {e}"))?;

        for row in rows {
            let (date_str, task_name, secs_i64) =
                row.map_err(|e| format!("Invalid row types in 'time_entries': {e}"))?;
            let date = SimpleDate::from_iso(&date_str).ok_or_else(|| {
                format!(
                    "Invalid 'work_date' ('{date_str}') in 'time_entries' (expected valid YYYY-MM-DD)."
                )
            })?;
            if date.year != db_year {
                return Err(format!(
                    "Entry date '{date_str}' does not match database tracking year {db_year}."
                ));
            }
            if !tasks.contains_key(&task_name) {
                return Err(format!(
                    "Entry on '{date_str}' references unknown task '{task_name}'."
                ));
            }
            if secs_i64 < 0 || secs_i64 as u64 > MAX_DAY_SECS {
                return Err(format!(
                    "Entry ('{date_str}', '{task_name}'): 'seconds' ({secs_i64}) must be between 0 and {MAX_DAY_SECS}."
                ));
            }
            if secs_i64 > 0 {
                entries
                    .entry(date)
                    .or_default()
                    .insert(task_name, secs_i64 as u64);
            }
        }
    }

    Ok((
        db_year,
        font_size,
        font_family,
        win_geometry,
        groups,
        tasks,
        entries,
        missing_groups_to_persist,
    ))
}

fn parse_strict_i32_setting(key: &str, raw: &str, min: i32, max: i32) -> Result<i32, String> {
    let parsed: i32 = raw.parse().map_err(|_| {
        format!("Invalid '{key}' ('{raw}') in 'settings' table (expected integer {min}..={max}).")
    })?;
    if parsed.to_string() != raw || !(min..=max).contains(&parsed) {
        return Err(format!(
            "Invalid or out-of-range '{key}' ('{raw}') in 'settings' table (must be integer {min}..={max})."
        ));
    }
    Ok(parsed)
}

fn classify_sqlite_open_err(path: &Path, err: &rusqlite::Error) -> LoadError {
    match err {
        rusqlite::Error::SqliteFailure(ffi_err, _) => match ffi_err.code {
            rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt => {
                LoadError::Corrupted(format!(
                    "Database '{}' is corrupted: {err}",
                    path.display()
                ))
            }
            _ => LoadError::Io(format!("Cannot open '{}': {err}", path.display())),
        },
        _ => LoadError::Io(format!("Cannot open '{}': {err}", path.display())),
    }
}

fn describe_io_error(path: &Path, action: &str, err: &io::Error) -> String {
    let disp = path.display();
    let detail = match err.kind() {
        io::ErrorKind::PermissionDenied => {
            "permission denied. Check file and directory permissions".to_string()
        }
        io::ErrorKind::NotFound => "file or parent directory does not exist".to_string(),
        io::ErrorKind::AlreadyExists => "target file already exists".to_string(),
        io::ErrorKind::WouldBlock => "file is locked by another process".to_string(),
        _ => err.to_string(),
    };
    format!("Cannot {action} '{disp}': {detail}.")
}

fn validate_task_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Task name cannot be empty".to_string());
    }
    if name.trim() != name {
        return Err(format!(
            "Task name '{name}' cannot have leading or trailing whitespace"
        ));
    }
    let char_len = name.chars().count();
    if char_len > MAX_TASK_LEN {
        return Err(format!(
            "Task name '{name}' has {char_len} characters (maximum allowed is {MAX_TASK_LEN})"
        ));
    }
    if name.eq_ignore_ascii_case(GLOBAL_RESERVED) || name.eq_ignore_ascii_case(GROUPS_RESERVED) {
        return Err(format!("Task name '{name}' is reserved"));
    }
    Ok(())
}

fn validate_group_name(group: &str) -> Result<(), String> {
    if group.is_empty() {
        return Err("Group name cannot be empty".to_string());
    }
    if group.trim() != group {
        return Err(format!(
            "Group name '{group}' cannot have leading or trailing whitespace"
        ));
    }
    let char_len = group.chars().count();
    if char_len > MAX_GROUP_LEN {
        return Err(format!(
            "Group name '{group}' has {char_len} characters (maximum allowed is {MAX_GROUP_LEN})"
        ));
    }
    if group.eq_ignore_ascii_case(GLOBAL_RESERVED)
        || group.eq_ignore_ascii_case(GROUPS_RESERVED)
        || group.eq_ignore_ascii_case(ALL_GROUPS)
        || group.eq_ignore_ascii_case(HIDDEN_FILTER)
    {
        return Err(format!("Group name '{group}' is reserved"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn d(year: i32, month: u8, day: u8) -> SimpleDate {
        SimpleDate::new(year, month, day).unwrap()
    }

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "trawoti_sql_test_{label}_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sqlite_crud_hide_and_minimal_write_flush() {
        let dir = temp_dir("crud");
        let db_path = dir.join(STORAGE_FILE);
        let today = d(2026, 12, 29);

        let mut store = TaskStore::load(&db_path, today).unwrap();
        store.add_group("ca").unwrap();
        assert!(store.add_group("CA").is_err());

        store.add_task("ca", "presales").unwrap();
        assert!(store.add_task("ca", "PRESALES").is_err());

        store.toggle_task("presales", today).unwrap();
        for _ in 0..5 {
            store.tick(today);
        }
        assert_eq!(store.task_day_seconds("presales", today), 5);
        assert_eq!(store.global_day_seconds(today), 5);

        // Stop flushes dirty buffer to SQLite
        store.stop_all();

        let reloaded = TaskStore::load(&db_path, today).unwrap();
        assert_eq!(reloaded.task_day_seconds("presales", today), 5);
        assert_eq!(reloaded.task_year_seconds("presales"), 5);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn year_rollover_archives_and_starts_from_scratch_with_cross_year_last_week_edit() {
        let dir = temp_dir("rollover");
        let db_path = dir.join(STORAGE_FILE);
        let dec30 = d(2026, 12, 30);

        {
            let mut store = TaskStore::load(&db_path, dec30).unwrap();
            store.add_group("irh").unwrap();
            store.add_task("irh", "fao").unwrap();
            store
                .apply_edit(dec30, "fao", EditOp::Manual(2000), dec30)
                .unwrap();
        }

        // Open on Monday Jan 4, 2027 -> triggers rollover to trawoti-2026.db
        let jan4 = d(2027, 1, 4);
        let mut store_2027 = TaskStore::load(&db_path, jan4).unwrap();
        assert_eq!(store_2027.year, 2027);
        assert!(dir.join("trawoti-2026.db").is_file());

        // Groups and tasks propagated, but 2027 counters start from scratch (0)
        assert!(store_2027.groups.contains("irh"));
        assert!(store_2027.tasks.contains_key("fao"));
        assert_eq!(store_2027.task_year_seconds("fao"), 0);

        // Cross-year Last Week (Mon Dec 28, 2026 .. Sun Jan 3, 2027) still sees Dec 30 and can round it!
        let last_mon = jan4.monday_of_week().add_days(-7);
        let last_sun = last_mon.add_days(6);
        let range = store_2027.entries_in_range(last_mon, last_sun);
        assert_eq!(range.get(&(dec30, "fao".to_string())), Some(&2000));

        let rounded = store_2027
            .apply_edit(dec30, "fao", EditOp::RoundUp30m, jan4)
            .unwrap();
        assert_eq!(rounded, 3600);
        assert_eq!(store_2027.get_entry_seconds(dec30, "fao"), 3600);

        // Dates older than Last Week cannot be edited
        let nov10 = d(2026, 11, 10);
        assert!(
            store_2027
                .apply_edit(nov10, "fao", EditOp::Manual(1800), jan4)
                .is_err()
        );

        // Global view can inspect archived 2026
        assert_eq!(store_2027.available_years(), vec![2027, 2026]);
        let rows_2026 = store_2027.query_global(&GlobalFilter {
            year: 2026,
            month: Some(12),
            week_range: None,
            group: None,
            task: Some("fao".to_string()),
        });
        assert_eq!(rows_2026.len(), 1);
        assert_eq!(rows_2026[0].seconds, 3600);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_sqlite_detection_and_recovery() {
        let dir = temp_dir("corrupt");
        let db_path = dir.join(STORAGE_FILE);
        fs::write(&db_path, b"not a sqlite file at all!!").unwrap();

        let today = d(2026, 12, 29);
        match TaskStore::load(&db_path, today) {
            Err(LoadError::Corrupted(_)) => {}
            other => panic!("Expected Corrupted, got {}", if other.is_ok() { "Ok" } else { "Io" }),
        }

        let recovered = TaskStore::recover_corrupted_to_empty(&db_path, 2026).unwrap();
        assert!(recovered.tasks.is_empty());
        assert!(dir.join(CORRUPTED_BACKUP_FILE).is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_group_in_groups_table_is_auto_reconciled() {
        let dir = temp_dir("reconcile_grp");
        let db_path = dir.join(STORAGE_FILE);
        {
            let conn = Connection::open(&db_path).unwrap();
            // Create tables without FK enforcement temporarily to simulate manually-edited DB
            conn.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO meta VALUES ('year', '2026');
                 CREATE TABLE groups (name TEXT PRIMARY KEY);
                 INSERT INTO groups VALUES ('default');
                 CREATE TABLE tasks (name TEXT PRIMARY KEY, group_name TEXT NOT NULL, hidden INTEGER NOT NULL);
                 INSERT INTO tasks VALUES ('ops-audit', 'secops', 0);
                 CREATE TABLE time_entries (work_date TEXT NOT NULL, task_name TEXT NOT NULL, seconds INTEGER NOT NULL, PRIMARY KEY(work_date, task_name));",
            )
            .unwrap();
        }

        let store = TaskStore::load(&db_path, d(2026, 12, 29)).unwrap();
        assert!(store.groups.contains("secops"));
        assert_eq!(store.get_task("ops-audit").unwrap().group, "secops");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn groups_and_tasks_are_ordered_alphabetically_case_insensitively() {
        let dir = temp_dir("alpha_sort");
        let db_path = dir.join(STORAGE_FILE);
        let today = d(2026, 12, 29);

        let mut store = TaskStore::load(&db_path, today).unwrap();
        // Remove initial "sample" task to verify clean ordering
        store.delete_task(Some("sample"));

        store.add_group("Zeta").unwrap();
        store.add_group("alpha").unwrap();
        store.add_group("Beta").unwrap();

        store.add_task("Zeta", "z-two").unwrap();
        store.add_task("Zeta", "A-one").unwrap();
        store.add_task("alpha", "b-task").unwrap();
        store.add_task("alpha", "A-task").unwrap();
        store.add_task("Beta", "mid").unwrap();

        assert_eq!(
            store.group_names(),
            vec!["alpha", "Beta", "default", "Zeta"]
        );
        assert_eq!(
            store.visible_tasks(&FilterMode::All),
            vec!["A-task", "b-task", "mid", "A-one", "z-two"]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_font_size_and_family_persist_propagate_and_detect_tampering() {
        let dir = temp_dir("font_settings");
        let db_path = dir.join(STORAGE_FILE);
        let dec29 = d(2026, 12, 29);

        {
            let mut store = TaskStore::load(&db_path, dec29).unwrap();
            assert_eq!(store.font_size, DEFAULT_FONT_SIZE);
            assert_eq!(store.font_family, DEFAULT_FONT_FAMILY);

            assert!(store.set_font_size(9).is_err());
            assert!(store.set_font_size(17).is_err());
            assert_eq!(store.set_font_size(15).unwrap(), 15);

            assert!(store.set_font_family("Comic Sans MS").is_err());
            assert_eq!(
                store.set_font_family("Liberation Sans").unwrap(),
                "Liberation Sans"
            );
            store
                .save_window_geometry(WindowGeometry {
                    x: Some(220),
                    y: Some(140),
                    w: 460,
                    h: 620,
                })
                .unwrap();
        }

        // Reload in same year and rollover to 2027 — all settings (including geometry) must persist
        {
            let reloaded = TaskStore::load(&db_path, dec29).unwrap();
            assert_eq!(reloaded.font_size, 15);
            assert_eq!(reloaded.font_family, "Liberation Sans");
            assert_eq!(
                reloaded.win_geometry,
                WindowGeometry {
                    x: Some(220),
                    y: Some(140),
                    w: 460,
                    h: 620,
                }
            );
        }
        {
            let rolled = TaskStore::load(&db_path, d(2027, 1, 2)).unwrap();
            assert_eq!(rolled.font_size, 15);
            assert_eq!(rolled.font_family, "Liberation Sans");
            assert_eq!(
                rolled.win_geometry,
                WindowGeometry {
                    x: Some(220),
                    y: Some(140),
                    w: 460,
                    h: 620,
                }
            );
        }

        // Tamper 1: disallowed font_family -> LoadError::Corrupted
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute(
                "UPDATE settings SET value = 'Comic Sans MS' WHERE key = 'font_family'",
                [],
            )
            .unwrap();
        }
        assert!(matches!(
            TaskStore::load(&db_path, d(2027, 1, 2)),
            Err(LoadError::Corrupted(_))
        ));

        // Restore valid font_family, then Tamper 2: unknown key -> LoadError::Corrupted
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute(
                "UPDATE settings SET value = 'Verdana' WHERE key = 'font_family'",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('tampered_key', 'true')",
                [],
            )
            .unwrap();
        }
        assert!(matches!(
            TaskStore::load(&db_path, d(2027, 1, 2)),
            Err(LoadError::Corrupted(_))
        ));

        // Remove unknown key, then Tamper 3: out-of-range win_w -> LoadError::Corrupted
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute("DELETE FROM settings WHERE key = 'tampered_key'", [])
                .unwrap();
            conn.execute("UPDATE settings SET value = '50' WHERE key = 'win_w'", [])
                .unwrap();
        }
        assert!(matches!(
            TaskStore::load(&db_path, d(2027, 1, 2)),
            Err(LoadError::Corrupted(_))
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn minimal_write_buffer_keeps_ticks_in_ram_until_flushed_or_switched() {
        let dir = temp_dir("ram_ticks");
        let db_path = dir.join(STORAGE_FILE);
        let today = d(2026, 12, 29);

        let mut store = TaskStore::load(&db_path, today).unwrap();
        store.add_task("default", "alpha").unwrap();
        store.add_task("default", "beta").unwrap();

        store.toggle_task("alpha", today).unwrap();
        for _ in 0..12 {
            store.tick(today);
        }
        assert_eq!(store.task_day_seconds("alpha", today), 12);

        // Before stop/switch/flush, zero time_entries rows have been written to disk
        {
            let reader = Connection::open(&db_path).unwrap();
            let disk_rows: i64 = reader
                .query_row("SELECT COUNT(*) FROM time_entries", [], |r| r.get(0))
                .unwrap();
            assert_eq!(disk_rows, 0);
        }

        // Switching directly to "beta" flushes "alpha"'s dirty ticks to SQLite automatically
        store.toggle_task("beta", today).unwrap();
        {
            let reader = Connection::open(&db_path).unwrap();
            let alpha_disk: i64 = reader
                .query_row(
                    "SELECT seconds FROM time_entries WHERE task_name = 'alpha'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(alpha_disk, 12);
        }

        for _ in 0..7 {
            store.tick(today);
        }
        store.flush_if_dirty().unwrap();
        // Second flush when clean is a no-op
        store.flush_if_dirty().unwrap();
        store.stop_all();
        drop(store);

        let reloaded = TaskStore::load(&db_path, today).unwrap();
        assert_eq!(reloaded.task_day_seconds("alpha", today), 12);
        assert_eq!(reloaded.task_day_seconds("beta", today), 7);
        assert_eq!(reloaded.global_day_seconds(today), 19);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn task_and_group_naming_validation_boundaries() {
        let dir = temp_dir("naming_bounds");
        let db_path = dir.join(STORAGE_FILE);
        let today = d(2026, 12, 29);
        let mut store = TaskStore::load(&db_path, today).unwrap();

        // Trimming & exact 20-character Unicode boundary (20 'é' chars = 40 UTF-8 bytes, 20 chars)
        let twenty_utf8 = "é".repeat(20);
        let twenty_one_utf8 = "é".repeat(21);
        assert_eq!(store.add_group("  ops  ").unwrap(), "ops");
        assert_eq!(store.add_group(&twenty_utf8).unwrap(), twenty_utf8);
        assert!(store.add_group(&twenty_one_utf8).is_err());
        assert!(store.add_group("").is_err());
        assert!(store.add_group("   ").is_err());

        // Reserved group names (case-insensitive)
        for reserved_grp in ["#global", "#GLOBAL", "#groups", "#GROUPS", "All", "all", "hidden", "HIDDEN"] {
            assert!(
                store.add_group(reserved_grp).is_err(),
                "Group '{reserved_grp}' must be rejected"
            );
        }

        // Task length, trimming, case-insensitive duplicates, and reserved names
        assert_eq!(store.add_task("ops", "  deploy-v1  ").unwrap(), "deploy-v1");
        assert!(store.add_task("default", "DEPLOY-V1").is_err());
        assert_eq!(store.add_task("ops", &twenty_utf8).unwrap(), twenty_utf8);
        assert!(store.add_task("ops", &twenty_one_utf8).is_err());
        assert!(store.add_task("ops", "").is_err());
        assert!(store.add_task("ops", "#global").is_err());
        assert!(store.add_task("ops", "#GROUPS").is_err());

        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hide_unhide_and_delete_stop_running_task_and_cascade_entries() {
        let dir = temp_dir("hide_del");
        let db_path = dir.join(STORAGE_FILE);
        let today = d(2026, 12, 29);

        let mut store = TaskStore::load(&db_path, today).unwrap();
        let _ = store.delete_task(Some("sample"));
        store.add_group("backend").unwrap();
        store.add_task("backend", "api").unwrap();
        store.add_task("backend", "worker").unwrap();

        store.toggle_task("api", today).unwrap();
        for _ in 0..15 {
            store.tick(today);
        }
        assert!(store.is_running("api"));

        // Hiding a running task stops it, flushes its ticks, and moves it to FilterMode::Hidden
        assert!(store.set_task_hidden(Some("api"), true));
        assert!(!store.is_running("api"));
        assert_eq!(store.visible_tasks(&FilterMode::All), vec!["worker"]);
        assert_eq!(
            store.visible_tasks(&FilterMode::Group("backend".to_string())),
            vec!["worker"]
        );
        assert_eq!(store.visible_tasks(&FilterMode::Hidden), vec!["api"]);
        assert_eq!(store.task_day_seconds("api", today), 15);

        // Unhiding restores visibility
        assert!(store.set_task_hidden(Some("api"), false));
        assert_eq!(store.visible_tasks(&FilterMode::All), vec!["api", "worker"]);

        // Deleting a running task stops it and cascades deletion of its time_entries in SQLite
        store.toggle_task("api", today).unwrap();
        store.tick(today);
        assert!(store.delete_task(Some("api")));
        assert!(store.running_task.is_none());
        assert_eq!(store.task_year_seconds("api"), 0);
        assert_eq!(store.global_day_seconds(today), 0);

        drop(store);
        let reloaded = TaskStore::load(&db_path, today).unwrap();
        assert!(reloaded.get_task("api").is_none());
        assert_eq!(reloaded.global_day_seconds(today), 0);

        drop(reloaded);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn edit_operations_zero_row_cleanup_and_editable_date_window() {
        let dir = temp_dir("edit_window");
        let db_path = dir.join(STORAGE_FILE);
        // Tue 2026-12-29 -> This Week: Mon Dec 28..Sun Jan 03; Last Week: Mon Dec 21..Sun Dec 27
        let today = d(2026, 12, 29);

        let mut store = TaskStore::load(&db_path, today).unwrap();
        store.add_task("default", "review").unwrap();

        // Exact editable boundaries
        assert!(!TaskStore::is_date_editable(d(2026, 12, 20), today)); // Sun before Last Week
        assert!(TaskStore::is_date_editable(d(2026, 12, 21), today)); // Mon of Last Week
        assert!(TaskStore::is_date_editable(d(2027, 1, 3), today)); // Sun of This Week
        assert!(!TaskStore::is_date_editable(d(2027, 1, 4), today)); // Next Monday

        assert!(
            store
                .apply_edit(d(2026, 12, 20), "review", EditOp::Manual(1800), today)
                .is_err()
        );
        assert!(
            store
                .apply_edit(today, "review", EditOp::Manual(MAX_DAY_SECS + 1), today)
                .is_err()
        );

        // Manual -> RoundUp30m -> RoundDown30m -> 0s cleanup
        assert_eq!(
            store
                .apply_edit(today, "review", EditOp::Manual(950), today)
                .unwrap(),
            950
        );
        assert_eq!(
            store
                .apply_edit(today, "review", EditOp::RoundUp30m, today)
                .unwrap(),
            1800
        );
        assert_eq!(
            store
                .apply_edit(today, "review", EditOp::Manual(800), today)
                .unwrap(),
            800
        );
        // Rounding 800s (<30m) down yields 0s and removes the SQLite row cleanly
        assert_eq!(
            store
                .apply_edit(today, "review", EditOp::RoundDown30m, today)
                .unwrap(),
            0
        );
        assert_eq!(store.get_entry_seconds(today, "review"), 0);

        {
            let reader = Connection::open(&db_path).unwrap();
            let count: i64 = reader
                .query_row("SELECT COUNT(*) FROM time_entries", [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 0);
        }

        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_midnight_new_year_tick_archives_and_continues_running_task() {
        let dir = temp_dir("midnight_ny");
        let db_path = dir.join(STORAGE_FILE);
        let dec31 = d(2026, 12, 31);
        let jan1 = d(2027, 1, 1);

        let mut store = TaskStore::load(&db_path, dec31).unwrap();
        store.add_group("devops").unwrap();
        store.add_task("devops", "oncall").unwrap();

        store.toggle_task("oncall", dec31).unwrap();
        for _ in 0..5 {
            store.tick(dec31);
        }
        assert_eq!(store.task_year_seconds("oncall"), 5);

        // Crossing midnight into Jan 1, 2027 while running!
        store.tick(jan1);
        assert_eq!(store.year, 2027);
        assert!(dir.join("trawoti-2026.db").is_file());
        assert!(store.is_running("oncall"));

        // Non-cumulative: 2027 starts fresh with 1s, while Dec 31 keeps its 5s in trawoti-2026.db
        assert_eq!(store.task_day_seconds("oncall", jan1), 1);
        assert_eq!(store.task_year_seconds("oncall"), 1);
        assert_eq!(store.get_entry_seconds(dec31, "oncall"), 5);

        store.stop_all();
        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn global_query_filters_by_year_month_week_group_and_task() {
        let dir = temp_dir("global_flt");
        let db_path = dir.join(STORAGE_FILE);
        let dec29 = d(2026, 12, 29);

        let mut store = TaskStore::load(&db_path, dec29).unwrap();
        let _ = store.delete_task(Some("sample"));
        store.add_group("backend").unwrap();
        store.add_group("admin").unwrap();
        store.add_task("backend", "auth").unwrap();
        store.add_task("backend", "cache").unwrap();
        store.add_task("admin", "billing").unwrap();

        // Populate entries across Dec 22 (Last Week) and Dec 29 (This Week)
        let dec22 = d(2026, 12, 22);
        store
            .apply_edit(dec22, "auth", EditOp::Manual(3600), dec29)
            .unwrap();
        store
            .apply_edit(dec22, "billing", EditOp::Manual(1800), dec29)
            .unwrap();
        store
            .apply_edit(dec29, "cache", EditOp::Manual(5400), dec29)
            .unwrap();
        store
            .apply_edit(dec29, "billing", EditOp::Manual(900), dec29)
            .unwrap();

        // Unfiltered 2026 -> 4 rows ordered by date, then group ("admin" < "backend"), then task
        let all_rows = store.query_global(&GlobalFilter {
            year: 2026,
            month: None,
            week_range: None,
            group: None,
            task: None,
        });
        assert_eq!(all_rows.len(), 4);
        assert_eq!(all_rows[0].date, dec22);
        assert_eq!(all_rows[0].group, "admin");
        assert_eq!(all_rows[1].group, "backend");

        // Filter by group "backend"
        let backend_rows = store.query_global(&GlobalFilter {
            year: 2026,
            month: Some(12),
            week_range: None,
            group: Some("backend".to_string()),
            task: None,
        });
        assert_eq!(backend_rows.len(), 2);
        assert_eq!(backend_rows[0].task, "auth");
        assert_eq!(backend_rows[1].task, "cache");

        // Filter by week range (Dec 28..Jan 03) + task "billing"
        let wk_mon = dec29.monday_of_week();
        let wk_rows = store.query_global(&GlobalFilter {
            year: 2026,
            month: None,
            week_range: Some((wk_mon, wk_mon.add_days(6))),
            group: None,
            task: Some("billing".to_string()),
        });
        assert_eq!(wk_rows.len(), 1);
        assert_eq!(wk_rows[0].seconds, 900);

        // Non-matching month returns empty
        let empty_month = store.query_global(&GlobalFilter {
            year: 2026,
            month: Some(5),
            week_range: None,
            group: None,
            task: None,
        });
        assert!(empty_month.is_empty());

        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn defensive_validation_rejects_every_schema_and_row_corruption_vector() {
        let dir = temp_dir("corrupt_vectors");
        let today = d(2026, 12, 29);

        // 1. 0-byte empty file -> LoadError::Corrupted
        let empty_db = dir.join("empty.db");
        fs::write(&empty_db, b"").unwrap();
        assert!(matches!(
            TaskStore::load(&empty_db, today),
            Err(LoadError::Corrupted(_))
        ));

        // Helper to create a valid baseline DB and apply a corrupting SQL snippet
        let assert_sql_corrupted = |name: &str, sql: &str| {
            let p = dir.join(format!("{name}.db"));
            {
                let mut st = TaskStore::load(&p, today).unwrap();
                st.add_task("default", "valid-task").unwrap();
            }
            {
                let conn = Connection::open(&p).unwrap();
                conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
                conn.execute_batch(sql).unwrap();
            }
            assert!(
                matches!(TaskStore::load(&p, today), Err(LoadError::Corrupted(_))),
                "Expected corruption case '{name}' to be rejected"
            );
        };

        // 2. Missing required table
        assert_sql_corrupted("missing_tasks_tbl", "DROP TABLE tasks;");
        // 3. Missing 'year' in meta
        assert_sql_corrupted("missing_year", "DELETE FROM meta WHERE key = 'year';");
        // 4. Non-integer 'year' in meta
        assert_sql_corrupted("bad_year_str", "UPDATE meta SET value = 'twentysix' WHERE key = 'year';");
        // 5. Out-of-range 'year' in meta
        assert_sql_corrupted("old_year", "UPDATE meta SET value = '1850' WHERE key = 'year';");
        // 6. Invalid 'hidden' flag (not 0 or 1) via rebuilt table without CHECK
        assert_sql_corrupted(
            "bad_hidden_flag",
            "DROP TABLE tasks;
             CREATE TABLE tasks (name TEXT PRIMARY KEY, group_name TEXT NOT NULL, hidden INTEGER NOT NULL);
             INSERT INTO tasks VALUES ('valid-task', 'default', 2);",
        );
        // 7. Overlong task name (>20 chars)
        assert_sql_corrupted(
            "overlong_task",
            "DROP TABLE tasks;
             CREATE TABLE tasks (name TEXT PRIMARY KEY, group_name TEXT NOT NULL, hidden INTEGER NOT NULL);
             INSERT INTO tasks VALUES ('this-task-name-is-way-too-long', 'default', 0);",
        );
        // 8. Invalid calendar date (2026-02-29 is not a leap year)
        assert_sql_corrupted(
            "invalid_feb29",
            "INSERT INTO time_entries (work_date, task_name, seconds) VALUES ('2026-02-29', 'valid-task', 600);",
        );
        // 9. Entry year mismatch (2025 entry inside 2026 DB)
        assert_sql_corrupted(
            "wrong_entry_year",
            "INSERT INTO time_entries (work_date, task_name, seconds) VALUES ('2025-12-29', 'valid-task', 600);",
        );
        // 10. Entry referencing non-existent orphan task
        assert_sql_corrupted(
            "orphan_entry_task",
            "INSERT INTO time_entries (work_date, task_name, seconds) VALUES ('2026-12-29', 'ghost-task', 600);",
        );
        // 11. Out-of-range seconds (>86400) via rebuilt table without CHECK
        assert_sql_corrupted(
            "over_24h_seconds",
            "DROP TABLE time_entries;
             CREATE TABLE time_entries (work_date TEXT NOT NULL, task_name TEXT NOT NULL, seconds INTEGER NOT NULL);
             INSERT INTO time_entries VALUES ('2026-12-29', 'valid-task', 90000);",
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_geometry_negative_multimonitor_valid_and_half_position_tamper_rejected() {
        let dir = temp_dir("geom_tamper");
        let db_path = dir.join(STORAGE_FILE);
        let today = d(2026, 12, 29);

        // Negative coordinates (monitor to the left/top of primary) are valid within -16384..=16384
        {
            let mut store = TaskStore::load(&db_path, today).unwrap();
            store
                .save_window_geometry(WindowGeometry {
                    x: Some(-1920),
                    y: Some(-120),
                    w: 440,
                    h: 600,
                })
                .unwrap();
        }
        {
            let loaded = TaskStore::load(&db_path, today).unwrap();
            assert_eq!(loaded.win_geometry.x, Some(-1920));
            assert_eq!(loaded.win_geometry.y, Some(-120));
        }

        // Deleting only `win_y` while leaving `win_x` is detected as incomplete/tampered
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute("DELETE FROM settings WHERE key = 'win_y'", [])
                .unwrap();
        }
        assert!(matches!(
            TaskStore::load(&db_path, today),
            Err(LoadError::Corrupted(_))
        ));

        // Padded whitespace in integer setting (' 12 ') is rejected as non-canonical
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute("DELETE FROM settings WHERE key = 'win_x'", [])
                .unwrap();
            conn.execute("UPDATE settings SET value = ' 12 ' WHERE key = 'font_size'", [])
                .unwrap();
        }
        assert!(matches!(
            TaskStore::load(&db_path, today),
            Err(LoadError::Corrupted(_))
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn directory_at_db_path_is_classified_as_io_error_not_corrupted() {
        let dir = temp_dir("io_vs_corrupt");
        let fake_db_dir = dir.join(STORAGE_FILE);
        fs::create_dir_all(&fake_db_dir).unwrap();

        assert!(matches!(
            TaskStore::load(&fake_db_dir, d(2026, 12, 29)),
            Err(LoadError::Io(_))
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn task_last_worked_date_updates_and_rewinds_when_entry_zeroed() {
        let dir = temp_dir("last_worked");
        let db_path = dir.join(STORAGE_FILE);
        let today = d(2026, 12, 29);
        let dec23 = d(2026, 12, 23);
        let dec28 = d(2026, 12, 28);

        let mut store = TaskStore::load(&db_path, today).unwrap();
        store.add_task("default", "docs").unwrap();
        assert_eq!(store.task_last_worked_date("docs"), None);

        store
            .apply_edit(dec23, "docs", EditOp::Manual(1800), today)
            .unwrap();
        assert_eq!(store.task_last_worked_date("docs"), Some(dec23));

        store
            .apply_edit(dec28, "docs", EditOp::Manual(3600), today)
            .unwrap();
        assert_eq!(store.task_last_worked_date("docs"), Some(dec28));

        // Zeroing out Dec 28 removes that row and rewinds last_worked_date to Dec 23
        store
            .apply_edit(dec28, "docs", EditOp::Manual(0), today)
            .unwrap();
        assert_eq!(store.task_last_worked_date("docs"), Some(dec23));

        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn samba_and_network_mount_fstype_detection_handles_escaped_paths() {
        let sample_mounts = "\
/dev/nvme0n1p2 / ext4 rw,relatime 0 0
//nas.local/work /mnt/Samba\\040Share cifs rw,vers=3.1.1 0 0
gvfsd-fuse /run/user/1000/gvfs fuse.gvfsd-fuse rw,nosuid,nodev 0 0
";
        assert_eq!(
            fstype_for_path_in_mounts(Path::new("/home/user/Documents/trawoti"), sample_mounts)
                .as_deref(),
            Some("ext4")
        );
        assert!(!is_network_fstype("ext4"));

        let smb_fs =
            fstype_for_path_in_mounts(Path::new("/mnt/Samba Share/team/trawoti"), sample_mounts)
                .unwrap();
        assert_eq!(smb_fs, "cifs");
        assert!(is_network_fstype(&smb_fs));

        let gvfs_fs = fstype_for_path_in_mounts(
            Path::new("/run/user/1000/gvfs/smb-share:server=nas,share=work"),
            sample_mounts,
        )
        .unwrap();
        assert_eq!(gvfs_fs, "fuse.gvfsd-fuse");
        assert!(is_network_fstype(&gvfs_fs));
        assert!(is_network_fstype("smb3"));
        assert!(is_network_fstype("nfs4"));
    }

    #[cfg(unix)]
    #[test]
    fn samba_compatible_unix_dotfile_and_none_vfs_create_write_and_migrate_wal() {
        let dir = temp_dir("smb_vfs #1");
        let today = d(2026, 12, 29);

        for vfs in ["unix-dotfile", "unix-none"] {
            let db_path = dir.join(format!("test_{vfs}.db"));
            {
                let conn = open_with_optional_unix_vfs(&db_path, Some(vfs)).unwrap();
                configure_connection(&conn).unwrap();
                let jmode: String = conn
                    .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
                    .unwrap();
                assert_ne!(jmode.to_ascii_lowercase(), "wal");

                conn.execute_batch("BEGIN IMMEDIATE;").unwrap();
                init_schema(
                    &conn,
                    2026,
                    DEFAULT_FONT_SIZE,
                    DEFAULT_FONT_FAMILY,
                    WindowGeometry::default(),
                )
                .unwrap();
                conn.execute("INSERT INTO groups (name) VALUES ('default')", [])
                    .unwrap();
                conn.execute(
                    "INSERT INTO tasks (name, group_name, hidden) VALUES ('smb-task', 'default', 0)",
                    [],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO time_entries (work_date, task_name, seconds) VALUES ('2026-12-29', 'smb-task', 1800)",
                    [],
                )
                .unwrap();
                conn.execute_batch("COMMIT;").unwrap();
            }

            let loaded = TaskStore::load(&db_path, today).unwrap();
            assert_eq!(loaded.task_day_seconds("smb-task", today), 1800);
        }

        // Verify legacy WAL-mode DB migrates cleanly to rollback mode so unix-dotfile can open it
        let wal_db = dir.join("legacy_wal.db");
        {
            let conn = Connection::open(&wal_db).unwrap();
            conn.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
            init_schema(
                &conn,
                2026,
                DEFAULT_FONT_SIZE,
                DEFAULT_FONT_FAMILY,
                WindowGeometry::default(),
            )
            .unwrap();
            conn.execute("INSERT INTO groups (name) VALUES ('default')", [])
                .unwrap();
            conn.execute(
                "INSERT INTO tasks (name, group_name, hidden) VALUES ('migrated', 'default', 0)",
                [],
            )
            .unwrap();
        }
        migrate_wal_db_via_local_temp(&wal_db).unwrap();
        let dot_conn = open_with_optional_unix_vfs(&wal_db, Some("unix-dotfile")).unwrap();
        let count: i64 = dot_conn
            .query_row("SELECT COUNT(*) FROM tasks WHERE name = 'migrated'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, 1);
        drop(dot_conn);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_group_moves_tasks_to_default_and_set_task_group_reassigns() {
        let dir = temp_dir("grp_move_del");
        let db_path = dir.join(STORAGE_FILE);
        let today = d(2026, 12, 29);

        let mut store = TaskStore::load(&db_path, today).unwrap();
        let _ = store.delete_task(Some("sample"));
        store.add_group("backend").unwrap();
        store.add_group("cloud").unwrap();
        store.add_task("backend", "auth-api").unwrap();
        store.add_task("backend", "legacy-job").unwrap();
        store.set_task_hidden(Some("legacy-job"), true);

        // Cannot remove 'default'
        assert!(store.delete_group("default").is_err());
        assert!(store.delete_group("DEFAULT").is_err());

        // Move `auth-api` from `backend` -> `cloud`
        assert_eq!(store.set_task_group("auth-api", "cloud").unwrap(), "cloud");
        assert_eq!(store.get_task("auth-api").unwrap().group, "cloud");
        assert_eq!(store.task_count_in_group("backend"), 1);
        assert_eq!(store.task_count_in_group("cloud"), 1);

        // Remove `backend` -> hidden `legacy-job` moves to `default`
        let moved = store.delete_group("backend").unwrap();
        assert_eq!(moved, 1);
        assert!(!store.groups.contains("backend"));
        assert_eq!(store.get_task("legacy-job").unwrap().group, "default");
        assert!(store.get_task("legacy-job").unwrap().hidden);

        // Remove `cloud` -> `auth-api` moves to `default`
        let moved2 = store.delete_group("cloud").unwrap();
        assert_eq!(moved2, 1);
        assert_eq!(store.group_names(), vec!["default"]);
        assert_eq!(store.get_task("auth-api").unwrap().group, "default");

        drop(store);
        let reloaded = TaskStore::load(&db_path, today).unwrap();
        assert_eq!(reloaded.group_names(), vec!["default"]);
        assert_eq!(reloaded.get_task("auth-api").unwrap().group, "default");
        assert_eq!(reloaded.get_task("legacy-job").unwrap().group, "default");
        drop(reloaded);

        let _ = fs::remove_dir_all(&dir);
    }
}
