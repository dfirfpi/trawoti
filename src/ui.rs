use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fltk::{
    app, draw,
    enums::{Align, CallbackTrigger, Color, Event, Font, FrameType, Key, Shortcut},
    frame::Frame,
    group::Flex,
    input::Input,
    prelude::*,
    widget::Widget,
    window::Window,
};

use crate::date::{SimpleDate, format_time, today_date};
use crate::lock::{InstanceLock, LOCK_FILE, LockError};
use crate::model::{
    ALL_GROUPS, CORRUPTED_BACKUP_FILE, DEFAULT_FONT_FAMILY, DEFAULT_FONT_SIZE, DEFAULT_GROUP,
    FilterMode, HIDDEN_FILTER, LoadError, MAX_FONT_SIZE, MAX_GROUP_LEN, MAX_TASK_LEN, MAX_WIN_H,
    MAX_WIN_POS, MAX_WIN_W, MIN_FONT_SIZE, MIN_WIN_H, MIN_WIN_POS, MIN_WIN_W, STORAGE_FILE,
    TaskStore, WindowGeometry,
};
use crate::views::{ViewTab, ViewsHandle, build_views_window};
use crate::widgets::{
    CARD_RADIUS, CELL_BG, CELL_BORDER, CELL_HOVER_BG, CELL_HOVER_BORDER, CELL_RUNNING_BG,
    CELL_RUNNING_BORDER, CELL_RUNNING_HOVER_BG, CELL_RUNNING_SELECTED_BG, CELL_SELECTED_BG,
    CELL_SELECTED_BORDER, DropdownPill, FG_COLOR, FOOTER_BG, GRID_BG, MUTED_FG, PopupItem,
    SCROLL_THUMB, SCROLL_TRACK, STATUS_DOT_IDLE, STATUS_DOT_RUN, WIN_BG, apply_ui_font_family,
    ask_corrupted_recovery_modal, init_dark_theme, is_popup_open, make_dark_button,
    make_header_bar, make_primary_button, selectable_font_families, set_ui_font_size,
    show_dark_error_modal, show_error, show_popup_menu, style_input, style_label, ui_font_family,
    ui_font_size,
};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

const GRID_PAD: i32 = 6;
const SCROLLBAR_W: i32 = 8;
const DOUBLE_CLICK_MS: u64 = 420;
const FLUSH_INTERVAL_SECS: f64 = 60.0;

fn cell_h() -> i32 {
    (ui_font_size() * 2 + 16).max(36)
}

/// Ensures restored `(x, y)` keeps the window's top bar reachable on at least one active monitor.
fn clamp_to_visible_screens(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    let count = app::screen_count().max(1);
    for n in 0..count {
        let (sx, sy, sw, sh) = app::screen_xywh(n);
        if sw > 0 && sh > 0 {
            let horiz_ok = x + w >= sx + 64 && x <= sx + sw - 64;
            let vert_ok = y >= sy - 8 && y <= sy + sh - 40;
            if horiz_ok && vert_ok {
                return (x, y);
            }
        }
    }

    let (sx, sy, sw, sh) = app::screen_xywh(0);
    if sw > 0 && sh > 0 {
        let cx = x.clamp(sx, (sx + sw - w.min(sw)).max(sx));
        let cy = y.clamp(sy, (sy + sh - h.min(sh)).max(sy));
        (cx, cy)
    } else {
        (x, y)
    }
}

struct UiState {
    store: Rc<RefCell<TaskStore>>,
    active_filter: FilterMode,
    last_used_group: Option<String>,
    visible_tasks: Vec<String>,
    selected_task: Option<String>,
    hovered_cell: Option<usize>,
    running_hovered: bool,
    scroll_y: i32,
    dragging_scrollbar: bool,
    pending_right_menu: Option<(String, bool)>,
    last_click: Option<(String, Instant)>,
    last_running_click: Option<Instant>,
    last_tick_date: SimpleDate,
    last_valid_geom: WindowGeometry,
    saved_exit_state: bool,

    main_win: Window,
    header_bar: Widget,
    title_frame: Frame,
    group_pill: DropdownPill,
    running_card: Widget,
    grid_widget: Widget,
    footer_widget: Widget,
    dialog_window: Option<Window>,
    views_window: Option<ViewsHandle>,
}

impl UiState {
    fn snapshot_window_geometry(&mut self) {
        if !self.main_win.shown() {
            return;
        }
        let wx = self.main_win.x();
        let wy = self.main_win.y();
        let ww = self.main_win.w();
        let wh = self.main_win.h();

        // Ignore minimized Win32 coordinates (-32000, -32000)
        if (MIN_WIN_POS..=MAX_WIN_POS).contains(&wx)
            && (MIN_WIN_POS..=MAX_WIN_POS).contains(&wy)
            && (MIN_WIN_W..=MAX_WIN_W).contains(&ww)
            && (MIN_WIN_H..=MAX_WIN_H).contains(&wh)
        {
            self.last_valid_geom = WindowGeometry {
                x: Some(wx),
                y: Some(wy),
                w: ww,
                h: wh,
            };
        }
    }

    fn persist_on_exit(&mut self) {
        if self.saved_exit_state {
            return;
        }
        self.snapshot_window_geometry();
        self.saved_exit_state = true;

        let mut store = self.store.borrow_mut();
        let _ = store.flush_if_dirty();
        let _ = store.save_window_geometry(self.last_valid_geom);
    }

    /// Deterministic pixel layout scaled dynamically to `ui_font_size()` (`10..=16` px).
    fn relayout(&mut self) {
        self.snapshot_window_geometry();
        let fs = ui_font_size();
        let w = self.main_win.w();
        let h = self.main_win.h();

        let hdr_h = (fs + 16).max(28);
        let pad = 8;
        let gap = 7;
        let inner_w = (w - pad * 2).max(160);

        self.header_bar.resize(0, 0, w, hdr_h);

        let mut cy = hdr_h + pad;
        let title_h = (fs + 10).max(20);
        self.title_frame.set_label_size(fs + 1);
        self.title_frame.resize(pad, cy, inner_w, title_h);
        cy += title_h + gap;

        let top_h = (fs * 2 + 12).max(32);
        let half_w = (inner_w - 6) / 2;
        let right_w = inner_w - 6 - half_w;
        self.group_pill.widget.resize(pad, cy, half_w, top_h);
        self.running_card
            .resize(pad + half_w + 6, cy, right_w, top_h);
        cy += top_h + gap;

        let footer_h = (fs * 3 + 26).max(58);
        let footer_y = (h - pad - footer_h).max(cy + 80);
        let grid_h = (footer_y - gap - cy).max(60);

        self.grid_widget.resize(pad, cy, inner_w, grid_h);
        self.footer_widget.resize(pad, footer_y, inner_w, footer_h);
    }

    fn apply_font_size(&mut self, new_size: i32) {
        let clamped = new_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        if let Err(err) = self.store.borrow_mut().set_font_size(clamped) {
            show_error(&err);
            return;
        }

        set_ui_font_size(clamped);

        // Ensure comfortable horizontal width when scaling up to 15px–16px
        let min_comfortable_w = (360 + (clamped - 10) * 14).max(MIN_WIN_W);
        if self.main_win.w() < min_comfortable_w {
            let cur_h = self.main_win.h();
            self.main_win.set_size(min_comfortable_w, cur_h);
        }

        self.relayout();
        self.clamp_scroll();
        self.main_win.redraw();

        if let Some(dlg) = self.dialog_window.as_mut() {
            dlg.redraw();
        }
        if let Some(vh) = self.views_window.as_mut() {
            vh.refresh();
        }
    }

    fn apply_font_family(&mut self, family: &str) {
        if let Err(err) = self.store.borrow_mut().set_font_family(family) {
            show_error(&err);
            return;
        }

        apply_ui_font_family(family);
        self.relayout();
        self.clamp_scroll();
        self.main_win.redraw();

        if let Some(dlg) = self.dialog_window.as_mut() {
            dlg.redraw();
        }
        if let Some(vh) = self.views_window.as_mut() {
            vh.refresh();
        }
    }

    fn max_scroll(&self) -> i32 {
        let h = self.grid_widget.h();
        let ch = cell_h();
        let rows = self.visible_tasks.len().div_ceil(2) as i32;
        let content_h = GRID_PAD + rows * (ch + GRID_PAD);
        (content_h - h).max(0)
    }

    fn clamp_scroll(&mut self) {
        let max_s = self.max_scroll();
        self.scroll_y = self.scroll_y.clamp(0, max_s);
    }

