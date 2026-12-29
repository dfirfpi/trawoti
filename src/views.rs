use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use fltk::{
    app,
    button::Button,
    draw,
    enums::{Align, CallbackTrigger, Event, Font, FrameType, Key},
    frame::Frame,
    group::Flex,
    input::Input,
    prelude::*,
    widget::Widget,
    window::Window,
};

use crate::date::{
    MONTHS, SimpleDate, WEEKDAYS_MON0, format_decimal_hours, format_hm_cell, format_time,
    parse_manual_duration, today_date, week_dates, weeks_in_month,
};
use crate::model::{EditOp, GlobalFilter, LedgerRow, TaskStore, cmp_alpha};
use crate::widgets::{
    BTN_BG, BTN_BORDER, BTN_HOVER_BG, CARD_RADIUS, CELL_BG, CELL_BORDER, CELL_HOVER_BG,
    CELL_HOVER_BORDER, CELL_SELECTED_BG, CELL_SELECTED_BORDER, DropdownPill, FG_COLOR, FOOTER_BG,
    GRID_BG, MUTED_FG, PRIMARY_BTN_BG, PRIMARY_BTN_BORDER, PopupItem, SCROLL_THUMB, SCROLL_TRACK,
    WIN_BG, is_popup_open, make_dark_button, make_primary_button, show_error, show_popup_menu,
    style_input, style_label, ui_font_size,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewTab {
    Today,
    Yesterday,
    ThisWeek,
    LastWeek,
    Global,
}

impl ViewTab {
    const ALL: [Self; 5] = [
        Self::Today,
        Self::Yesterday,
        Self::ThisWeek,
        Self::LastWeek,
        Self::Global,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::ThisWeek => "This Week",
            Self::LastWeek => "Last Week",
            Self::Global => "Global",
        }
    }

    fn is_editable(self) -> bool {
        !matches!(self, Self::Global)
    }
}

pub struct ViewsHandle {
    win: Window,
    state: Rc<RefCell<ViewsState>>,
}

impl ViewsHandle {
    pub fn hide(&mut self) {
        self.win.hide();
    }

    pub fn refresh(&mut self) {
        if self.win.shown() {
            self.state.borrow_mut().refresh_data();
        }
    }
}

#[derive(Debug, Clone)]
enum GlobalLine {
    DayTotal {
        date: SimpleDate,
        total_secs: u64,
        task_count: usize,
    },
    Entry {
        group: String,
        task: String,
        seconds: u64,
    },
}

const SCROLL_W: i32 = 8;

fn row_h() -> i32 {
    (ui_font_size() + 18).max(28)
}

fn header_h() -> i32 {
    (ui_font_size() + 16).max(26)
}

fn footer_row_h() -> i32 {
    (ui_font_size() + 22).max(32)
}

fn tab_pill_w() -> i32 {
    (ui_font_size() * 6 + 26).max(94)
}

struct ViewsState {
    store: Rc<RefCell<TaskStore>>,
    on_change: Rc<dyn Fn()>,
    tab: ViewTab,

    // Global filter state
    flt_year: i32,
    flt_month: Option<u8>,
    flt_week: Option<(SimpleDate, SimpleDate)>,
    flt_group: Option<String>,
    flt_task: Option<String>,

    // Summary bar text for editable tabs (drawn cleanly inside `info_bar`)
    info_period: String,
    info_total: String,
    info_hint: String,

    // Cached renderable data for hit-testing & scrolling
    day_date: SimpleDate,
    day_total_secs: u64,
    day_rows: Vec<(String, String, u64)>, // (group, task, secs) for Today / Yesterday
    week_days: [SimpleDate; 7],
    week_rows: Vec<(String, String, [u64; 7], u64)>, // (group, task, mon..sun, row_total)
    global_rows: Vec<LedgerRow>,
    global_lines: Vec<GlobalLine>,

    scroll_y: i32,
    dragging_scroll: bool,
    hovered_hit: Option<(usize, usize)>,
    pressed_hit: Option<(usize, usize)>,

    win: Window,
    tab_bar: Widget,
    add_entry_btn: Button,
    info_bar: Widget,
    year_pill: DropdownPill,
    month_pill: DropdownPill,
    week_pill: DropdownPill,
    group_pill: DropdownPill,
    task_pill: DropdownPill,
    canvas: Widget,
}

impl ViewsState {
    /// Deterministic pixel-accurate layout scaled dynamically to `ui_font_size()`.
    fn relayout(&mut self) {
        const M: i32 = 10;
        const GAP: i32 = 8;
        let fs = ui_font_size();
        let top_h = (fs + 20).max(30);
        let sub_h = (fs + 18).max(28);

        let w = self.win.w();
        let h = self.win.h();
        let inner_w = (w - M * 2).max(200);

        let y1 = M;
        let y2 = y1 + top_h + GAP;
        let y3 = y2 + sub_h + GAP;
        let h3 = (h - y3 - M).max(100);

        if self.tab.is_editable() {
            let btn_w = (fs * 7 + 34).max(112);
            self.tab_bar
                .resize(M, y1, (inner_w - btn_w - GAP).max(120), top_h);
            self.add_entry_btn
                .resize(M + inner_w - btn_w, y1, btn_w, top_h);
            self.add_entry_btn.show();

            self.info_bar.resize(M, y2, inner_w, sub_h);
            self.info_bar.show();

            self.year_pill.widget.hide();
            self.month_pill.widget.hide();
            self.week_pill.widget.hide();
            self.group_pill.widget.hide();
            self.task_pill.widget.hide();
        } else {
            self.tab_bar.resize(M, y1, inner_w, top_h);
            self.add_entry_btn.hide();

            self.info_bar.hide();

            let fg = 6;
            let yw = (fs * 5 + 28).max(84);
            let mw = (fs * 7 + 36).max(116);
            let ww = (fs * 9 + 46).max(154);
            let rem = (inner_w - yw - mw - ww - fg * 4).max(140);
            let gw = rem / 2;
            let tw = rem - gw;

            let mut px = M;
            self.year_pill.widget.resize(px, y2, yw, sub_h);
            px += yw + fg;
            self.month_pill.widget.resize(px, y2, mw, sub_h);
            px += mw + fg;
            self.week_pill.widget.resize(px, y2, ww, sub_h);
            px += ww + fg;
            self.group_pill.widget.resize(px, y2, gw, sub_h);
            px += gw + fg;
            self.task_pill.widget.resize(px, y2, tw, sub_h);

            self.year_pill.widget.show();
            self.month_pill.widget.show();
            self.week_pill.widget.show();
            self.group_pill.widget.show();
            self.task_pill.widget.show();
        }

        self.canvas.resize(M, y3, inner_w, h3);
    }

    fn refresh_data(&mut self) {
        let today = today_date();
        self.hovered_hit = None;
        self.pressed_hit = None;
        self.relayout();

        match self.tab {
            ViewTab::Today | ViewTab::Yesterday => {
                let target_date = if self.tab == ViewTab::Today {
                    today
                } else {
                    today.add_days(-1)
                };
                let store = self.store.borrow();
                let map = store.entries_in_range(target_date, target_date);
                let mut rows = Vec::new();
                let mut total = 0u64;
                for ((_, task_name), secs) in map {
                    let grp = store
                        .get_task(&task_name)
                        .map(|t| t.group.clone())
                        .unwrap_or_else(|| "default".to_string());
                    total = total.saturating_add(secs);
                    rows.push((grp, task_name, secs));
                }
                rows.sort_by(|a, b| cmp_alpha(&a.0, &b.0).then_with(|| cmp_alpha(&a.1, &b.1)));
                drop(store);

                self.day_date = target_date;
                self.day_total_secs = total;
                self.day_rows = rows;

                self.info_period = target_date.format_display();
                self.info_total = format!(
                    "Day Total: {}  ({})",
                    format_time(total),
                    format_decimal_hours(total)
                );
                self.info_hint = "Click a row to Round / Edit".to_string();
            }
            ViewTab::ThisWeek | ViewTab::LastWeek => {
                let mon = if self.tab == ViewTab::ThisWeek {
                    today.monday_of_week()
                } else {
                    today.monday_of_week().add_days(-7)
                };
                let days = week_dates(mon);
                let sun = days[6];
                self.week_days = days;

                let store = self.store.borrow();
                let range_map = store.entries_in_range(mon, sun);

                let mut task_set = BTreeSet::new();
                for ((_, tname), &secs) in &range_map {
                    if secs > 0 {
                        task_set.insert(tname.clone());
                    }
                }

                let mut wrows = Vec::new();
                let mut grand_total = 0u64;
                for tname in task_set {
                    let grp = store
                        .get_task(&tname)
                        .map(|t| t.group.clone())
                        .unwrap_or_else(|| "default".to_string());
                    let mut daily = [0u64; 7];
                    let mut rtot = 0u64;
                    for (di, &d) in days.iter().enumerate() {
                        let s = range_map
                            .get(&(d, tname.clone()))
                            .copied()
                            .unwrap_or(0);
                        daily[di] = s;
                        rtot = rtot.saturating_add(s);
                    }
                    grand_total = grand_total.saturating_add(rtot);
                    wrows.push((grp, tname, daily, rtot));
                }
                wrows.sort_by(|a, b| cmp_alpha(&a.0, &b.0).then_with(|| cmp_alpha(&a.1, &b.1)));
                drop(store);

                self.week_rows = wrows;
                self.info_period = format!("{} — {}", mon.format_short(), sun.format_display());
                self.info_total = format!(
                    "Week Total: {}  ({})",
                    format_time(grand_total),
                    format_decimal_hours(grand_total)
                );
                self.info_hint = "Click any cell to Round / Edit".to_string();
            }
            ViewTab::Global => {
                self.sync_global_pills();
                let filter = GlobalFilter {
                    year: self.flt_year,
                    month: self.flt_month,
                    week_range: self.flt_week,
                    group: self.flt_group.clone(),
                    task: self.flt_task.clone(),
                };
                self.global_rows = self.store.borrow().query_global(&filter);

                let mut lines = Vec::new();
                let mut idx = 0;
                while idx < self.global_rows.len() {
                    let cur_date = self.global_rows[idx].date;
                    let mut end = idx;
                    let mut day_sum = 0u64;
                    while end < self.global_rows.len() && self.global_rows[end].date == cur_date {
                        day_sum = day_sum.saturating_add(self.global_rows[end].seconds);
                        end += 1;
                    }
                    lines.push(GlobalLine::DayTotal {
                        date: cur_date,
                        total_secs: day_sum,
                        task_count: end - idx,
                    });
                    for r in &self.global_rows[idx..end] {
                        lines.push(GlobalLine::Entry {
                            group: r.group.clone(),
                            task: r.task.clone(),
                            seconds: r.seconds,
                        });
                    }
                    idx = end;
                }
                self.global_lines = lines;
            }
        }

        self.clamp_scroll();
        self.tab_bar.redraw();
        self.info_bar.redraw();
        self.canvas.redraw();
        self.win.redraw();
    }

    fn sync_global_pills(&mut self) {
        self.year_pill.set_text(&self.flt_year.to_string(), false);
        let mon_lbl = match self.flt_month {
            Some(m) => MONTHS[(m.saturating_sub(1) as usize).min(11)].to_string(),
            None => "All Months".to_string(),
        };
        self.month_pill.set_text(&mon_lbl, false);

        let wk_lbl = match self.flt_week {
            Some((s, e)) => format!("{:02}/{:02}..{:02}/{:02}", s.day, s.month, e.day, e.month),
            None => "All Weeks".to_string(),
        };
        self.week_pill.set_text(&wk_lbl, false);

        let grp_lbl = self
            .flt_group
            .clone()
            .unwrap_or_else(|| "All Groups".to_string());
        self.group_pill.set_text(&grp_lbl, false);

        let tsk_lbl = self
            .flt_task
            .clone()
            .unwrap_or_else(|| "All Tasks".to_string());
        self.task_pill.set_text(&tsk_lbl, false);
    }

    fn content_height(&self) -> i32 {
        let count = match self.tab {
            ViewTab::Today | ViewTab::Yesterday => self.day_rows.len(),
            ViewTab::ThisWeek | ViewTab::LastWeek => self.week_rows.len(),
            ViewTab::Global => self.global_lines.len(),
        } as i32;
        count * row_h() + 8
    }

    fn viewport_rows_height(&self) -> i32 {
        (self.canvas.h() - header_h() - footer_row_h() - 4).max(20)
    }

    fn max_scroll(&self) -> i32 {
        (self.content_height() - self.viewport_rows_height()).max(0)
    }

    fn clamp_scroll(&mut self) {
        self.scroll_y = self.scroll_y.clamp(0, self.max_scroll());
    }

    fn scroll_to_pointer(&mut self, my: i32) {
        let sy = self.canvas.y() + header_h() + 6;
        let sh = (self.viewport_rows_height() - 8).max(1);
        let max_s = self.max_scroll();
        if max_s <= 0 {
            self.scroll_y = 0;
            return;
        }
        let ratio = ((my - sy) as f64 / sh as f64).clamp(0.0, 1.0);
        self.scroll_y = (ratio * max_s as f64).round() as i32;
    }

    fn draw_info_bar(&self) {
        let x = self.info_bar.x();
        let y = self.info_bar.y();
        let w = self.info_bar.w();
        let h = self.info_bar.h();
        if w <= 2 || h <= 2 {
            return;
        }
        let fs = ui_font_size();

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

        let period_w = (fs * 16 + 44).min((w - 24).max(40));
        draw::set_font(Font::HelveticaBold, fs);
        draw::set_draw_color(FG_COLOR);
        draw::draw_text2(
            &self.info_period,
            x + 12,
            y,
            period_w,
            h,
            Align::Left | Align::Inside,
        );

        let tot_x = x + 12 + period_w + 8;
        let hint_w = fs * 15 + 24;
        let show_hint = w > period_w + hint_w + 240;
        let tot_w = if show_hint {
            (w - period_w - hint_w - 36).max(120)
        } else {
            (w - period_w - 28).max(120)
        };
        draw::set_font(Font::CourierBold, fs);
        draw::set_draw_color(CELL_SELECTED_BORDER);
        draw::draw_text2(
            &self.info_total,
            tot_x,
            y,
            tot_w,
            h,
            Align::Left | Align::Inside,
        );

        if show_hint {
            draw::set_font(Font::Helvetica, (fs - 1).max(10));
            draw::set_draw_color(MUTED_FG);
            draw::draw_text2(
                &self.info_hint,
                x + w - hint_w - 12,
                y,
                hint_w,
                h,
                Align::Right | Align::Inside,
            );
        }

        draw::pop_clip();
    }

    fn draw_canvas(&self) {
        let x = self.canvas.x();
        let y = self.canvas.y();
        let w = self.canvas.w();
        let h = self.canvas.h();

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

        match self.tab {
            ViewTab::Today | ViewTab::Yesterday => self.draw_day_table(x, y, w, h),
            ViewTab::ThisWeek | ViewTab::LastWeek => self.draw_week_matrix(x, y, w, h),
            ViewTab::Global => self.draw_global_table(x, y, w, h),
        }

        draw::pop_clip();
    }

    fn day_col_widths(inner_w: i32, fs: i32) -> (i32, i32, i32, i32, i32) {
        let grp_w = (fs * 8 + 36).max(116);
        let dur_w = (fs * 8 + 44).max(122);
        let dec_w = (fs * 6 + 24).max(84);
        let act_w = (fs * 5 + 22).max(74);
        let task_w = (inner_w - grp_w - dur_w - dec_w - act_w).max(80);
        (grp_w, task_w, dur_w, dec_w, act_w)
    }