    fn sync_group_pill(&mut self) {
        let groups = self.store.borrow().group_names();
        if let FilterMode::Group(active_grp) = &self.active_filter
            && !groups.iter().any(|g| g == active_grp)
        {
            self.active_filter = FilterMode::All;
        }

        match &self.active_filter {
            FilterMode::All => self.group_pill.set_text(ALL_GROUPS, false),
            FilterMode::Group(g) => self.group_pill.set_text(g, false),
            FilterMode::Hidden => self.group_pill.set_text(HIDDEN_FILTER, true),
        }
    }

    fn refresh_visible_tasks(&mut self) {
        self.visible_tasks = self.store.borrow().visible_tasks(&self.active_filter);
        if let Some(sel) = &self.selected_task
            && !self.visible_tasks.iter().any(|name| name == sel)
        {
            self.selected_task = None;
        }
        if let Some(h_idx) = self.hovered_cell
            && h_idx >= self.visible_tasks.len()
        {
            self.hovered_cell = None;
        }
        self.clamp_scroll();
        self.grid_widget.redraw();
    }

    fn refresh_labels(&mut self) {
        self.running_card.redraw();
        self.footer_widget.redraw();
    }

    fn handle_delete_selected(&mut self) {
        let target = self.selected_task.clone();
        let removed = self.store.borrow_mut().delete_task(target.as_deref());
        if removed {
            self.selected_task = None;
            self.last_click = None;
            self.sync_group_pill();
            self.refresh_visible_tasks();
            self.refresh_labels();
        }
    }

    fn handle_tick(&mut self) {
        self.snapshot_window_geometry();
        let today = today_date();
        let day_changed = today != self.last_tick_date;
        let is_running = self.store.borrow().running_task.is_some();

        self.store.borrow_mut().tick(today);

        if day_changed {
            self.last_tick_date = today;
            self.sync_group_pill();
            self.refresh_visible_tasks();
            self.main_win.redraw();
        } else if is_running {
            if is_popup_open() {
                self.main_win.redraw();
            } else {
                self.refresh_labels();
            }
        }
    }

    fn hit_test_cell(&self, mx: i32, my: i32) -> Option<usize> {
        let x = self.grid_widget.x();
        let y = self.grid_widget.y();
        let w = self.grid_widget.w();
        let h = self.grid_widget.h();
        let ch = cell_h();

        if mx < x || mx >= x + w - SCROLLBAR_W - 4 || my < y || my >= y + h {
            return None;
        }

        let avail_w = w - GRID_PAD * 3 - SCROLLBAR_W - 2;
        let col_w = (avail_w / 2).max(60);

        let rel_x = mx - (x + GRID_PAD);
        if rel_x < 0 {
            return None;
        }

        let col = if rel_x < col_w {
            0usize
        } else if rel_x >= col_w + GRID_PAD && rel_x < col_w * 2 + GRID_PAD {
            1usize
        } else {
            return None;
        };

        let content_y = my - (y + GRID_PAD) + self.scroll_y;
        if content_y < 0 {
            return None;
        }
        let stride = ch + GRID_PAD;
        let row = (content_y / stride) as usize;
        let within_row = content_y % stride;
        if within_row >= ch {
            return None;
        }

        let idx = row * 2 + col;
        if idx < self.visible_tasks.len() {
            Some(idx)
        } else {
            None
        }
    }

    fn scroll_to_pointer(&mut self, my: i32) {
        let y = self.grid_widget.y() + 6;
        let sh = (self.grid_widget.h() - 12).max(1);
        let max_s = self.max_scroll();
        if max_s <= 0 {
            self.scroll_y = 0;
            return;
        }
        let ratio = ((my - y) as f64 / sh as f64).clamp(0.0, 1.0);
        self.scroll_y = (ratio * max_s as f64).round() as i32;
        self.grid_widget.redraw();
    }

    fn draw_running_card(&self) {
        let x = self.running_card.x();
        let y = self.running_card.y();
        let w = self.running_card.w();
        let h = self.running_card.h();

        draw::draw_rect_fill(x, y, w, h, WIN_BG);

        let store = self.store.borrow();
        if let Some(name) = &store.running_task
            && let Some(task) = store.get_task(name)
        {
            draw_task_card(
                x,
                y,
                w,
                h,
                &task.group,
                name,
                true,
                false,
                self.running_hovered,
                false,
                Some(STATUS_DOT_RUN),
            );
        } else {
            draw_task_card(
                x,
                y,
                w,
                h,
                "-",
                "Idle",
                false,
                false,
                false,
                true,
                Some(STATUS_DOT_IDLE),
            );
        }
    }

    fn draw_footer(&self) {
        let x = self.footer_widget.x();
        let y = self.footer_widget.y();
        let w = self.footer_widget.w();
        let h = self.footer_widget.h();
        let fs = ui_font_size();
        let timer_fs = (fs + 2).min(16);

        draw::push_clip(x, y, w, h);
        draw::draw_rect_fill(x, y, w, h, WIN_BG);
        draw::draw_rbox(
            x,
            y,
            (w - 1).max(1),
            (h - 1).max(1),
            CARD_RADIUS,
            true,
            FOOTER_BG,
        );
        draw::draw_rbox(
            x,
            y,
            (w - 1).max(1),
            (h - 1).max(1),
            CARD_RADIUS,
            false,
            CELL_BORDER,
        );

        let today = today_date();
        let store = self.store.borrow();

        let (date_str, day_str, task_str) = if let Some(sel) = &self.selected_task
            && store.get_task(sel).is_some()
        {
            let day_secs = store.task_day_seconds(sel, today);
            let yr_secs = store.task_year_seconds(sel);
            let d_str = if day_secs > 0 {
                today.format_display()
            } else if let Some(last_d) = store.task_last_worked_date(sel) {
                last_d.format_display()
            } else {
                "Never run".to_string()
            };
            (
                d_str,
                format!("day:  {}", format_time(day_secs)),
                format!("task: {}", format_time(yr_secs)),
            )
        } else {
            (
                today.format_display(),
                "day:  00h 00m 00s".to_string(),
                "task: 00h 00m 00s".to_string(),
            )
        };

        let work_str = format!("work: {}", format_time(store.global_day_seconds(today)));
        drop(store);

        let mid_x = x + w / 2;
        draw::set_draw_color(CELL_BORDER);
        draw::draw_line(mid_x, y + 8, mid_x, y + h - 8);

        let left_x = x + 10;
        let col_w = (w / 2 - 14).max(40);
        let right_x = mid_x + 10;
        let row_h = (h - 10) / 2;
        let top_ry = y + 5;
        let bot_ry = y + 5 + row_h;

        draw::set_font(Font::HelveticaBold, (fs + 1).min(16));
        draw::set_draw_color(MUTED_FG);
        draw::draw_text2(
            &date_str,
            left_x,
            top_ry,
            col_w,
            row_h,
            Align::Left | Align::Inside,
        );

        draw::set_font(Font::CourierBold, timer_fs);
        draw::set_draw_color(FG_COLOR);
        draw::draw_text2(
            &work_str,
            left_x,
            bot_ry,
            col_w,
            row_h,
            Align::Left | Align::Inside,
        );

        draw::set_font(Font::CourierBold, timer_fs);
        draw::set_draw_color(FG_COLOR);
        draw::draw_text2(
            &day_str,
            right_x,
            top_ry,
            col_w,
            row_h,
            Align::Left | Align::Inside,
        );

        draw::set_font(Font::CourierBold, timer_fs);
        draw::set_draw_color(FG_COLOR);
        draw::draw_text2(
            &task_str,
            right_x,
            bot_ry,
            col_w,
            row_h,
            Align::Left | Align::Inside,
        );

        draw::pop_clip();
    }