    fn draw_day_table(&self, x: i32, y: i32, w: i32, h: i32) {
        let fs = ui_font_size();
        let sub_fs = (fs - 1).max(10);
        let rh = row_h();
        let hh = header_h();
        let fh = footer_row_h();
        let inner_w = w - SCROLL_W - 10;
        let (grp_w, task_w, dur_w, dec_w, act_w) = Self::day_col_widths(inner_w, fs);

        // Table header
        draw::draw_rect_fill(x + 2, y + 2, w - 4, hh, FOOTER_BG);
        draw::set_draw_color(CELL_BORDER);
        draw::draw_line(x + 2, y + hh + 1, x + w - 3, y + hh + 1);

        draw::set_font(Font::HelveticaBold, sub_fs);
        draw::set_draw_color(MUTED_FG);
        let mut cx = x + 10;
        draw::draw_text2("Group", cx, y + 2, grp_w, hh, Align::Left | Align::Inside);
        cx += grp_w;
        draw::draw_text2("Task", cx, y + 2, task_w, hh, Align::Left | Align::Inside);
        cx += task_w;
        draw::draw_text2("Duration", cx, y + 2, dur_w, hh, Align::Left | Align::Inside);
        cx += dur_w;
        draw::draw_text2("Hours", cx, y + 2, dec_w, hh, Align::Left | Align::Inside);
        cx += dec_w;
        draw::draw_text2("Edit", cx, y + 2, act_w, hh, Align::Center | Align::Inside);

        let body_y = y + hh + 2;
        let body_h = (h - hh - fh - 4).max(10);
        draw::push_clip(x + 2, body_y, w - 4, body_h);

        if self.day_rows.is_empty() {
            draw::set_font(Font::HelveticaItalic, fs);
            draw::set_draw_color(MUTED_FG);
            draw::draw_text2(
                "No entries recorded for this day. Click '+ Add Entry' to log time.",
                x + 12,
                body_y + 24,
                w - 24,
                28,
                Align::Center | Align::Inside,
            );
        }

        for (ri, (grp, tname, secs)) in self.day_rows.iter().enumerate() {
            let ry = body_y + 4 + (ri as i32) * rh - self.scroll_y;
            if ry + rh < body_y || ry > body_y + body_h {
                continue;
            }
            let is_hov = self.hovered_hit == Some((ri, 0));
            if is_hov {
                draw::draw_rbox(x + 5, ry, inner_w, rh - 2, 4, true, CELL_HOVER_BG);
            }

            let mut rx = x + 10;
            draw::set_font(Font::Helvetica, sub_fs);
            draw::set_draw_color(MUTED_FG);
            draw::draw_text2(grp, rx, ry, grp_w - 6, rh - 2, Align::Left | Align::Inside);
            rx += grp_w;

            draw::set_font(Font::HelveticaBold, fs);
            draw::set_draw_color(FG_COLOR);
            draw::draw_text2(tname, rx, ry, task_w - 6, rh - 2, Align::Left | Align::Inside);
            rx += task_w;

            draw::set_font(Font::CourierBold, fs);
            draw::draw_text2(
                &format_time(*secs),
                rx,
                ry,
                dur_w - 6,
                rh - 2,
                Align::Left | Align::Inside,
            );
            rx += dur_w;

            draw::set_font(Font::Courier, fs);
            draw::set_draw_color(MUTED_FG);
            draw::draw_text2(
                &format_decimal_hours(*secs),
                rx,
                ry,
                dec_w - 6,
                rh - 2,
                Align::Left | Align::Inside,
            );
            rx += dec_w;

            draw::draw_rbox(
                rx + 6,
                ry + 4,
                act_w - 14,
                rh - 10,
                4,
                true,
                if is_hov { CELL_SELECTED_BG } else { CELL_BG },
            );
            draw::draw_rbox(
                rx + 6,
                ry + 4,
                act_w - 14,
                rh - 10,
                4,
                false,
                if is_hov {
                    CELL_SELECTED_BORDER
                } else {
                    CELL_BORDER
                },
            );
            draw::set_font(Font::Helvetica, sub_fs);
            draw::set_draw_color(FG_COLOR);
            draw::draw_text2(
                "Edit",
                rx + 6,
                ry + 4,
                act_w - 14,
                rh - 10,
                Align::Center | Align::Inside,
            );
        }

        self.draw_scrollbar(x + w - SCROLL_W - 4, body_y + 4, body_h - 8);
        draw::pop_clip();

        // Pinned Day Total footer row
        let fy = y + h - fh;
        draw::draw_rect_fill(x + 2, fy, w - 4, fh - 2, FOOTER_BG);
        draw::set_draw_color(CELL_BORDER);
        draw::draw_line(x + 2, fy, x + w - 3, fy);

        let task_word = if self.day_rows.len() == 1 {
            "task"
        } else {
            "tasks"
        };
        let label_str = format!(
            "Day Total  —  {}  ({} {})",
            self.day_date.format_display(),
            self.day_rows.len(),
            task_word
        );

        draw::set_font(Font::HelveticaBold, fs);
        draw::set_draw_color(FG_COLOR);
        draw::draw_text2(
            &label_str,
            x + 10,
            fy,
            grp_w + task_w - 8,
            fh - 2,
            Align::Left | Align::Inside,
        );

        let dur_x = x + 10 + grp_w + task_w;
        draw::set_font(Font::CourierBold, fs);
        draw::set_draw_color(CELL_SELECTED_BORDER);
        draw::draw_text2(
            &format_time(self.day_total_secs),
            dur_x,
            fy,
            dur_w - 6,
            fh - 2,
            Align::Left | Align::Inside,
        );

        let dec_x = dur_x + dur_w;
        draw::draw_text2(
            &format_decimal_hours(self.day_total_secs),
            dec_x,
            fy,
            dec_w - 6,
            fh - 2,
            Align::Left | Align::Inside,
        );
    }

    fn week_col_widths(inner_w: i32, fs: i32) -> (i32, i32, i32) {
        let tot_w = (fs * 5 + 22).max(74);
        let task_col_w = (fs * 11 + 48).max(168);
        let day_w = ((inner_w - task_col_w - tot_w) / 7).max(48);
        (task_col_w, day_w, tot_w)
    }

    fn draw_week_matrix(&self, x: i32, y: i32, w: i32, h: i32) {
        let fs = ui_font_size();
        let sub_fs = (fs - 1).max(10);
        let rh = row_h();
        let hh = header_h();
        let fh = footer_row_h();
        let inner_w = w - SCROLL_W - 10;
        let (task_col_w, day_w, tot_w) = Self::week_col_widths(inner_w, fs);

        // Header
        draw::draw_rect_fill(x + 2, y + 2, w - 4, hh, FOOTER_BG);
        draw::set_draw_color(CELL_BORDER);
        draw::draw_line(x + 2, y + hh + 1, x + w - 3, y + hh + 1);

        draw::set_font(Font::HelveticaBold, sub_fs);
        draw::set_draw_color(MUTED_FG);
        draw::draw_text2(
            "[Group] Task",
            x + 10,
            y + 2,
            task_col_w - 6,
            hh,
            Align::Left | Align::Inside,
        );

        for di in 0..7 {
            let dx = x + 6 + task_col_w + (di as i32) * day_w;
            let hdr_lbl = format!("{} {:02}", WEEKDAYS_MON0[di], self.week_days[di].day);
            draw::draw_text2(
                &hdr_lbl,
                dx,
                y + 2,
                day_w,
                hh,
                Align::Center | Align::Inside,
            );
        }
        let tot_x = x + 6 + task_col_w + 7 * day_w;
        draw::draw_text2("Total", tot_x, y + 2, tot_w, hh, Align::Right | Align::Inside);

        let body_y = y + hh + 2;
        let body_h = (h - hh - fh - 4).max(10);

        draw::push_clip(x + 2, body_y, w - 4, body_h);

        if self.week_rows.is_empty() {
            draw::set_font(Font::HelveticaItalic, fs);
            draw::set_draw_color(MUTED_FG);
            draw::draw_text2(
                "No entries recorded for this week. Click '+ Add Entry' to log time.",
                x + 12,
                body_y + 24,
                w - 24,
                28,
                Align::Center | Align::Inside,
            );
        }

        let mut col_totals = [0u64; 7];
        let mut grand_total = 0u64;

        for (ri, (grp, tname, daily, rtot)) in self.week_rows.iter().enumerate() {
            for di in 0..7 {
                col_totals[di] = col_totals[di].saturating_add(daily[di]);
            }
            grand_total = grand_total.saturating_add(*rtot);

            let ry = body_y + 4 + (ri as i32) * rh - self.scroll_y;
            if ry + rh < body_y || ry > body_y + body_h {
                continue;
            }

            let combined = format!("[{grp}] {tname}");
            draw::set_font(Font::HelveticaBold, sub_fs);
            draw::set_draw_color(FG_COLOR);
            draw::draw_text2(
                &combined,
                x + 10,
                ry,
                task_col_w - 8,
                rh - 2,
                Align::Left | Align::Inside,
            );

            for (di, &secs) in daily.iter().enumerate() {
                let cx = x + 6 + task_col_w + (di as i32) * day_w + 2;
                let cw = day_w - 4;
                let ch = rh - 4;
                let is_hov = self.hovered_hit == Some((ri, di));

                let (bg, border) = if is_hov {
                    (CELL_SELECTED_BG, CELL_SELECTED_BORDER)
                } else if secs > 0 {
                    (CELL_BG, CELL_HOVER_BORDER)
                } else {
                    (GRID_BG, CELL_BORDER)
                };

                draw::draw_rbox(cx, ry + 1, cw, ch, 4, true, bg);
                draw::draw_rbox(cx, ry + 1, cw, ch, 4, false, border);

                draw::set_font(
                    if secs > 0 {
                        Font::CourierBold
                    } else {
                        Font::Courier
                    },
                    sub_fs,
                );
                draw::set_draw_color(if secs > 0 || is_hov {
                    FG_COLOR
                } else {
                    MUTED_FG
                });
                draw::draw_text2(
                    &format_hm_cell(secs),
                    cx,
                    ry + 1,
                    cw,
                    ch,
                    Align::Center | Align::Inside,
                );
            }

            draw::set_font(Font::CourierBold, sub_fs);
            draw::set_draw_color(if *rtot > 0 { FG_COLOR } else { MUTED_FG });
            draw::draw_text2(
                &format_hm_cell(*rtot),
                tot_x,
                ry,
                tot_w - 4,
                rh - 2,
                Align::Right | Align::Inside,
            );
        }

        self.draw_scrollbar(x + w - SCROLL_W - 4, body_y + 4, body_h - 8);
        draw::pop_clip();

        // Pinned Daily Totals footer row
        let fy = y + h - fh;
        draw::draw_rect_fill(x + 2, fy, w - 4, fh - 2, FOOTER_BG);
        draw::set_draw_color(CELL_BORDER);
        draw::draw_line(x + 2, fy, x + w - 3, fy);

        draw::set_font(Font::HelveticaBold, fs);
        draw::set_draw_color(FG_COLOR);
        draw::draw_text2(
            "Daily Totals",
            x + 10,
            fy,
            task_col_w - 8,
            fh - 2,
            Align::Left | Align::Inside,
        );

        draw::set_font(Font::CourierBold, sub_fs);
        for (di, &ctot) in col_totals.iter().enumerate() {
            let cx = x + 6 + task_col_w + (di as i32) * day_w;
            draw::set_draw_color(if ctot > 0 {
                CELL_SELECTED_BORDER
            } else {
                MUTED_FG
            });
            draw::draw_text2(
                &format_hm_cell(ctot),
                cx,
                fy,
                day_w,
                fh - 2,
                Align::Center | Align::Inside,
            );
        }

        draw::set_font(Font::CourierBold, fs);
        draw::set_draw_color(CELL_SELECTED_BORDER);
        draw::draw_text2(
            &format_hm_cell(grand_total),
            tot_x,
            fy,
            tot_w - 4,
            fh - 2,
            Align::Right | Align::Inside,
        );
    }

    fn draw_global_table(&self, x: i32, y: i32, w: i32, h: i32) {
        let fs = ui_font_size();
        let sub_fs = (fs - 1).max(10);
        let rh = row_h();
        let hh = header_h();
        let fh = footer_row_h();
        let inner_w = w - SCROLL_W - 10;
        let date_w = (fs * 9 + 46).max(146);
        let grp_w = (fs * 8 + 34).max(122);
        let dur_w = (fs * 8 + 44).max(126);
        let dec_w = (fs * 6 + 24).max(86);
        let task_w = (inner_w - date_w - grp_w - dur_w - dec_w).max(90);

        // Header
        draw::draw_rect_fill(x + 2, y + 2, w - 4, hh, FOOTER_BG);
        draw::set_draw_color(CELL_BORDER);
        draw::draw_line(x + 2, y + hh + 1, x + w - 3, y + hh + 1);

        draw::set_font(Font::HelveticaBold, sub_fs);
        draw::set_draw_color(MUTED_FG);
        let mut cx = x + 10;
        draw::draw_text2("Date", cx, y + 2, date_w, hh, Align::Left | Align::Inside);
        cx += date_w;
        draw::draw_text2("Group", cx, y + 2, grp_w, hh, Align::Left | Align::Inside);
        cx += grp_w;
        draw::draw_text2("Task", cx, y + 2, task_w, hh, Align::Left | Align::Inside);
        cx += task_w;
        draw::draw_text2("Duration", cx, y + 2, dur_w, hh, Align::Left | Align::Inside);
        cx += dur_w;
        draw::draw_text2("Hours", cx, y + 2, dec_w, hh, Align::Right | Align::Inside);

        let body_y = y + hh + 2;
        let body_h = (h - hh - fh - 4).max(10);

        draw::push_clip(x + 2, body_y, w - 4, body_h);

        let mut total_secs = 0u64;
        let mut distinct_days = 0usize;
        for line in &self.global_lines {
            if let GlobalLine::DayTotal { total_secs: ds, .. } = line {
                total_secs = total_secs.saturating_add(*ds);
                distinct_days += 1;
            }
        }

        if self.global_lines.is_empty() {
            draw::set_font(Font::HelveticaItalic, fs);
            draw::set_draw_color(MUTED_FG);
            draw::draw_text2(
                "No time entries match the selected filters.",
                x + 12,
                body_y + 24,
                w - 24,
                28,
                Align::Center | Align::Inside,
            );
        }

        for (ri, line) in self.global_lines.iter().enumerate() {
            let ry = body_y + 4 + (ri as i32) * rh - self.scroll_y;
            if ry + rh < body_y || ry > body_y + body_h {
                continue;
            }

            match line {
                GlobalLine::DayTotal {
                    date,
                    total_secs: day_tot,
                    task_count,
                } => {
                    draw::draw_rbox(x + 5, ry + 1, inner_w, rh - 3, 4, true, CELL_BG);
                    draw::draw_rbox(x + 5, ry + 1, inner_w, rh - 3, 4, false, CELL_BORDER);

                    let mut rx = x + 10;
                    draw::set_font(Font::HelveticaBold, fs);
                    draw::set_draw_color(FG_COLOR);
                    draw::draw_text2(
                        &date.format_display(),
                        rx,
                        ry,
                        date_w - 6,
                        rh - 2,
                        Align::Left | Align::Inside,
                    );
                    rx += date_w;

                    let t_word = if *task_count == 1 { "task" } else { "tasks" };
                    let sum_lbl = format!("Day Total  ({task_count} {t_word})");
                    draw::set_font(Font::HelveticaBold, sub_fs);
                    draw::set_draw_color(CELL_SELECTED_BORDER);
                    draw::draw_text2(
                        &sum_lbl,
                        rx,
                        ry,
                        grp_w + task_w - 8,
                        rh - 2,
                        Align::Left | Align::Inside,
                    );
                    rx += grp_w + task_w;

                    draw::set_font(Font::CourierBold, fs);
                    draw::set_draw_color(CELL_SELECTED_BORDER);
                    draw::draw_text2(
                        &format_time(*day_tot),
                        rx,
                        ry,
                        dur_w - 6,
                        rh - 2,
                        Align::Left | Align::Inside,
                    );
                    rx += dur_w;

                    draw::draw_text2(
                        &format_decimal_hours(*day_tot),
                        rx,
                        ry,
                        dec_w - 6,
                        rh - 2,
                        Align::Right | Align::Inside,
                    );
                }
                GlobalLine::Entry {
                    group,
                    task,
                    seconds,
                } => {
                    let mut rx = x + 10;
                    draw::set_font(Font::Helvetica, sub_fs);
                    draw::set_draw_color(MUTED_FG);
                    draw::draw_text2("   •", rx, ry, date_w - 6, rh - 2, Align::Left | Align::Inside);
                    rx += date_w;

                    draw::draw_text2(group, rx, ry, grp_w - 6, rh - 2, Align::Left | Align::Inside);
                    rx += grp_w;

                    draw::set_font(Font::HelveticaBold, fs);
                    draw::set_draw_color(FG_COLOR);
                    draw::draw_text2(task, rx, ry, task_w - 6, rh - 2, Align::Left | Align::Inside);
                    rx += task_w;

                    draw::set_font(Font::Courier, fs);
                    draw::draw_text2(
                        &format_time(*seconds),
                        rx,
                        ry,
                        dur_w - 6,
                        rh - 2,
                        Align::Left | Align::Inside,
                    );
                    rx += dur_w;

                    draw::set_draw_color(MUTED_FG);
                    draw::draw_text2(
                        &format_decimal_hours(*seconds),
                        rx,
                        ry,
                        dec_w - 6,
                        rh - 2,
                        Align::Right | Align::Inside,
                    );
                }
            }
        }

        self.draw_scrollbar(x + w - SCROLL_W - 4, body_y + 4, body_h - 8);
        draw::pop_clip();

        // Read-only Global summary footer bar
        let fy = y + h - fh;
        draw::draw_rect_fill(x + 2, fy, w - 4, fh - 2, FOOTER_BG);
        draw::set_draw_color(CELL_BORDER);
        draw::draw_line(x + 2, fy, x + w - 3, fy);

        let sum_text = format!(
            "Entries: {}   |   Days Worked: {}   |   Filtered Total: {}  ({})   (Read-only)",
            self.global_rows.len(),
            distinct_days,
            format_time(total_secs),
            format_decimal_hours(total_secs)
        );
        draw::set_font(Font::HelveticaBold, fs);
        draw::set_draw_color(FG_COLOR);
        draw::draw_text2(
            &sum_text,
            x + 12,
            fy,
            w - 24,
            fh - 2,
            Align::Left | Align::Inside,
        );
    }