    fn draw_grid(&self) {
        let x = self.grid_widget.x();
        let y = self.grid_widget.y();
        let w = self.grid_widget.w();
        let h = self.grid_widget.h();
        let ch = cell_h();

        draw::push_clip(x, y, w, h);
        draw::draw_rect_fill(x, y, w, h, WIN_BG);
        draw::draw_rbox(
            x,
            y,
            (w - 1).max(1),
            (h - 1).max(1),
            CARD_RADIUS,
            true,
            GRID_BG,
        );
        draw::draw_rbox(
            x,
            y,
            (w - 1).max(1),
            (h - 1).max(1),
            CARD_RADIUS,
            false,
            CELL_BORDER,
        );

        draw::push_clip(x + 2, y + 2, (w - 4).max(1), (h - 4).max(1));

        let avail_w = w - GRID_PAD * 3 - SCROLLBAR_W - 2;
        let col_w = (avail_w / 2).max(60);

        let store = self.store.borrow();
        for (idx, name) in self.visible_tasks.iter().enumerate() {
            let row = (idx / 2) as i32;
            let col = (idx % 2) as i32;
            let cx = x + GRID_PAD + col * (col_w + GRID_PAD);
            let cy = y + GRID_PAD + row * (ch + GRID_PAD) - self.scroll_y;

            if cy + ch < y || cy > y + h {
                continue;
            }

            let group_tag = store
                .get_task(name)
                .map(|t| t.group.as_str())
                .unwrap_or(DEFAULT_GROUP);
            let is_running = store.is_running(name);
            let is_selected = self.selected_task.as_deref() == Some(name.as_str());
            let is_hovered = self.hovered_cell == Some(idx);
            let is_hidden = store.get_task(name).is_some_and(|t| t.hidden);
            let dot = if is_running {
                Some(STATUS_DOT_RUN)
            } else {
                None
            };

            draw_task_card(
                cx,
                cy,
                col_w,
                ch,
                group_tag,
                name,
                is_running,
                is_selected,
                is_hovered,
                is_hidden && !is_running,
                dot,
            );
        }
        drop(store);

        let max_s = self.max_scroll();
        let sx = x + w - SCROLLBAR_W - 4;
        let sy = y + 6;
        let sh = (h - 12).max(1);
        draw::draw_rbox(sx, sy, SCROLLBAR_W, sh, 4, true, SCROLL_TRACK);
        if max_s > 0 {
            let rows = self.visible_tasks.len().div_ceil(2) as i32;
            let content_h = (GRID_PAD + rows * (ch + GRID_PAD)).max(1);
            let thumb_h = ((h as f64 / content_h as f64) * sh as f64).round() as i32;
            let thumb_h = thumb_h.clamp(24, sh);
            let thumb_y = sy
                + ((self.scroll_y as f64 / max_s as f64) * (sh - thumb_h) as f64).round() as i32;
            draw::draw_rbox(sx, thumb_y, SCROLLBAR_W, thumb_h, 4, true, SCROLL_THUMB);
        }

        draw::pop_clip();
        draw::pop_clip();
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_task_card(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    group_tag: &str,
    task_name: &str,
    is_running: bool,
    is_selected: bool,
    is_hovered: bool,
    is_muted: bool,
    status_dot: Option<Color>,
) {
    let fs = ui_font_size();
    let tag_fs = (fs - 2).max(9);

    let (bg, border) = match (is_running, is_selected, is_hovered) {
        (true, true, _) => (CELL_RUNNING_SELECTED_BG, CELL_RUNNING_BORDER),
        (true, false, true) => (CELL_RUNNING_HOVER_BG, CELL_RUNNING_BORDER),
        (true, false, false) => (CELL_RUNNING_BG, CELL_RUNNING_BORDER),
        (false, true, _) => (CELL_SELECTED_BG, CELL_SELECTED_BORDER),
        (false, false, true) => (CELL_HOVER_BG, CELL_HOVER_BORDER),
        (false, false, false) => (CELL_BG, CELL_BORDER),
    };

    draw::draw_rbox(
        x,
        y,
        (w - 1).max(1),
        (h - 1).max(1),
        CARD_RADIUS,
        true,
        bg,
    );
    draw::draw_rbox(
        x,
        y,
        (w - 1).max(1),
        (h - 1).max(1),
        CARD_RADIUS,
        false,
        border,
    );

    if let Some(dot_col) = status_dot {
        draw::set_draw_color(dot_col);
        draw::draw_pie(x + w - 13, y + 6, 6, 6, 0.0, 360.0);
    }

    draw::push_clip(x + 5, y + 1, (w - 10).max(1), (h - 2).max(1));

    let top_y = y + 3;
    let top_h = tag_fs + 4;
    let bot_y = top_y + top_h;
    let bot_h = (y + h - bot_y - 2).max(fs + 2);
    let tag_right_pad = if status_dot.is_some() { 18 } else { 12 };

    draw::set_font(Font::Helvetica, tag_fs);
    draw::set_draw_color(if is_running { FG_COLOR } else { MUTED_FG });
    draw::draw_text2(
        group_tag,
        x + 8,
        top_y,
        (w - tag_right_pad).max(1),
        top_h,
        Align::Left | Align::Inside,
    );

    draw::set_font(
        if is_muted {
            Font::HelveticaItalic
        } else {
            Font::HelveticaBold
        },
        fs,
    );
    draw::set_draw_color(if is_muted { MUTED_FG } else { FG_COLOR });
    draw::draw_text2(
        task_name,
        x + 8,
        bot_y,
        (w - 14).max(1),
        bot_h,
        Align::Left | Align::Inside,
    );

    draw::pop_clip();
}

fn open_views(state: &Rc<RefCell<UiState>>, tab: ViewTab) {
    let store_rc = {
        let mut s = state.borrow_mut();
        if let Some(mut old) = s.views_window.take() {
            old.hide();
        }
        let _ = s.store.borrow_mut().flush_if_dirty();
        Rc::clone(&s.store)
    };

    let st_cb = Rc::clone(state);
    let on_change: Rc<dyn Fn()> = Rc::new(move || {
        let mut s = st_cb.borrow_mut();
        if is_popup_open() {
            s.main_win.redraw();
        } else {
            s.refresh_labels();
        }
    });

    let vh = build_views_window(store_rc, on_change, tab);
    state.borrow_mut().views_window = Some(vh);
}

fn open_add_task_dialog(state: &Rc<RefCell<UiState>>) {
    let (groups, default_grp) = {
        let mut s = state.borrow_mut();
        if let Some(mut old) = s.dialog_window.take() {
            old.hide();
        }
        let store_ref = s.store.borrow();
        let grps = store_ref.group_names();
        let pref = if let Some(last) = &s.last_used_group
            && store_ref.groups.contains(last)
        {
            last.clone()
        } else if let FilterMode::Group(g) = &s.active_filter
            && store_ref.groups.contains(g)
        {
            g.clone()
        } else {
            DEFAULT_GROUP.to_string()
        };
        (grps, pref)
    };

    let fs = ui_font_size();
    let dlg_w = (fs * 22 + 92).max(356);
    let dlg_h = (fs * 12 + 96).max(240);
    let ctrl_h = (fs + 18).max(28);
    let lbl_w = (fs * 4 + 16).max(60);

    let mut win = Window::default()
        .with_size(dlg_w, dlg_h)
        .with_label("Add Task");
    win.set_color(WIN_BG);
    win.make_resizable(true);
    win.size_range(320, 200, 0, 0);
    win.make_modal(true);

    let mut col = Flex::new(0, 0, dlg_w, dlg_h, None).column();
    col.set_margin(12);
    col.set_pad(8);

    let chosen_group = Rc::new(RefCell::new(
        if groups.contains(&default_grp) {
            default_grp
        } else {
            groups
                .first()
                .cloned()
                .unwrap_or_else(|| DEFAULT_GROUP.to_string())
        },
    ));

    let mut grp_row = Flex::default().row();
    grp_row.set_pad(6);
    let mut grp_lbl = Frame::default()
        .with_label("Group")
        .with_align(Align::Left | Align::Inside);
    style_label(&mut grp_lbl, Font::Helvetica, fs);
    let mut grp_pill = DropdownPill::new(&chosen_group.borrow());
    grp_row.fixed(&grp_lbl, lbl_w);
    grp_row.end();
    col.fixed(&grp_row, ctrl_h);

    let mut tsk_row = Flex::default().row();
    tsk_row.set_pad(6);
    let mut tsk_lbl = Frame::default()
        .with_label("Task")
        .with_align(Align::Left | Align::Inside);
    style_label(&mut tsk_lbl, Font::Helvetica, fs);
    let mut task_input = Input::default();
    style_input(&mut task_input);
    task_input.set_trigger(CallbackTrigger::EnterKeyAlways);
    task_input.set_tooltip(&format!("Task name (max {MAX_TASK_LEN} chars)"));
    tsk_row.fixed(&tsk_lbl, lbl_w);
    tsk_row.end();
    col.fixed(&tsk_row, ctrl_h);

    let mut mid_spacer = Frame::default();
    mid_spacer.set_frame(FrameType::FlatBox);
    mid_spacer.set_color(WIN_BG);

    let mut btn_row = Flex::default().row();
    btn_row.set_pad(8);
    let mut spacer = Frame::default();
    spacer.set_frame(FrameType::FlatBox);
    spacer.set_color(WIN_BG);
    let mut cancel_btn = make_dark_button("Cancel");
    let mut add_btn = make_primary_button("Add");
    btn_row.fixed(&cancel_btn, (fs * 6 + 22).max(88));
    btn_row.fixed(&add_btn, (fs * 6 + 22).max(88));
    btn_row.end();
    col.fixed(&btn_row, (fs + 20).max(32));

    col.end();
    win.resizable(&col);
    win.end();

    {
        let mut pwin = win.clone();
        let grps = groups.clone();
        let cg = Rc::clone(&chosen_group);
        let mut gp_c = grp_pill.clone();
        grp_pill.on_click(move |ax, ay, mw| {
            let cur = cg.borrow().clone();
            let items: Vec<PopupItem> = grps
                .iter()
                .map(|g| PopupItem::plain(g).with_checked(*g == cur))
                .collect();
            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw, &items)
                && let Some(selected_g) = grps.get(idx)
            {
                *cg.borrow_mut() = selected_g.clone();
                gp_c.set_text(selected_g, false);
            }
        });
    }

    let submit = {
        let st = Rc::clone(state);
        let cg = Rc::clone(&chosen_group);
        let tsk_in = task_input.clone();
        Rc::new(move || {
            let grp = cg.borrow().clone();
            let raw_name = tsk_in.value();
            let result = st.borrow().store.borrow_mut().add_task(&grp, &raw_name);

            match result {
                Ok(added_name) => {
                    let mut s = st.borrow_mut();
                    s.last_used_group = Some(grp.clone());
                    if matches!(s.active_filter, FilterMode::Hidden)
                        || matches!(&s.active_filter, FilterMode::Group(g) if *g != grp)
                    {
                        s.active_filter = FilterMode::Group(grp);
                    }
                    s.selected_task = Some(added_name);
                    s.sync_group_pill();
                    s.refresh_visible_tasks();
                    s.refresh_labels();
                    if let Some(vh) = s.views_window.as_mut() {
                        vh.refresh();
                    }
                    if let Some(mut w) = s.dialog_window.take() {
                        w.hide();
                    }
                }
                Err(msg) => {
                    show_error(&msg);
                    if let Some(dlg) = st.borrow_mut().dialog_window.as_mut() {
                        dlg.make_modal(true);
                    }
                }
            }
        })
    };

    {
        let sub = Rc::clone(&submit);
        add_btn.set_callback(move |_| sub());
    }
    {
        let sub = Rc::clone(&submit);
        task_input.set_callback(move |_| sub());
    }
    {
        let st = Rc::clone(state);
        cancel_btn.set_callback(move |_| {
            if let Some(mut w) = st.borrow_mut().dialog_window.take() {
                w.hide();
            }
        });
    }
    {
        let st = Rc::clone(state);
        win.set_callback(move |w| {
            let _ = st.borrow_mut().dialog_window.take();
            w.hide();
        });
    }

    win.show();
    let _ = task_input.take_focus();
    state.borrow_mut().dialog_window = Some(win);
}

fn open_add_group_dialog(state: &Rc<RefCell<UiState>>) {
    {
        let mut s = state.borrow_mut();
        if let Some(mut old) = s.dialog_window.take() {
            old.hide();
        }
    }

    let fs = ui_font_size();
    let dlg_w = (fs * 20 + 84).max(324);
    let dlg_h = (fs * 6 + 64).max(136);
    let ctrl_h = (fs + 18).max(28);
    let lbl_w = (fs * 4 + 16).max(60);

    let mut win = Window::default()
        .with_size(dlg_w, dlg_h)
        .with_label("Add Group");
    win.set_color(WIN_BG);
    win.make_resizable(true);
    win.size_range(300, 126, 0, 0);
    win.make_modal(true);

    let mut col = Flex::new(0, 0, dlg_w, dlg_h, None).column();
    col.set_margin(12);
    col.set_pad(8);

    let mut grp_row = Flex::default().row();
    grp_row.set_pad(6);
    let mut grp_lbl = Frame::default()
        .with_label("Group")
        .with_align(Align::Left | Align::Inside);
    style_label(&mut grp_lbl, Font::Helvetica, fs);
    let mut group_input = Input::default();
    style_input(&mut group_input);
    group_input.set_trigger(CallbackTrigger::EnterKeyAlways);
    group_input.set_tooltip(&format!("Group name (max {MAX_GROUP_LEN} chars)"));
    grp_row.fixed(&grp_lbl, lbl_w);
    grp_row.end();
    col.fixed(&grp_row, ctrl_h);

    let mut btn_row = Flex::default().row();
    btn_row.set_pad(8);
    let mut spacer = Frame::default();
    spacer.set_frame(FrameType::FlatBox);
    spacer.set_color(WIN_BG);
    let mut cancel_btn = make_dark_button("Cancel");
    let mut add_btn = make_primary_button("Add");
    btn_row.fixed(&cancel_btn, (fs * 6 + 22).max(88));
    btn_row.fixed(&add_btn, (fs * 6 + 22).max(88));
    btn_row.end();
    col.fixed(&btn_row, (fs + 20).max(32));

    col.end();
    win.resizable(&col);
    win.end();

    let submit = {
        let st = Rc::clone(state);
        let grp_in = group_input.clone();
        Rc::new(move || {
            let raw_group = grp_in.value();
            let result = st.borrow().store.borrow_mut().add_group(&raw_group);
            match result {
                Ok(added_grp) => {
                    let mut s = st.borrow_mut();
                    s.last_used_group = Some(added_grp);
                    s.sync_group_pill();
                    if let Some(mut w) = s.dialog_window.take() {
                        w.hide();
                    }
                }
                Err(msg) => {
                    show_error(&msg);
                    if let Some(dlg) = st.borrow_mut().dialog_window.as_mut() {
                        dlg.make_modal(true);
                    }
                }
            }
        })
    };

    {
        let sub = Rc::clone(&submit);
        add_btn.set_callback(move |_| sub());
    }
    {
        let sub = Rc::clone(&submit);
        group_input.set_callback(move |_| sub());
    }
    {
        let st = Rc::clone(state);
        cancel_btn.set_callback(move |_| {
            if let Some(mut w) = st.borrow_mut().dialog_window.take() {
                w.hide();
            }
        });
    }
    {
        let st = Rc::clone(state);
        win.set_callback(move |w| {
            let _ = st.borrow_mut().dialog_window.take();
            w.hide();
        });
    }

    win.show();
    let _ = group_input.take_focus();
    state.borrow_mut().dialog_window = Some(win);
}

fn open_remove_group_dialog(state: &Rc<RefCell<UiState>>) {
    let (removable, initial_grp) = {
        let mut s = state.borrow_mut();
        if let Some(mut old) = s.dialog_window.take() {
            old.hide();
        }
        let rem: Vec<String> = s
            .store
            .borrow()
            .group_names()
            .into_iter()
            .filter(|g| !g.eq_ignore_ascii_case(DEFAULT_GROUP))
            .collect();
        let pref = match &s.active_filter {
            FilterMode::Group(g) if rem.contains(g) => g.clone(),
            _ => rem.first().cloned().unwrap_or_default(),
        };
        (rem, pref)
    };

    if removable.is_empty() {
        show_error("No custom groups to remove ('default' cannot be removed).");
        return;
    }

    let fs = ui_font_size();
    let dlg_w = (fs * 24 + 104).max(380);
    let dlg_h = (fs * 12 + 96).max(226);
    let ctrl_h = (fs + 18).max(28);
    let lbl_w = (fs * 4 + 16).max(60);

    let mut win = Window::default()
        .with_size(dlg_w, dlg_h)
        .with_label("Remove Group");
    win.set_color(WIN_BG);
    win.make_resizable(true);
    win.size_range(340, 196, 0, 0);
    win.make_modal(true);

    let mut col = Flex::new(0, 0, dlg_w, dlg_h, None).column();
    col.set_margin(12);
    col.set_pad(8);

    let chosen_group = Rc::new(RefCell::new(initial_grp.clone()));

    let mut grp_row = Flex::default().row();
    grp_row.set_pad(6);
    let mut grp_lbl = Frame::default()
        .with_label("Group")
        .with_align(Align::Left | Align::Inside);
    style_label(&mut grp_lbl, Font::Helvetica, fs);
    let mut grp_pill = DropdownPill::new(&initial_grp);
    grp_row.fixed(&grp_lbl, lbl_w);
    grp_row.end();
    col.fixed(&grp_row, ctrl_h);

    let format_reassign_note = {
        let st_n = Rc::clone(state);
        move |g: &str| -> String {
            let n = st_n.borrow().store.borrow().task_count_in_group(g);
            let word = if n == 1 { "task" } else { "tasks" };
            format!("{n} {word} in '{g}' will be moved to '{DEFAULT_GROUP}'.")
        }
    };

    let mut info_lbl = Frame::default()
        .with_label(&format_reassign_note(&initial_grp))
        .with_align(Align::Left | Align::Inside | Align::Wrap);
    style_label(&mut info_lbl, Font::Helvetica, (fs - 1).max(10));
    info_lbl.set_label_color(MUTED_FG);
    col.fixed(&info_lbl, fs * 2 + 14);

    let mut mid_spacer = Frame::default();
    mid_spacer.set_frame(FrameType::FlatBox);
    mid_spacer.set_color(WIN_BG);

    let mut btn_row = Flex::default().row();
    btn_row.set_pad(8);
    let mut spacer = Frame::default();
    spacer.set_frame(FrameType::FlatBox);
    spacer.set_color(WIN_BG);
    let mut cancel_btn = make_dark_button("Cancel");
    let mut remove_btn = make_primary_button("Remove");
    btn_row.fixed(&cancel_btn, (fs * 6 + 22).max(88));
    btn_row.fixed(&remove_btn, (fs * 6 + 26).max(96));
    btn_row.end();
    col.fixed(&btn_row, (fs + 20).max(32));

    col.end();
    win.resizable(&col);
    win.end();

    {
        let mut pwin = win.clone();
        let grps = removable.clone();
        let cg = Rc::clone(&chosen_group);
        let mut gp_c = grp_pill.clone();
        let mut info_c = info_lbl.clone();
        grp_pill.on_click(move |ax, ay, mw| {
            let cur = cg.borrow().clone();
            let items: Vec<PopupItem> = grps
                .iter()
                .map(|g| PopupItem::plain(g).with_checked(*g == cur))
                .collect();
            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw, &items)
                && let Some(selected_g) = grps.get(idx)
            {
                *cg.borrow_mut() = selected_g.clone();
                gp_c.set_text(selected_g, false);
                info_c.set_label(&format_reassign_note(selected_g));
                pwin.redraw();
            }
        });
    }