    fn draw_scrollbar(&self, sx: i32, sy: i32, sh: i32) {
        let sh = sh.max(10);
        draw::draw_rbox(sx, sy, SCROLL_W, sh, 3, true, SCROLL_TRACK);
        let max_s = self.max_scroll();
        if max_s > 0 {
            let content_h = self.content_height().max(1);
            let vp_h = self.viewport_rows_height();
            let thumb_h = ((vp_h as f64 / content_h as f64) * sh as f64).round() as i32;
            let thumb_h = thumb_h.clamp(22, sh);
            let thumb_y = sy
                + ((self.scroll_y as f64 / max_s as f64) * (sh - thumb_h) as f64).round() as i32;
            draw::draw_rbox(sx, thumb_y, SCROLL_W, thumb_h, 3, true, SCROLL_THUMB);
        }
    }

    fn hit_test(&self, mx: i32, my: i32) -> Option<(usize, usize)> {
        let x = self.canvas.x();
        let y = self.canvas.y();
        let w = self.canvas.w();
        let hh = header_h();
        let rh = row_h();
        let body_y = y + hh + 2;
        let body_h = self.viewport_rows_height();

        if mx < x + 4 || mx >= x + w - SCROLL_W - 6 || my < body_y || my >= body_y + body_h {
            return None;
        }

        let rel_y = my - (body_y + 4) + self.scroll_y;
        if rel_y < 0 {
            return None;
        }
        let ri = (rel_y / rh) as usize;

        match self.tab {
            ViewTab::Today | ViewTab::Yesterday => {
                if ri < self.day_rows.len() {
                    Some((ri, 0))
                } else {
                    None
                }
            }
            ViewTab::ThisWeek | ViewTab::LastWeek => {
                if ri >= self.week_rows.len() {
                    return None;
                }
                let inner_w = w - SCROLL_W - 10;
                let (task_col_w, day_w, _) = Self::week_col_widths(inner_w, ui_font_size());
                let rel_x = mx - (x + 6 + task_col_w);
                if rel_x < 0 {
                    return None;
                }
                let di = (rel_x / day_w) as usize;
                if di < 7 {
                    Some((ri, di))
                } else {
                    None
                }
            }
            ViewTab::Global => None,
        }
    }
}