    {
        let st = Rc::clone(state);
        let cg = Rc::clone(&chosen_group);
        remove_btn.set_callback(move |_| {
            let target = cg.borrow().clone();
            let res = st.borrow().store.borrow_mut().delete_group(&target);
            match res {
                Ok(_) => {
                    let mut s = st.borrow_mut();
                    if s.last_used_group.as_deref() == Some(target.as_str()) {
                        s.last_used_group = None;
                    }
                    s.sync_group_pill();
                    s.refresh_visible_tasks();
                    s.refresh_labels();
                    if let Some(vh) = s.views_window.as_mut() {
                        vh.refresh();
                    }
                    if let Some(mut w) = s.dialog_window.take() {
                        w.hide();
                    }
                }
                Err(msg) => {
                    show_error(&msg);
                    if let Some(dlg) = st.borrow_mut().dialog_window.as_mut() {
                        dlg.make_modal(true);
                    }
                }
            }
        });
    }
    {
        let st = Rc::clone(state);
        cancel_btn.set_callback(move |_| {
            if let Some(mut w) = st.borrow_mut().dialog_window.take() {
                w.hide();
            }
        });
    }
    {
        let st = Rc::clone(state);
        win.set_callback(move |w| {
            let _ = st.borrow_mut().dialog_window.take();
            w.hide();
        });
    }