pub fn build_views_window(
    store: Rc<RefCell<TaskStore>>,
    on_change: Rc<dyn Fn()>,
    initial_tab: ViewTab,
) -> ViewsHandle {
    let win_w = 820;
    let win_h = 520;

    let mut win = Window::default()
        .with_size(win_w, win_h)
        .with_label("trawoti — Views & Timesheet");
    win.set_color(WIN_BG);
    win.make_resizable(true);
    win.size_range(700, 400, 0, 0);

    let mut tab_bar = Widget::default();
    let mut add_entry_btn = make_primary_button("+ Add Entry");
    let mut info_bar = Widget::default();
    info_bar.handle(|_, _| false);

    let mut year_pill = DropdownPill::new("");
    let mut month_pill = DropdownPill::new("All Months");
    let mut week_pill = DropdownPill::new("All Weeks");
    let mut group_pill = DropdownPill::new("All Groups");
    let mut task_pill = DropdownPill::new("All Tasks");

    let mut canvas = Widget::new(10, 88, win_w - 20, win_h - 98, None);
    win.resizable(&canvas);
    win.end();

    let today = today_date();
    let active_year = store.borrow().year;

    let vs = Rc::new(RefCell::new(ViewsState {
        store,
        on_change,
        tab: initial_tab,
        flt_year: active_year,
        flt_month: None,
        flt_week: None,
        flt_group: None,
        flt_task: None,
        info_period: String::new(),
        info_total: String::new(),
        info_hint: String::new(),
        day_date: today,
        day_total_secs: 0,
        day_rows: Vec::new(),
        week_days: week_dates(today.monday_of_week()),
        week_rows: Vec::new(),
        global_rows: Vec::new(),
        global_lines: Vec::new(),
        scroll_y: 0,
        dragging_scroll: false,
        hovered_hit: None,
        pressed_hit: None,
        win: win.clone(),
        tab_bar: tab_bar.clone(),
        add_entry_btn: add_entry_btn.clone(),
        info_bar: info_bar.clone(),
        year_pill: year_pill.clone(),
        month_pill: month_pill.clone(),
        week_pill: week_pill.clone(),
        group_pill: group_pill.clone(),
        task_pill: task_pill.clone(),
        canvas: canvas.clone(),
    }));

    {
        let st = Rc::clone(&vs);
        info_bar.draw(move |_| {
            st.borrow().draw_info_bar();
        });
    }

    // Draw segmented ViewTab pills
    {
        let st = Rc::clone(&vs);
        let hovered_tab: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
        let hov_d = Rc::clone(&hovered_tab);

        tab_bar.draw(move |w| {
            let x = w.x();
            let y = w.y();
            let width = w.w();
            let height = w.h();
            let fs = ui_font_size();
            let tw = tab_pill_w();

            draw::push_clip(x, y, width, height);
            draw::draw_rect_fill(x, y, width, height, WIN_BG);

            let active = st.borrow().tab;
            for (i, &t) in ViewTab::ALL.iter().enumerate() {
                let tx = x + (i as i32) * (tw + 5);
                let is_active = t == active;
                let is_hov = hov_d.get() == Some(i);
                let (bg, border) = if is_active {
                    (PRIMARY_BTN_BG, PRIMARY_BTN_BORDER)
                } else if is_hov {
                    (BTN_HOVER_BG, BTN_BORDER)
                } else {
                    (BTN_BG, CELL_BORDER)
                };
                draw::draw_rbox(tx, y, tw, height - 1, CARD_RADIUS, true, bg);
                draw::draw_rbox(tx, y, tw, height - 1, CARD_RADIUS, false, border);
                draw::set_font(
                    if is_active {
                        Font::HelveticaBold
                    } else {
                        Font::Helvetica
                    },
                    fs,
                );
                draw::set_draw_color(FG_COLOR);
                draw::draw_text2(
                    t.label(),
                    tx,
                    y,
                    tw,
                    height - 1,
                    Align::Center | Align::Inside,
                );
            }
            draw::pop_clip();
        });

        let st_h = Rc::clone(&vs);
        tab_bar.handle(move |w, ev| {
            let tw = tab_pill_w();
            let stride = tw + 5;
            let hit = |mx: i32, my: i32| -> Option<usize> {
                if my < w.y() || my >= w.y() + w.h() || mx < w.x() {
                    return None;
                }
                let rel = mx - w.x();
                let idx = (rel / stride) as usize;
                if idx < ViewTab::ALL.len() && (rel % stride) < tw {
                    Some(idx)
                } else {
                    None
                }
            };
            match ev {
                Event::Enter => true,
                Event::Leave => {
                    if hovered_tab.take().is_some() {
                        w.redraw();
                    }
                    true
                }
                Event::Move => {
                    let h = hit(app::event_x(), app::event_y());
                    if hovered_tab.get() != h {
                        hovered_tab.set(h);
                        w.redraw();
                    }
                    true
                }
                Event::Push if app::event_mouse_button() == app::MouseButton::Left => {
                    if let Some(idx) = hit(app::event_x(), app::event_y()) {
                        let chosen = ViewTab::ALL[idx];
                        let mut s = st_h.borrow_mut();
                        if s.tab != chosen {
                            s.tab = chosen;
                            s.scroll_y = 0;
                            s.refresh_data();
                        }
                    }
                    true
                }
                _ => false,
            }
        });
    }

    {
        let st = Rc::clone(&vs);
        add_entry_btn.set_callback(move |_| {
            open_add_entry_dialog(&st);
        });
    }

    // Global filter pills
    {
        let st = Rc::clone(&vs);
        year_pill.on_click(move |ax, ay, mw| {
            let (mut pwin, years, cur_yr) = {
                let s = st.borrow();
                (s.win.clone(), s.store.borrow().available_years(), s.flt_year)
            };
            let items: Vec<PopupItem> = years
                .iter()
                .map(|&yr| PopupItem::plain(yr.to_string()).with_checked(yr == cur_yr))
                .collect();
            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw, &items)
                && let Some(&yr) = years.get(idx)
            {
                let mut s = st.borrow_mut();
                s.flt_year = yr;
                s.flt_week = None;
                s.scroll_y = 0;
                s.refresh_data();
            }
        });
    }
    {
        let st = Rc::clone(&vs);
        month_pill.on_click(move |ax, ay, mw| {
            let (mut pwin, cur_m) = {
                let s = st.borrow();
                (s.win.clone(), s.flt_month)
            };
            let mut items = vec![
                PopupItem::plain("All Months")
                    .with_checked(cur_m.is_none())
                    .with_divider(),
            ];
            for (i, &mname) in MONTHS.iter().enumerate() {
                let m = (i + 1) as u8;
                items.push(PopupItem::plain(mname).with_checked(cur_m == Some(m)));
            }
            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw, &items) {
                let mut s = st.borrow_mut();
                s.flt_month = if idx == 0 { None } else { Some(idx as u8) };
                s.flt_week = None;
                s.scroll_y = 0;
                s.refresh_data();
            }
        });
    }
    {
        let st = Rc::clone(&vs);
        week_pill.on_click(move |ax, ay, mw| {
            let (mut pwin, yr, cur_m, cur_wk) = {
                let s = st.borrow();
                (s.win.clone(), s.flt_year, s.flt_month, s.flt_week)
            };
            let weeks = match cur_m {
                Some(m) => weeks_in_month(yr, m),
                None => {
                    let mut all = Vec::new();
                    if let Some(jan1) = SimpleDate::new(yr, 1, 1) {
                        let dec31 = SimpleDate::new(yr, 12, 31).unwrap();
                        let mut mon = jan1.monday_of_week();
                        while mon <= dec31 {
                            all.push((mon, mon.add_days(6)));
                            mon = mon.add_days(7);
                        }
                    }
                    all
                }
            };
            let mut items = vec![
                PopupItem::plain("All Weeks")
                    .with_checked(cur_wk.is_none())
                    .with_divider(),
            ];
            for (i, &(ws, we)) in weeks.iter().enumerate() {
                let lbl = format!("W{:02}: {} — {}", i + 1, ws.format_short(), we.format_short());
                items.push(PopupItem::plain(lbl).with_checked(cur_wk == Some((ws, we))));
            }
            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw.max(220), &items) {
                let mut s = st.borrow_mut();
                s.flt_week = if idx == 0 {
                    None
                } else {
                    weeks.get(idx - 1).copied()
                };
                s.scroll_y = 0;
                s.refresh_data();
            }
        });
    }
    {
        let st = Rc::clone(&vs);
        group_pill.on_click(move |ax, ay, mw| {
            let (mut pwin, groups, cur_g) = {
                let s = st.borrow();
                (
                    s.win.clone(),
                    s.store.borrow().group_names(),
                    s.flt_group.clone(),
                )
            };
            let mut items = vec![
                PopupItem::plain("All Groups")
                    .with_checked(cur_g.is_none())
                    .with_divider(),
            ];
            for g in &groups {
                items.push(PopupItem::plain(g).with_checked(cur_g.as_deref() == Some(g.as_str())));
            }
            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw, &items) {
                let mut s = st.borrow_mut();
                let next_grp = if idx == 0 {
                    None
                } else {
                    groups.get(idx - 1).cloned()
                };
                if let (Some(g), Some(cur_t)) = (&next_grp, &s.flt_task) {
                    let belongs = s
                        .store
                        .borrow()
                        .get_task(cur_t)
                        .is_some_and(|t| &t.group == g);
                    if !belongs {
                        s.flt_task = None;
                    }
                }
                s.flt_group = next_grp;
                s.scroll_y = 0;
                s.refresh_data();
            }
        });
    }
    {
        let st = Rc::clone(&vs);
        task_pill.on_click(move |ax, ay, mw| {
            let (mut pwin, pairs, cur_g, cur_t) = {
                let s = st.borrow();
                let grp_ref = s.flt_group.as_deref();
                (
                    s.win.clone(),
                    s.store.borrow().tasks_ordered(grp_ref),
                    s.flt_group.clone(),
                    s.flt_task.clone(),
                )
            };
            let mut items = vec![
                PopupItem::plain("All Tasks")
                    .with_checked(cur_t.is_none())
                    .with_divider(),
            ];
            for (g, t) in &pairs {
                let lbl = if cur_g.is_some() {
                    t.clone()
                } else {
                    format!("[{g}] {t}")
                };
                items.push(
                    PopupItem::plain(lbl).with_checked(cur_t.as_deref() == Some(t.as_str())),
                );
            }
            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw.max(200), &items) {
                let mut s = st.borrow_mut();
                s.flt_task = if idx == 0 {
                    None
                } else {
                    pairs.get(idx - 1).map(|(_, t)| t.clone())
                };
                s.scroll_y = 0;
                s.refresh_data();
            }
        });
    }

    // Canvas draw, resize relayout, scrollbar drag, keyboard scroll & 3-choice edit popup handler
    {
        let st = Rc::clone(&vs);
        canvas.draw(move |_| {
            st.borrow().draw_canvas();
        });
    }
    {
        let st = Rc::clone(&vs);
        canvas.handle(move |w, ev| match ev {
            Event::Enter | Event::Focus | Event::Unfocus => true,
            Event::Leave => {
                let mut s = st.borrow_mut();
                if s.hovered_hit.take().is_some() {
                    w.redraw();
                }
                true
            }
            Event::Resize => {
                let mut s = st.borrow_mut();
                s.relayout();
                s.clamp_scroll();
                s.win.redraw();
                true
            }
            Event::MouseWheel => {
                let rh = row_h();
                let delta = match app::event_dy() {
                    app::MouseWheel::Down => rh * 2,
                    app::MouseWheel::Up => -(rh * 2),
                    _ => 0,
                };
                if delta != 0 {
                    let mut s = st.borrow_mut();
                    s.scroll_y += delta;
                    s.clamp_scroll();
                    s.hovered_hit = s.hit_test(app::event_x(), app::event_y());
                    w.redraw();
                }
                true
            }
            Event::Move => {
                let mut s = st.borrow_mut();
                let hit = s.hit_test(app::event_x(), app::event_y());
                if s.hovered_hit != hit {
                    s.hovered_hit = hit;
                    w.redraw();
                }
                true
            }
            Event::Push => {
                let _ = w.take_focus();
                let mx = app::event_x();
                let my = app::event_y();

                if mx >= w.x() + w.w() - SCROLL_W - 8
                    && my >= w.y() + header_h()
                    && my < w.y() + w.h() - footer_row_h()
                {
                    let mut s = st.borrow_mut();
                    s.dragging_scroll = true;
                    s.pressed_hit = None;
                    s.scroll_to_pointer(my);
                    w.redraw();
                    return true;
                }

                let mut s = st.borrow_mut();
                s.pressed_hit = if s.tab.is_editable() {
                    s.hit_test(mx, my)
                } else {
                    None
                };
                true
            }
            Event::Drag => {
                let mut s = st.borrow_mut();
                if s.dragging_scroll {
                    s.scroll_to_pointer(app::event_y());
                    w.redraw();
                    return true;
                }
                false
            }
            Event::Released => {
                let mx = app::event_x();
                let my = app::event_y();

                let target = {
                    let mut s = st.borrow_mut();
                    if s.dragging_scroll {
                        s.dragging_scroll = false;
                        return true;
                    }
                    let Some((ri, di)) = s.pressed_hit.take() else {
                        return true;
                    };
                    if !s.tab.is_editable() || s.hit_test(mx, my) != Some((ri, di)) {
                        return true;
                    }
                    s.hovered_hit = None;
                    let today = today_date();
                    match s.tab {
                        ViewTab::Today | ViewTab::Yesterday => {
                            let d = if s.tab == ViewTab::Today {
                                today
                            } else {
                                today.add_days(-1)
                            };
                            s.day_rows
                                .get(ri)
                                .cloned()
                                .map(|(grp, tname, secs)| (s.win.clone(), d, grp, tname, secs))
                        }
                        ViewTab::ThisWeek | ViewTab::LastWeek => {
                            let d = s.week_days[di];
                            s.week_rows.get(ri).map(|(grp, tname, daily, _)| {
                                (s.win.clone(), d, grp.clone(), tname.clone(), daily[di])
                            })
                        }
                        ViewTab::Global => None,
                    }
                };

                if let Some((mut pwin, date, grp, task_name, cur_secs)) = target {
                    let st_p = Rc::clone(&st);
                    app::add_timeout3(0.0, move |_| {
                        if is_popup_open() {
                            return;
                        }
                        let menu_items = vec![
                            PopupItem::plain("Round Up (30m)"),
                            PopupItem::plain("Round Down (30m)").with_divider(),
                            PopupItem::plain("Manual Edit..."),
                        ];
                        if let Some(choice) = show_popup_menu(&mut pwin, mx, my, 176, &menu_items) {
                            match choice {
                                0 => apply_entry_op(&st_p, date, &task_name, EditOp::RoundUp30m),
                                1 => apply_entry_op(&st_p, date, &task_name, EditOp::RoundDown30m),
                                2 => open_manual_edit_dialog(&st_p, date, &grp, &task_name, cur_secs),
                                _ => {}
                            }
                        }
                    });
                }
                true
            }
            Event::KeyDown => {
                let rh = row_h();
                let mut s = st.borrow_mut();
                let page = (s.viewport_rows_height() - rh).max(rh);
                match app::event_key() {
                    Key::PageDown => s.scroll_y += page,
                    Key::PageUp => s.scroll_y -= page,
                    Key::Down => s.scroll_y += rh,
                    Key::Up => s.scroll_y -= rh,
                    Key::Home => s.scroll_y = 0,
                    Key::End => s.scroll_y = s.max_scroll(),
                    _ => return false,
                }
                s.clamp_scroll();
                w.redraw();
                true
            }
            _ => false,
        });
    }

    vs.borrow_mut().refresh_data();
    win.show();
    let _ = canvas.take_focus();

    ViewsHandle { win, state: vs }
}