    win.show();
    state.borrow_mut().dialog_window = Some(win);
}

fn open_about_dialog(state: &Rc<RefCell<UiState>>) {
    let active_year = {
        let mut s = state.borrow_mut();
        if let Some(mut old) = s.dialog_window.take() {
            old.hide();
        }
        s.store.borrow().year
    };

    let fs = ui_font_size();
    let dlg_w = (fs * 22 + 96).max(348);
    let dlg_h = (fs * 10 + 70).max(182);

    let mut win = Window::default()
        .with_size(dlg_w, dlg_h)
        .with_label("About trawoti");
    win.set_color(WIN_BG);
    win.make_modal(true);

    let mut col = Flex::new(0, 0, dlg_w, dlg_h, None).column();
    col.set_margin(12);
    col.set_pad(6);

    let mut title = Frame::default()
        .with_label(&format!("trawoti v{APP_VERSION}"))
        .with_align(Align::Center | Align::Inside);
    style_label(&mut title, Font::HelveticaBold, fs + 3);
    col.fixed(&title, fs + 16);

    let mut subtitle = Frame::default()
        .with_label(&format!("track work time  •  SQLite ({active_year})"))
        .with_align(Align::Center | Align::Inside);
    style_label(&mut subtitle, Font::Helvetica, fs);
    subtitle.set_label_color(MUTED_FG);
    col.fixed(&subtitle, fs + 10);

    let mut tip = Frame::default()
        .with_label(
            "Double-click task or Running card to start/stop.\nRight-click a task to Hide / Unhide.",
        )
        .with_align(Align::Center | Align::Inside);
    style_label(&mut tip, Font::Helvetica, (fs - 1).max(10));
    col.fixed(&tip, fs * 2 + 16);

    let mut btn_row = Flex::default().row();
    let mut sp_l = Frame::default();
    sp_l.set_frame(FrameType::FlatBox);
    sp_l.set_color(WIN_BG);
    let mut close_btn = make_primary_button("Close");
    let mut sp_r = Frame::default();
    sp_r.set_frame(FrameType::FlatBox);
    sp_r.set_color(WIN_BG);
    btn_row.fixed(&close_btn, 96);
    btn_row.end();
    col.fixed(&btn_row, (fs + 20).max(32));

    col.end();
    win.end();

    {
        let st = Rc::clone(state);
        close_btn.set_callback(move |_| {
            if let Some(mut w) = st.borrow_mut().dialog_window.take() {
                w.hide();
            }
        });
    }
    {
        let st = Rc::clone(state);
        win.set_callback(move |w| {
            let _ = st.borrow_mut().dialog_window.take();
            w.hide();
        });
    }

    win.show();
    state.borrow_mut().dialog_window = Some(win);
}

fn format_font_display(family: &str) -> String {
    if family == DEFAULT_FONT_FAMILY {
        "Default (Auto)".to_string()
    } else {
        family.to_string()
    }
}

fn format_size_display(sz: i32) -> String {
    if sz == DEFAULT_FONT_SIZE {
        format!("{sz} px (Default)")
    } else {
        format!("{sz} px")
    }
}