fn apply_entry_op(st: &Rc<RefCell<ViewsState>>, date: SimpleDate, task_name: &str, op: EditOp) {
    let today = today_date();
    let res = {
        let s = st.borrow();
        let mut store = s.store.borrow_mut();
        store.apply_edit(date, task_name, op, today)
    };
    match res {
        Ok(_) => {
            let cb = {
                let mut s = st.borrow_mut();
                s.refresh_data();
                Rc::clone(&s.on_change)
            };
            cb();
        }
        Err(err) => show_error(&err),
    }
}

fn open_manual_edit_dialog(
    st: &Rc<RefCell<ViewsState>>,
    date: SimpleDate,
    group: &str,
    task_name: &str,
    current_secs: u64,
) {
    let fs = ui_font_size();
    let dlg_w = (fs * 24 + 100).max(380);
    let dlg_h = (fs * 11 + 86).max(214);

    let mut win = Window::default()
        .with_size(dlg_w, dlg_h)
        .with_label("Manual Time Edit");
    win.set_color(WIN_BG);
    win.make_modal(true);

    let mut col = Flex::new(0, 0, dlg_w, dlg_h, None).column();
    col.set_margin(12);
    col.set_pad(8);

    let mut hdr = Frame::default()
        .with_label(&format!("[{group}] {task_name}  —  {}", date.format_display()))
        .with_align(Align::Left | Align::Inside);
    style_label(&mut hdr, Font::HelveticaBold, fs);
    col.fixed(&hdr, fs + 10);

    let mut cur_lbl = Frame::default()
        .with_label(&format!("Current: {}", format_time(current_secs)))
        .with_align(Align::Left | Align::Inside);
    style_label(&mut cur_lbl, Font::Courier, fs);
    cur_lbl.set_label_color(MUTED_FG);
    col.fixed(&cur_lbl, fs + 8);

    let mut step_row = Flex::default().row();
    step_row.set_pad(6);
    let mut b_m30 = make_dark_button("-30m");
    let mut b_m15 = make_dark_button("-15m");
    let mut b_p15 = make_dark_button("+15m");
    let mut b_p30 = make_dark_button("+30m");
    step_row.end();
    col.fixed(&step_row, (fs + 16).max(28));

    let mut inp = Input::default();
    style_input(&mut inp);
    let init_h = current_secs / 3600;
    let init_m = (current_secs / 60) % 60;
    let init_s = current_secs % 60;
    inp.set_value(&format!("{init_h:02}:{init_m:02}:{init_s:02}"));
    inp.set_trigger(CallbackTrigger::EnterKeyAlways);
    inp.set_tooltip("Examples: 1h 30m, 45m, 1.5h, 01:30, +15m, -20m, 0");
    col.fixed(&inp, (fs + 18).max(30));

    let mut btn_row = Flex::default().row();
    btn_row.set_pad(8);
    let mut sp = Frame::default();
    sp.set_frame(FrameType::FlatBox);
    sp.set_color(WIN_BG);
    let mut cancel_btn = make_dark_button("Cancel");
    let mut save_btn = make_primary_button("Save");
    btn_row.fixed(&cancel_btn, (fs * 6 + 24).max(90));
    btn_row.fixed(&save_btn, (fs * 6 + 24).max(90));
    btn_row.end();
    col.fixed(&btn_row, (fs + 20).max(32));

    col.end();
    win.end();

    let preview_secs = Rc::new(Cell::new(current_secs));
    let adjust_step = {
        let pv = Rc::clone(&preview_secs);
        let inp_c = inp.clone();
        Rc::new(move |delta: i64| {
            let mut inp_m = inp_c.clone();
            let base = parse_manual_duration(&inp_m.value(), pv.get()).unwrap_or_else(|_| pv.get());
            let next = if delta >= 0 {
                base.saturating_add(delta as u64).min(86_400)
            } else {
                base.saturating_sub((-delta) as u64)
            };
            pv.set(next);
            let h = next / 3600;
            let m = (next / 60) % 60;
            let s = next % 60;
            inp_m.set_value(&format!("{h:02}:{m:02}:{s:02}"));
        })
    };

    {
        let adj = Rc::clone(&adjust_step);
        b_m30.set_callback(move |_| adj(-1800));
    }
    {
        let adj = Rc::clone(&adjust_step);
        b_m15.set_callback(move |_| adj(-900));
    }
    {
        let adj = Rc::clone(&adjust_step);
        b_p15.set_callback(move |_| adj(900));
    }
    {
        let adj = Rc::clone(&adjust_step);
        b_p30.set_callback(move |_| adj(1800));
    }

    let submit = {
        let st_c = Rc::clone(st);
        let inp_c = inp.clone();
        let w_c = win.clone();
        let tname = task_name.to_string();
        Rc::new(move || {
            let mut w_m = w_c.clone();
            let raw = inp_c.value();
            match parse_manual_duration(&raw, current_secs) {
                Ok(new_secs) => {
                    w_m.hide();
                    apply_entry_op(&st_c, date, &tname, EditOp::Manual(new_secs));
                }
                Err(msg) => {
                    show_error(&msg);
                    w_m.make_modal(true);
                }
            }
        })
    };

    {
        let sub = Rc::clone(&submit);
        save_btn.set_callback(move |_| sub());
    }
    {
        let sub = Rc::clone(&submit);
        inp.set_callback(move |_| sub());
    }
    {
        let mut w_c = win.clone();
        cancel_btn.set_callback(move |_| w_c.hide());
    }
    win.set_callback(|w| w.hide());

    win.show();
    let _ = inp.take_focus();
    while win.shown() {
        let _ = app::wait();
    }
}