fn open_settings_dialog(state: &Rc<RefCell<UiState>>) {
    let cur_family = {
        let mut s = state.borrow_mut();
        if let Some(mut old) = s.dialog_window.take() {
            old.hide();
        }
        s.store.borrow().font_family.clone()
    };

    let fonts = selectable_font_families(&cur_family);
    let fs = ui_font_size();
    let dlg_w = (fs * 24 + 116).max(404);
    let dlg_h = (fs * 13 + 104).max(248);

    let mut win = Window::default()
        .with_size(dlg_w, dlg_h)
        .with_label("Settings — Font & Appearance");
    win.set_color(WIN_BG);
    win.make_resizable(true);
    win.size_range(368, 220, 0, 0);
    win.make_modal(true);

    let mut col = Flex::new(0, 0, dlg_w, dlg_h, None).column();
    col.set_margin(12);
    col.set_pad(8);

    let lbl_w = (fs * 5 + 24).max(80);
    let ctrl_h = (fs + 18).max(30);

    // Row 1: Font Family selector
    let mut font_row = Flex::default().row();
    font_row.set_pad(6);
    let mut font_lbl = Frame::default()
        .with_label("Font")
        .with_align(Align::Left | Align::Inside);
    style_label(&mut font_lbl, Font::Helvetica, fs);
    let mut font_pill = DropdownPill::new(&format_font_display(&cur_family));
    font_row.fixed(&font_lbl, lbl_w);
    font_row.end();
    col.fixed(&font_row, ctrl_h);

    // Row 2: Font Size selector (10..=16 px) with - / + steppers
    let mut size_row = Flex::default().row();
    size_row.set_pad(6);
    let mut size_lbl = Frame::default()
        .with_label("Font Size")
        .with_align(Align::Left | Align::Inside);
    style_label(&mut size_lbl, Font::Helvetica, fs);
    let mut minus_btn = make_dark_button("-");
    let mut size_pill = DropdownPill::new(&format_size_display(fs));
    let mut plus_btn = make_dark_button("+");
    size_row.fixed(&size_lbl, lbl_w);
    size_row.fixed(&minus_btn, 34);
    size_row.fixed(&plus_btn, 34);
    size_row.end();
    col.fixed(&size_row, ctrl_h);

    let mut note = Frame::default()
        .with_label("Changes apply immediately and are saved in trawoti.db.")
        .with_align(Align::Left | Align::Inside);
    style_label(&mut note, Font::Helvetica, (fs - 1).max(10));
    note.set_label_color(MUTED_FG);
    col.fixed(&note, fs + 10);

    let mut sp_mid = Frame::default();
    sp_mid.set_frame(FrameType::FlatBox);
    sp_mid.set_color(WIN_BG);

    let mut btn_row = Flex::default().row();
    let mut sp_l = Frame::default();
    sp_l.set_frame(FrameType::FlatBox);
    sp_l.set_color(WIN_BG);
    let mut close_btn = make_primary_button("Close");
    btn_row.fixed(&close_btn, (fs * 6 + 24).max(96));
    btn_row.end();
    col.fixed(&btn_row, (fs + 20).max(32));

    col.end();
    win.resizable(&col);
    win.end();

    // Font dropdown callback
    {
        let mut pwin = win.clone();
        let st = Rc::clone(state);
        let fonts_c = fonts.clone();
        let mut fp_c = font_pill.clone();
        font_pill.on_click(move |ax, ay, mw| {
            let active_f = ui_font_family();
            let items: Vec<PopupItem> = fonts_c
                .iter()
                .map(|f| PopupItem::plain(format_font_display(f)).with_checked(*f == active_f))
                .collect();
            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw, &items)
                && let Some(chosen) = fonts_c.get(idx)
            {
                fp_c.set_text(&format_font_display(chosen), false);
                st.borrow_mut().apply_font_family(chosen);
                pwin.redraw();
            }
        });
    }

    // Font Size dropdown & -/+ buttons
    let sync_size_labels = {
        let sp_c = size_pill.clone();
        let fl_c = font_lbl.clone();
        let sl_c = size_lbl.clone();
        let nt_c = note.clone();
        let w_c = win.clone();
        Rc::new(move |new_sz: i32| {
            sp_c.clone().set_text(&format_size_display(new_sz), false);
            fl_c.clone().set_label_size(new_sz);
            sl_c.clone().set_label_size(new_sz);
            nt_c.clone().set_label_size((new_sz - 1).max(10));
            w_c.clone().redraw();
        })
    };

    {
        let mut pwin = win.clone();
        let st = Rc::clone(state);
        let sync_c = Rc::clone(&sync_size_labels);
        size_pill.on_click(move |ax, ay, mw| {
            let cur_sz = ui_font_size();
            let sizes: Vec<i32> = (MIN_FONT_SIZE..=MAX_FONT_SIZE).collect();
            let items: Vec<PopupItem> = sizes
                .iter()
                .map(|&sz| PopupItem::plain(format_size_display(sz)).with_checked(sz == cur_sz))
                .collect();
            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw, &items)
                && let Some(&chosen_sz) = sizes.get(idx)
            {
                st.borrow_mut().apply_font_size(chosen_sz);
                sync_c(chosen_sz);
            }
        });
    }
    {
        let st = Rc::clone(state);
        let sync_c = Rc::clone(&sync_size_labels);
        minus_btn.set_callback(move |_| {
            let next = (ui_font_size() - 1).max(MIN_FONT_SIZE);
            st.borrow_mut().apply_font_size(next);
            sync_c(next);
        });
    }
    {
        let st = Rc::clone(state);
        let sync_c = Rc::clone(&sync_size_labels);
        plus_btn.set_callback(move |_| {
            let next = (ui_font_size() + 1).min(MAX_FONT_SIZE);
            st.borrow_mut().apply_font_size(next);
            sync_c(next);
        });
    }
    {
        let st = Rc::clone(state);
        close_btn.set_callback(move |_| {
            if let Some(mut w) = st.borrow_mut().dialog_window.take() {
                w.hide();
            }
        });
    }
    {
        let st = Rc::clone(state);
        win.set_callback(move |w| {
            let _ = st.borrow_mut().dialog_window.take();
            w.hide();
        });
    }

    win.show();
    state.borrow_mut().dialog_window = Some(win);
}