fn open_add_entry_dialog(st: &Rc<RefCell<ViewsState>>) {
    let today = today_date();
    let (task_pairs, allowed_dates) = {
        let s = st.borrow();
        let pairs = s.store.borrow().tasks_ordered(None);
        let dates: Vec<SimpleDate> = match s.tab {
            ViewTab::Today => vec![today],
            ViewTab::Yesterday => vec![today.add_days(-1)],
            ViewTab::ThisWeek => week_dates(today.monday_of_week()).to_vec(),
            ViewTab::LastWeek => week_dates(today.monday_of_week().add_days(-7)).to_vec(),
            ViewTab::Global => return,
        };
        (pairs, dates)
    };

    if task_pairs.is_empty() {
        show_error("Create at least one task first (Tasks -> Add Task...).");
        return;
    }

    let fs = ui_font_size();
    let dlg_w = (fs * 25 + 110).max(396);
    let dlg_h = (fs * 14 + 100).max(270);
    let ctrl_h = (fs + 18).max(28);
    let lbl_w = (fs * 5 + 18).max(74);

    let mut win = Window::default()
        .with_size(dlg_w, dlg_h)
        .with_label("Add Time Entry");
    win.set_color(WIN_BG);
    win.make_resizable(true);
    win.size_range(360, 230, 0, 0);
    win.make_modal(true);

    let mut col = Flex::new(0, 0, dlg_w, dlg_h, None).column();
    col.set_margin(12);
    col.set_pad(8);

    let first_label = format!("[{}] {}", task_pairs[0].0, task_pairs[0].1);
    let selected_task = Rc::new(RefCell::new(task_pairs[0].1.clone()));
    let selected_date = Rc::new(Cell::new(allowed_dates[0]));

    let mut t_row = Flex::default().row();
    t_row.set_pad(6);
    let mut t_lbl = Frame::default()
        .with_label("Task")
        .with_align(Align::Left | Align::Inside);
    style_label(&mut t_lbl, Font::Helvetica, fs);
    let mut task_pill = DropdownPill::new(&first_label);
    t_row.fixed(&t_lbl, lbl_w);
    t_row.end();
    col.fixed(&t_row, ctrl_h);

    let mut d_row = Flex::default().row();
    d_row.set_pad(6);
    let mut d_lbl = Frame::default()
        .with_label("Date")
        .with_align(Align::Left | Align::Inside);
    style_label(&mut d_lbl, Font::Helvetica, fs);
    let mut date_pill = DropdownPill::new(&allowed_dates[0].format_display());
    d_row.fixed(&d_lbl, lbl_w);
    d_row.end();
    col.fixed(&d_row, ctrl_h);

    let mut dur_row = Flex::default().row();
    dur_row.set_pad(6);
    let mut dur_lbl = Frame::default()
        .with_label("Duration")
        .with_align(Align::Left | Align::Inside);
    style_label(&mut dur_lbl, Font::Helvetica, fs);
    let mut dur_inp = Input::default();
    style_input(&mut dur_inp);
    dur_inp.set_value("00:30:00");
    dur_inp.set_trigger(CallbackTrigger::EnterKeyAlways);
    dur_inp.set_tooltip("e.g. 1h 30m, 30m, 1.5h, 01:00");
    dur_row.fixed(&dur_lbl, lbl_w);
    dur_row.end();
    col.fixed(&dur_row, ctrl_h);

    let mut sp_mid = Frame::default();
    sp_mid.set_frame(FrameType::FlatBox);
    sp_mid.set_color(WIN_BG);

    let mut btn_row = Flex::default().row();
    btn_row.set_pad(8);
    let mut sp = Frame::default();
    sp.set_frame(FrameType::FlatBox);
    sp.set_color(WIN_BG);
    let mut cancel_btn = make_dark_button("Cancel");
    let mut save_btn = make_primary_button("Save");
    btn_row.fixed(&cancel_btn, (fs * 6 + 24).max(90));
    btn_row.fixed(&save_btn, (fs * 6 + 24).max(90));
    btn_row.end();
    col.fixed(&btn_row, (fs + 20).max(32));

    col.end();
    win.resizable(&col);
    win.end();

    {
        let mut pwin = win.clone();
        let pairs_c = task_pairs.clone();
        let sel_t = Rc::clone(&selected_task);
        let mut tp_c = task_pill.clone();
        task_pill.on_click(move |ax, ay, mw| {
            let cur = sel_t.borrow().clone();
            let items: Vec<PopupItem> = pairs_c
                .iter()
                .map(|(g, t)| PopupItem::plain(format!("[{g}] {t}")).with_checked(*t == cur))
                .collect();
            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw, &items)
                && let Some((g, chosen)) = pairs_c.get(idx)
            {
                *sel_t.borrow_mut() = chosen.clone();
                tp_c.set_text(&format!("[{g}] {chosen}"), false);
            }
        });
    }

    if allowed_dates.len() > 1 {
        let mut pwin = win.clone();
        let dates_c = allowed_dates.clone();
        let sel_d = Rc::clone(&selected_date);
        let mut dp_c = date_pill.clone();
        date_pill.on_click(move |ax, ay, mw| {
            let cur = sel_d.get();
            let items: Vec<PopupItem> = dates_c
                .iter()
                .map(|d| PopupItem::plain(d.format_display()).with_checked(*d == cur))
                .collect();
            if let Some(idx) = show_popup_menu(&mut pwin, ax, ay, mw, &items)
                && let Some(&chosen) = dates_c.get(idx)
            {
                sel_d.set(chosen);
                dp_c.set_text(&chosen.format_display(), false);
            }
        });
    }

    let submit = {
        let st_c = Rc::clone(st);
        let sel_t = Rc::clone(&selected_task);
        let sel_d = Rc::clone(&selected_date);
        let inp_c = dur_inp.clone();
        let w_c = win.clone();
        Rc::new(move || {
            let mut w_m = w_c.clone();
            let tname = sel_t.borrow().clone();
            let d = sel_d.get();
            let cur = st_c.borrow().store.borrow().get_entry_seconds(d, &tname);
            match parse_manual_duration(&inp_c.value(), cur) {
                Ok(secs) => {
                    w_m.hide();
                    apply_entry_op(&st_c, d, &tname, EditOp::Manual(secs));
                }
                Err(msg) => {
                    show_error(&msg);
                    w_m.make_modal(true);
                }
            }
        })
    };

    {
        let sub = Rc::clone(&submit);
        save_btn.set_callback(move |_| sub());
    }
    {
        let sub = Rc::clone(&submit);
        dur_inp.set_callback(move |_| sub());
    }
    {
        let mut w_c = win.clone();
        cancel_btn.set_callback(move |_| w_c.hide());
    }
    win.set_callback(|w| w.hide());

    win.show();
    let _ = dur_inp.take_focus();
    while win.shown() {
        let _ = app::wait();
    }
}