pub fn run() {
    let app = app::App::default();
    init_dark_theme();

    let _instance_lock = match InstanceLock::acquire(Path::new(LOCK_FILE)) {
        Ok(lock) => lock,
        Err(LockError::AlreadyRunning) => {
            show_dark_error_modal(
                "trawoti - Already Running",
                "Another instance of trawoti is already running.\nClose the existing window before starting a new one.",
            );
            return;
        }
        Err(LockError::Io(err)) => {
            show_dark_error_modal(&format!("Cannot Open {LOCK_FILE}"), &err);
            return;
        }
    };

    let today = today_date();
    let storage_path = Path::new(STORAGE_FILE);
    let store = match TaskStore::load(storage_path, today) {
        Ok(s) => s,
        Err(LoadError::Io(err)) => {
            show_dark_error_modal(&format!("Cannot Open {STORAGE_FILE}"), &err);
            return;
        }
        Err(LoadError::Corrupted(reason)) => {
            if !ask_corrupted_recovery_modal(STORAGE_FILE, CORRUPTED_BACKUP_FILE, &reason) {
                return;
            }
            match TaskStore::recover_corrupted_to_empty(storage_path, today.year) {
                Ok(empty_store) => empty_store,
                Err(err) => {
                    show_dark_error_modal("Recovery Failed", &err);
                    return;
                }
            }
        }
    };

    set_ui_font_size(store.font_size);
    apply_ui_font_family(&store.font_family);
    let init_fs = ui_font_size();
    let saved_geom = store.win_geometry;
    let min_comfortable_w = (360 + (init_fs - 10) * 14).max(MIN_WIN_W);
    let init_w = saved_geom.w.max(min_comfortable_w).clamp(MIN_WIN_W, MAX_WIN_W);
    let init_h = saved_geom.h.clamp(MIN_WIN_H, MAX_WIN_H);

    let store_rc = Rc::new(RefCell::new(store));

    let mut wind = Window::default()
        .with_size(init_w, init_h)
        .with_label("trawoti");
    if let (Some(gx), Some(gy)) = (saved_geom.x, saved_geom.y) {
        let (vx, vy) = clamp_to_visible_screens(gx, gy, init_w, init_h);
        wind = wind.with_pos(vx, vy);
    }
    wind.set_color(WIN_BG);
    wind.make_resizable(true);
    wind.size_range(MIN_WIN_W, MIN_WIN_H, 0, 0);

    let state_holder: Rc<RefCell<Option<Rc<RefCell<UiState>>>>> = Rc::new(RefCell::new(None));

    // 1. Custom-drawn HeaderBar: Tasks | View | Settings | Help
    let header_bar = {
        let holder = Rc::clone(&state_holder);
        make_header_bar(
            &["Tasks", "View", "Settings", "Help"],
            &format!("v{APP_VERSION}"),
            move |tab_idx, ax, ay| {
                let Some(st) = holder.borrow().clone() else {
                    return;
                };
                let mut pwin = st.borrow().main_win.clone();
                match tab_idx {
                    0 => {
                        let items = vec![
                            PopupItem::plain("Add Task...").with_shortcut("Ctrl+N"),
                            PopupItem::plain("Add Group...").with_shortcut("Ctrl+G"),
                            PopupItem::plain("Remove Group...").with_divider(),
                            PopupItem::plain("Delete Selected").with_shortcut("Del"),
                        ];
                        if let Some(choice) = show_popup_menu(&mut pwin, ax, ay, 196, &items) {
                            match choice {
                                0 => open_add_task_dialog(&st),
                                1 => open_add_group_dialog(&st),
                                2 => open_remove_group_dialog(&st),
                                3 => st.borrow_mut().handle_delete_selected(),
                                _ => {}
                            }
                        }
                    }
                    1 => {
                        let items = vec![
                            PopupItem::plain("Today").with_shortcut("Ctrl+1"),
                            PopupItem::plain("Yesterday").with_shortcut("Ctrl+2"),
                            PopupItem::plain("This Week").with_shortcut("Ctrl+3"),
                            PopupItem::plain("Last Week")
                                .with_shortcut("Ctrl+4")
                                .with_divider(),
                            PopupItem::plain("Global View...").with_shortcut("Ctrl+L"),
                        ];
                        if let Some(choice) = show_popup_menu(&mut pwin, ax, ay, 196, &items) {
                            let tab = match choice {
                                0 => ViewTab::Today,
                                1 => ViewTab::Yesterday,
                                2 => ViewTab::ThisWeek,
                                3 => ViewTab::LastWeek,
                                _ => ViewTab::Global,
                            };
                            open_views(&st, tab);
                        }
                    }
                    2 => {
                        let cur_fs = ui_font_size();
                        let cur_fam = ui_font_family();
                        let sizes: Vec<i32> = (MIN_FONT_SIZE..=MAX_FONT_SIZE).collect();
                        let mut items = Vec::with_capacity(sizes.len() + 1);
                        items.push(
                            PopupItem::plain(format!("Font: {cur_fam}..."))
                                .with_shortcut("Ctrl+,")
                                .with_divider(),
                        );
                        for &sz in &sizes {
                            let lbl = if sz == DEFAULT_FONT_SIZE {
                                format!("Font Size: {sz} px (Default)")
                            } else {
                                format!("Font Size: {sz} px")
                            };
                            let mut it = PopupItem::plain(lbl).with_checked(sz == cur_fs);
                            if sz == MIN_FONT_SIZE {
                                it = it.with_shortcut("Ctrl+-");
                            } else if sz == MAX_FONT_SIZE {
                                it = it.with_shortcut("Ctrl++");
                            }
                            items.push(it);
                        }
                        if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, 232, &items) {
                            if idx == 0 {
                                open_settings_dialog(&st);
                            } else if let Some(&chosen_sz) = sizes.get(idx - 1) {
                                st.borrow_mut().apply_font_size(chosen_sz);
                            }
                        }
                    }
                    3 => {
                        let items = vec![PopupItem::plain(format!("About trawoti v{APP_VERSION}"))];
                        if show_popup_menu(&mut pwin, ax, ay, 210, &items).is_some() {
                            open_about_dialog(&st);
                        }
                    }
                    _ => {}
                }
            },
        )
    };

    // 2. Title ("trawoti - track work time")
    let mut title_frame = Frame::default()
        .with_label("trawoti - track work time")
        .with_align(Align::Center | Align::Inside);
    style_label(&mut title_frame, Font::HelveticaBold, init_fs + 1);
    title_frame.set_label_color(MUTED_FG);

    // 3. Unlabeled Group DropdownPill + double-clickable Running card
    let mut group_pill = DropdownPill::new(ALL_GROUPS);
    let mut running_card = Widget::default();

    // 4. Custom-drawn 2-column rounded task grid
    let mut grid_widget = Widget::new(8, 102, init_w - 16, 380, None);

    // 5. Custom-drawn rounded 2x2 footer card
    let mut footer_widget = Widget::default();
    footer_widget.handle(|_, _| false);

    wind.resizable(&grid_widget);
    wind.end();

    let state = Rc::new(RefCell::new(UiState {
        store: Rc::clone(&store_rc),
        active_filter: FilterMode::All,
        last_used_group: None,
        visible_tasks: Vec::new(),
        selected_task: None,
        hovered_cell: None,
        running_hovered: false,
        scroll_y: 0,
        dragging_scrollbar: false,
        pending_right_menu: None,
        last_click: None,
        last_running_click: None,
        last_tick_date: today,
        last_valid_geom: WindowGeometry {
            x: saved_geom.x,
            y: saved_geom.y,
            w: init_w,
            h: init_h,
        },
        saved_exit_state: false,
        main_win: wind.clone(),
        header_bar,
        title_frame,
        group_pill: group_pill.clone(),
        running_card: running_card.clone(),
        grid_widget: grid_widget.clone(),
        footer_widget: footer_widget.clone(),
        dialog_window: None,
        views_window: None,
    }));
    *state_holder.borrow_mut() = Some(Rc::clone(&state));

    {
        let mut st = state.borrow_mut();
        st.relayout();
        st.sync_group_pill();
        st.refresh_visible_tasks();
        st.refresh_labels();
    }

    // Custom Group DropdownPill popup (with italic `hidden` always last)
    {
        let st = Rc::clone(&state);
        group_pill.on_click(move |ax, ay, mw| {
            let (mut pwin, groups, active) = {
                let s = st.borrow();
                (
                    s.main_win.clone(),
                    s.store.borrow().group_names(),
                    s.active_filter.clone(),
                )
            };

            let mut modes = Vec::with_capacity(groups.len() + 2);
            let mut items = Vec::with_capacity(groups.len() + 2);

            let mut all_item = PopupItem::plain(ALL_GROUPS).with_checked(active == FilterMode::All);
            if groups.is_empty() {
                all_item = all_item.with_divider();
            }
            items.push(all_item);
            modes.push(FilterMode::All);

            let last_i = groups.len().saturating_sub(1);
            for (i, g) in groups.iter().enumerate() {
                let m = FilterMode::Group(g.clone());
                let mut it = PopupItem::plain(g).with_checked(active == m);
                if i == last_i {
                    it = it.with_divider();
                }
                items.push(it);
                modes.push(m);
            }

            items.push(
                PopupItem::plain(HIDDEN_FILTER)
                    .with_italic(true)
                    .with_checked(active == FilterMode::Hidden),
            );
            modes.push(FilterMode::Hidden);

            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw, &items)
                && let Some(chosen_mode) = modes.get(idx)
            {
                let mut s = st.borrow_mut();
                s.active_filter = chosen_mode.clone();
                s.scroll_y = 0;
                s.hovered_cell = None;
                s.sync_group_pill();
                s.refresh_visible_tasks();
                s.refresh_labels();
            }
        });
    }

    // Custom draw for footer card
    {
        let st = Rc::clone(&state);
        footer_widget.draw(move |_| {
            st.borrow().draw_footer();
        });
    }

    // Custom draw, hover & double-click-to-stop on Running card
    {
        let st = Rc::clone(&state);
        running_card.draw(move |_| {
            st.borrow().draw_running_card();
        });
    }
    {
        let st = Rc::clone(&state);
        running_card.handle(move |w, ev| match ev {
            Event::Enter => {
                let mut s = st.borrow_mut();
                let is_active = s.store.borrow().running_task.is_some();
                if is_active && !s.running_hovered {
                    s.running_hovered = true;
                    w.redraw();
                }
                true
            }
            Event::Leave => {
                let mut s = st.borrow_mut();
                if s.running_hovered {
                    s.running_hovered = false;
                    w.redraw();
                }
                true
            }
            Event::Push if app::event_mouse_button() == app::MouseButton::Left => {
                let mut s = st.borrow_mut();
                if s.store.borrow().running_task.is_some() {
                    let now_inst = Instant::now();
                    let is_double = s.last_running_click.is_some_and(|t| {
                        now_inst.duration_since(t) <= Duration::from_millis(DOUBLE_CLICK_MS)
                    });
                    if is_double {
                        s.last_running_click = None;
                        s.running_hovered = false;
                        s.store.borrow_mut().stop_all();
                        s.refresh_labels();
                        s.grid_widget.redraw();
                    } else {
                        s.last_running_click = Some(now_inst);
                    }
                }
                true
            }
            _ => false,
        });
    }

    // Custom draw & interaction on 2-column task grid
    {
        let st = Rc::clone(&state);
        grid_widget.draw(move |_| {
            st.borrow().draw_grid();
        });
    }
    {
        let st = Rc::clone(&state);
        grid_widget.handle(move |w, ev| match ev {
            Event::Focus | Event::Unfocus | Event::Enter => true,
            Event::Leave => {
                let mut s = st.borrow_mut();
                if s.hovered_cell.take().is_some() {
                    w.redraw();
                }
                true
            }
            Event::Move => {
                let mut s = st.borrow_mut();
                let hit = s.hit_test_cell(app::event_x(), app::event_y());
                if s.hovered_cell != hit {
                    s.hovered_cell = hit;
                    w.redraw();
                }
                true
            }
            Event::Resize => {
                let mut s = st.borrow_mut();
                s.relayout();
                s.clamp_scroll();
                s.main_win.redraw();
                true
            }
            Event::MouseWheel => {
                let ch = cell_h();
                let delta = match app::event_dy() {
                    app::MouseWheel::Down => ch + GRID_PAD,
                    app::MouseWheel::Up => -(ch + GRID_PAD),
                    _ => 0,
                };
                if delta != 0 {
                    let mut s = st.borrow_mut();
                    s.scroll_y += delta;
                    s.clamp_scroll();
                    w.redraw();
                }
                true
            }
            Event::Push => {
                let _ = w.take_focus();
                let mx = app::event_x();
                let my = app::event_y();

                if mx >= w.x() + w.w() - SCROLLBAR_W - 6 {
                    let mut s = st.borrow_mut();
                    s.dragging_scrollbar = true;
                    s.pending_right_menu = None;
                    s.scroll_to_pointer(my);
                    return true;
                }

                match app::event_mouse_button() {
                    app::MouseButton::Left => {
                        let mut s = st.borrow_mut();
                        s.pending_right_menu = None;
                        if let Some(idx) = s.hit_test_cell(mx, my) {
                            let clicked_name = s.visible_tasks[idx].clone();
                            let now_inst = Instant::now();
                            let is_double = s.last_click.as_ref().is_some_and(|(prev, t)| {
                                *prev == clicked_name
                                    && now_inst.duration_since(*t)
                                        <= Duration::from_millis(DOUBLE_CLICK_MS)
                            });

                            s.selected_task = Some(clicked_name.clone());

                            if is_double {
                                s.last_click = None;
                                let toggle_res =
                                    s.store.borrow_mut().toggle_task(&clicked_name, today_date());
                                if let Err(err) = toggle_res {
                                    drop(s);
                                    show_error(&err);
                                    return true;
                                }
                            } else {
                                s.last_click = Some((clicked_name, now_inst));
                            }

                            s.refresh_labels();
                            w.redraw();
                        }
                    }
                    app::MouseButton::Right => {
                        // Select task on Right-Button Press, then open context menu cleanly
                        // after Right-Button Release exits Win32/OS event dispatch!
                        let mut s = st.borrow_mut();
                        if let Some(idx) = s.hit_test_cell(mx, my) {
                            let clicked_name = s.visible_tasks[idx].clone();
                            let is_hidden = s
                                .store
                                .borrow()
                                .get_task(&clicked_name)
                                .is_some_and(|t| t.hidden);
                            s.selected_task = Some(clicked_name.clone());
                            s.last_click = None;
                            s.pending_right_menu = Some((clicked_name, is_hidden));
                            s.refresh_labels();
                            w.redraw();
                        } else {
                            s.pending_right_menu = None;
                        }
                    }
                    _ => {}
                }
                true
            }
            Event::Drag => {
                let mut s = st.borrow_mut();
                if s.dragging_scrollbar {
                    s.scroll_to_pointer(app::event_y());
                    return true;
                }
                false
            }
            Event::Released => {
                let mx = app::event_x();
                let my = app::event_y();
                let mut s = st.borrow_mut();
                if s.dragging_scrollbar {
                    s.dragging_scrollbar = false;
                    return true;
                }

                if app::event_mouse_button() == app::MouseButton::Right
                    && let Some((task_name, is_hidden)) = s.pending_right_menu.take()
                {
                    let mut pwin = s.main_win.clone();
                    let st_p = Rc::clone(&st);
                    drop(s);

                    app::add_timeout3(0.0, move |_| {
                        if is_popup_open() {
                            return;
                        }
                        let hide_label = if is_hidden { "Unhide" } else { "Hide" };
                        let items = vec![
                            PopupItem::plain("Change Group...").with_divider(),
                            PopupItem::plain(hide_label),
                        ];
                        match show_popup_menu(&mut pwin, mx, my, 152, &items) {
                            Some(0) => {
                                // Open alphabetical group picker right at cursor on next tick
                                let st_g = Rc::clone(&st_p);
                                let t_owned = task_name.clone();
                                let mut pwin2 = pwin.clone();
                                app::add_timeout3(0.0, move |_| {
                                    if is_popup_open() {
                                        return;
                                    }
                                    let (groups, cur_grp) = {
                                        let s = st_g.borrow();
                                        let store = s.store.borrow();
                                        let cur = store
                                            .get_task(&t_owned)
                                            .map(|t| t.group.clone())
                                            .unwrap_or_else(|| DEFAULT_GROUP.to_string());
                                        (store.group_names(), cur)
                                    };
                                    let grp_items: Vec<PopupItem> = groups
                                        .iter()
                                        .map(|g| PopupItem::plain(g).with_checked(*g == cur_grp))
                                        .collect();
                                    if let Some(g_idx) =
                                        show_popup_menu(&mut pwin2, mx, my, 156, &grp_items)
                                        && let Some(chosen_grp) = groups.get(g_idx)
                                    {
                                        let res = st_g
                                            .borrow()
                                            .store
                                            .borrow_mut()
                                            .set_task_group(&t_owned, chosen_grp);
                                        match res {
                                            Ok(_) => {
                                                let mut s = st_g.borrow_mut();
                                                s.refresh_visible_tasks();
                                                s.refresh_labels();
                                                if let Some(vh) = s.views_window.as_mut() {
                                                    vh.refresh();
                                                }
                                            }
                                            Err(err) => show_error(&err),
                                        }
                                    }
                                });
                            }
                            Some(1) => {
                                let mut s = st_p.borrow_mut();
                                let changed = s
                                    .store
                                    .borrow_mut()
                                    .set_task_hidden(Some(&task_name), !is_hidden);
                                if changed {
                                    s.selected_task = None;
                                    s.last_click = None;
                                    s.refresh_visible_tasks();
                                    s.refresh_labels();
                                    if let Some(vh) = s.views_window.as_mut() {
                                        vh.refresh();
                                    }
                                }
                            }
                            _ => {}
                        }
                    });
                    return true;
                }
                false
            }
            Event::KeyDown => {
                if app::event_key() == Key::Delete {
                    st.borrow_mut().handle_delete_selected();
                    return true;
                }
                false
            }
            _ => false,
        });
    }

    // Global Ctrl+<key> shortcuts on the main window
    {
        let st = Rc::clone(&state);
        wind.handle(move |_, ev| {
            if matches!(ev, Event::Shortcut | Event::KeyDown)
                && app::event_state().contains(Shortcut::Ctrl)
                && let Some(ch) = app::event_key().to_char()
            {
                match ch.to_ascii_lowercase() {
                    'n' => {
                        open_add_task_dialog(&st);
                        return true;
                    }
                    'g' => {
                        open_add_group_dialog(&st);
                        return true;
                    }
                    '1' => {
                        open_views(&st, ViewTab::Today);
                        return true;
                    }
                    '2' => {
                        open_views(&st, ViewTab::Yesterday);
                        return true;
                    }
                    '3' => {
                        open_views(&st, ViewTab::ThisWeek);
                        return true;
                    }
                    '4' => {
                        open_views(&st, ViewTab::LastWeek);
                        return true;
                    }
                    'l' => {
                        open_views(&st, ViewTab::Global);
                        return true;
                    }
                    ',' => {
                        open_settings_dialog(&st);
                        return true;
                    }
                    '+' | '=' => {
                        let next = (ui_font_size() + 1).min(MAX_FONT_SIZE);
                        st.borrow_mut().apply_font_size(next);
                        return true;
                    }
                    '-' => {
                        let prev = (ui_font_size() - 1).max(MIN_FONT_SIZE);
                        st.borrow_mut().apply_font_size(prev);
                        return true;
                    }
                    _ => {}
                }
            }
            false
        });
    }

    // Flush dirty entries, save window size & position, and close child windows on close
    {
        let st = Rc::clone(&state);
        wind.set_callback(move |w| {
            if app::event() == Event::Close {
                let mut s = st.borrow_mut();
                s.persist_on_exit();
                if let Some(mut dlg_w) = s.dialog_window.take() {
                    dlg_w.hide();
                }
                if let Some(mut vw) = s.views_window.take() {
                    vw.hide();
                }
                drop(s);
                w.hide();
            }
        });
    }

    // 1-second timer tick (pure RAM update — zero disk I/O!)
    {
        let st = Rc::clone(&state);
        app::add_timeout3(1.0, move |handle| {
            st.borrow_mut().handle_tick();
            app::repeat_timeout3(1.0, handle);
        });
    }

    // Lazy 60-second checkpoint (writes to SQLite ONLY if dirty_entries is non-empty!)
    {
        let store_c = Rc::clone(&store_rc);
        app::add_timeout3(FLUSH_INTERVAL_SECS, move |handle| {
            let _ = store_c.borrow_mut().flush_if_dirty();
            app::repeat_timeout3(FLUSH_INTERVAL_SECS, handle);
        });
    }

    wind.show();
    let _ = app.run();
    state.borrow_mut().persist_on_exit();
}
