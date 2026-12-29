use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use fltk::{
    app,
    button::Button,
    draw,
    enums::{Align, Color, Event, Font, FrameType, Key},
    frame::Frame,
    group::{Flex, Group},
    input::Input,
    prelude::*,
    widget::Widget,
    window::Window,
};

use crate::model::{ALLOWED_FONT_FAMILIES, DEFAULT_FONT_FAMILY};

// Modern cross-platform Zinc-Dark palette with high-legibility foreground contrast.
// NOTE: Never pass (0, 0, 0) to Color::from_rgb — FLTK treats 0x00000000 as colormap index 0!
pub const WIN_BG: Color = Color::from_rgb(0x18, 0x18, 0x1b);
pub const MENUBAR_BG: Color = Color::from_rgb(0x20, 0x20, 0x25);
pub const POPUP_BG: Color = Color::from_rgb(0x22, 0x22, 0x28);
pub const POPUP_SHADOW: Color = Color::from_rgb(0x0d, 0x0d, 0x10);
pub const POPUP_HOVER_BG: Color = Color::from_rgb(0x25, 0x63, 0xeb);
pub const FOOTER_BG: Color = Color::from_rgb(0x20, 0x20, 0x25);
pub const GRID_BG: Color = Color::from_rgb(0x12, 0x12, 0x15);

pub const CELL_BG: Color = Color::from_rgb(0x24, 0x24, 0x2a);
pub const CELL_HOVER_BG: Color = Color::from_rgb(0x2e, 0x2e, 0x37);
pub const CELL_BORDER: Color = Color::from_rgb(0x38, 0x38, 0x43);
pub const CELL_HOVER_BORDER: Color = Color::from_rgb(0x54, 0x54, 0x66);

pub const CELL_SELECTED_BG: Color = Color::from_rgb(0x1e, 0x3a, 0x5f);
pub const CELL_SELECTED_BORDER: Color = Color::from_rgb(0x60, 0xa5, 0xfa);

pub const CELL_RUNNING_BG: Color = Color::from_rgb(0x14, 0x43, 0x2a);
pub const CELL_RUNNING_HOVER_BG: Color = Color::from_rgb(0x18, 0x50, 0x32);
pub const CELL_RUNNING_SELECTED_BG: Color = Color::from_rgb(0x1b, 0x5c, 0x39);
pub const CELL_RUNNING_BORDER: Color = Color::from_rgb(0x34, 0xd3, 0x99);

pub const STATUS_DOT_RUN: Color = Color::from_rgb(0x4a, 0xde, 0x80);
pub const STATUS_DOT_IDLE: Color = Color::from_rgb(0x58, 0x58, 0x64);

pub const BTN_BG: Color = Color::from_rgb(0x2b, 0x2b, 0x33);
pub const BTN_HOVER_BG: Color = Color::from_rgb(0x36, 0x36, 0x40);
pub const BTN_ACTIVE_BG: Color = Color::from_rgb(0x43, 0x43, 0x50);
pub const BTN_BORDER: Color = Color::from_rgb(0x48, 0x48, 0x55);

pub const PRIMARY_BTN_BG: Color = Color::from_rgb(0x25, 0x63, 0xeb);
pub const PRIMARY_BTN_HOVER_BG: Color = Color::from_rgb(0x3b, 0x82, 0xf6);
pub const PRIMARY_BTN_ACTIVE_BG: Color = Color::from_rgb(0x1d, 0x4e, 0xd8);
pub const PRIMARY_BTN_BORDER: Color = Color::from_rgb(0x60, 0xa5, 0xfa);

pub const INPUT_BG: Color = Color::from_rgb(0x23, 0x23, 0x29);
pub const FG_COLOR: Color = Color::from_rgb(0xf8, 0xfa, 0xfc);
pub const MUTED_FG: Color = Color::from_rgb(0xb8, 0xc0, 0xcc);
pub const SCROLL_TRACK: Color = Color::from_rgb(0x1b, 0x1b, 0x20);
pub const SCROLL_THUMB: Color = Color::from_rgb(0x4a, 0x4a, 0x58);

pub const CARD_RADIUS: i32 = 6;

thread_local! {
    static UI_FONT_SIZE: Cell<i32> = const { Cell::new(12) };
    static UI_FONT_FAMILY: RefCell<String> = RefCell::new(DEFAULT_FONT_FAMILY.to_string());
    static AVAILABLE_OS_FONTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static POPUP_DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// Active user-configurable base UI font size (`10..=16` px).
pub fn ui_font_size() -> i32 {
    UI_FONT_SIZE.with(|c| c.get())
}

/// Updates the active base UI font size (`10..=16` px).
pub fn set_ui_font_size(size: i32) {
    UI_FONT_SIZE.with(|c| c.set(size.clamp(10, 16)));
}

/// Active user-configurable font family name (`"Default"` or an allowed family).
pub fn ui_font_family() -> String {
    UI_FONT_FAMILY.with(|f| f.borrow().clone())
}

struct PopupGuard;

impl PopupGuard {
    fn enter() -> Self {
        POPUP_DEPTH.with(|d| d.set(d.get() + 1));
        Self
    }
}

impl Drop for PopupGuard {
    fn drop(&mut self) {
        POPUP_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// Returns `true` while an in-window `PopupMenu` overlay is open.
pub fn is_popup_open() -> bool {
    POPUP_DEPTH.with(|d| d.get() > 0)
}

fn flat_rounded_box(x: i32, y: i32, w: i32, h: i32, c: Color) {
    draw::draw_rect_fill(x, y, w, h, WIN_BG);
    draw::draw_rbox(x, y, (w - 1).max(1), (h - 1).max(1), 5, true, c);
    draw::draw_rbox(x, y, (w - 1).max(1), (h - 1).max(1), 5, false, CELL_BORDER);
}

/// Initializes system-independent dark colors, flat rounded input frames, and crisp readable fonts.
pub fn init_dark_theme() {
    app::set_scheme(app::Scheme::Base);
    app::set_background_color(0x18, 0x18, 0x1b);
    app::set_background2_color(0x23, 0x23, 0x29);
    app::set_foreground_color(0xf8, 0xfa, 0xfc);
    app::set_inactive_color(0x78, 0x78, 0x84);
    app::set_selection_color(0x1e, 0x3a, 0x5f);
    app::set_visible_focus(false);

    app::set_frame_type_cb(FrameType::DownBox, flat_rounded_box, 2, 2, 4, 4);
    app::set_frame_type_cb(FrameType::UpBox, flat_rounded_box, 2, 2, 4, 4);
    app::set_frame_type_cb(FrameType::BorderBox, flat_rounded_box, 2, 2, 4, 4);

    AVAILABLE_OS_FONTS.with(|cache| {
        *cache.borrow_mut() = app::get_font_names();
    });

    apply_ui_font_family(DEFAULT_FONT_FAMILY);
}

fn match_font_entry(available: &[String], candidates: &[String]) -> Option<String> {
    for cand in candidates {
        for entry in available {
            if entry.eq_ignore_ascii_case(cand) {
                return Some(entry.clone());
            }
        }
    }
    None
}

fn find_regular_font(available: &[String], family: &str) -> Option<String> {
    let candidates = [
        format!(" {family}"),
        family.to_string(),
        format!(" {family} Regular"),
    ];
    match_font_entry(available, &candidates)
}

fn find_bold_font(available: &[String], family: &str) -> Option<String> {
    let candidates = [
        format!("B{family}"),
        format!(" {family} Bold"),
        format!("B{family} Bold"),
        format!("{family} Bold"),
    ];
    match_font_entry(available, &candidates)
}

fn find_italic_font(available: &[String], family: &str) -> Option<String> {
    let candidates = [
        format!("I{family}"),
        format!(" {family} Italic"),
        format!(" {family} Oblique"),
        format!("I{family} Italic"),
        format!("I{family} Oblique"),
        format!("{family} Italic"),
    ];
    match_font_entry(available, &candidates)
}

/// Returns `"Default"` plus all entries from `ALLOWED_FONT_FAMILIES` that are installed
/// on the current OS (plus `current_saved` if set on another OS).
pub fn selectable_font_families(current_saved: &str) -> Vec<String> {
    AVAILABLE_OS_FONTS.with(|cache| {
        let available = cache.borrow();
        let mut out = vec![DEFAULT_FONT_FAMILY.to_string()];
        for &fam in ALLOWED_FONT_FAMILIES {
            if fam == DEFAULT_FONT_FAMILY {
                continue;
            }
            if find_regular_font(&available, fam).is_some() || fam == current_saved {
                out.push(fam.to_string());
            }
        }
        out
    })
}

fn is_monospace_family(family: &str) -> bool {
    matches!(
        family,
        "Consolas"
            | "Courier New"
            | "DejaVu Sans Mono"
            | "Liberation Mono"
            | "Menlo"
            | "Noto Sans Mono"
    )
}

fn companion_mono_for(family: &str) -> Option<&'static str> {
    match family {
        "DejaVu Sans" | "DejaVu Serif" => Some("DejaVu Sans Mono"),
        "Liberation Sans" | "Liberation Serif" => Some("Liberation Mono"),
        "Noto Sans" => Some("Noto Sans Mono"),
        _ => None,
    }
}

/// Applies the selected `family` (`"Default"` or any allowed family) to FLTK's UI and
/// monospace font slots immediately at runtime.
pub fn apply_ui_font_family(family: &str) {
    UI_FONT_FAMILY.with(|f| *f.borrow_mut() = family.to_string());

    AVAILABLE_OS_FONTS.with(|cache| {
        let available = cache.borrow();

        const DEFAULT_MONO_CANDIDATES: &[&str] = &[
            "DejaVu Sans Mono",
            "Consolas",
            "Menlo",
            "Liberation Mono",
            "Noto Sans Mono",
            "Courier New",
        ];

        let apply_mono = |preferred: Option<&str>| {
            if let Some(pref) = preferred
                && let Some(reg) = find_regular_font(&available, pref)
            {
                let bold = find_bold_font(&available, pref).unwrap_or_else(|| reg.clone());
                Font::set_font(Font::Courier, &reg);
                Font::set_font(Font::CourierBold, &bold);
                return;
            }
            for &cand in DEFAULT_MONO_CANDIDATES {
                if let (Some(reg), Some(bold)) = (
                    find_regular_font(&available, cand),
                    find_bold_font(&available, cand),
                ) {
                    Font::set_font(Font::Courier, &reg);
                    Font::set_font(Font::CourierBold, &bold);
                    return;
                }
            }
        };

        if family != DEFAULT_FONT_FAMILY
            && let Some(reg) = find_regular_font(&available, family)
        {
            let bold = find_bold_font(&available, family).unwrap_or_else(|| reg.clone());
            let italic = find_italic_font(&available, family).unwrap_or_else(|| reg.clone());
            Font::set_font(Font::Helvetica, &reg);
            Font::set_font(Font::HelveticaBold, &bold);
            Font::set_font(Font::HelveticaItalic, &italic);

            if is_monospace_family(family) {
                Font::set_font(Font::Courier, &reg);
                Font::set_font(Font::CourierBold, &bold);
            } else {
                apply_mono(companion_mono_for(family));
            }
            return;
        }

        // Default auto-selection: crisp, high-legibility screen sans + monospace
        const DEFAULT_SANS_CANDIDATES: &[&str] = &[
            "Verdana",
            "DejaVu Sans",
            "Tahoma",
            "Liberation Sans",
            "Noto Sans",
            "Arial",
        ];
        let mut chosen_sans = None;
        for &cand in DEFAULT_SANS_CANDIDATES {
            if let (Some(reg), Some(bold)) = (
                find_regular_font(&available, cand),
                find_bold_font(&available, cand),
            ) {
                Font::set_font(Font::Helvetica, &reg);
                Font::set_font(Font::HelveticaBold, &bold);
                let italic = find_italic_font(&available, cand).unwrap_or(reg);
                Font::set_font(Font::HelveticaItalic, &italic);
                chosen_sans = Some(cand);
                break;
            }
        }
        apply_mono(chosen_sans.and_then(companion_mono_for));
    });
}

pub fn style_input(inp: &mut Input) {
    inp.set_color(INPUT_BG);
    inp.set_text_color(FG_COLOR);
    inp.set_selection_color(CELL_SELECTED_BG);
    inp.set_cursor_color(CELL_SELECTED_BORDER);
    inp.set_text_font(Font::Helvetica);
    inp.set_text_size(ui_font_size());
    inp.set_frame(FrameType::BorderBox);
}

pub fn style_label(lbl: &mut Frame, font: Font, size: i32) {
    lbl.set_color(WIN_BG);
    lbl.set_label_color(FG_COLOR);
    lbl.set_label_font(font);
    lbl.set_label_size(size);
    lbl.set_frame(FrameType::FlatBox);
}

pub fn make_dark_button(label: &str) -> Button {
    make_styled_button(label, false)
}

pub fn make_primary_button(label: &str) -> Button {
    make_styled_button(label, true)
}

/// Custom rounded anti-aliased dark button with smooth hover & press states.
fn make_styled_button(label: &str, primary: bool) -> Button {
    let mut btn = Button::default().with_label(label);
    btn.set_frame(FrameType::FlatBox);
    btn.clear_visible_focus();

    let hovered = Rc::new(Cell::new(false));
    {
        let hov = Rc::clone(&hovered);
        btn.handle(move |b, ev| match ev {
            Event::Enter => {
                hov.set(true);
                b.redraw();
                true
            }
            Event::Leave => {
                hov.set(false);
                b.redraw();
                true
            }
            _ => false,
        });
    }

    btn.draw(move |b| {
        draw::draw_rect_fill(b.x(), b.y(), b.w(), b.h(), WIN_BG);
        let (bg, border) = if primary {
            let fill = if b.value() {
                PRIMARY_BTN_ACTIVE_BG
            } else if hovered.get() {
                PRIMARY_BTN_HOVER_BG
            } else {
                PRIMARY_BTN_BG
            };
            (fill, PRIMARY_BTN_BORDER)
        } else {
            let fill = if b.value() {
                BTN_ACTIVE_BG
            } else if hovered.get() {
                BTN_HOVER_BG
            } else {
                BTN_BG
            };
            (fill, BTN_BORDER)
        };

        draw::draw_rbox(
            b.x(),
            b.y(),
            (b.w() - 1).max(1),
            (b.h() - 1).max(1),
            CARD_RADIUS,
            true,
            bg,
        );
        draw::draw_rbox(
            b.x(),
            b.y(),
            (b.w() - 1).max(1),
            (b.h() - 1).max(1),
            CARD_RADIUS,
            false,
            border,
        );
        draw::set_font(
            if primary {
                Font::HelveticaBold
            } else {
                Font::Helvetica
            },
            ui_font_size(),
        );
        draw::set_draw_color(FG_COLOR);
        draw::draw_text2(
            &b.label(),
            b.x() + 4,
            b.y() + 1,
            (b.w() - 8).max(1),
            (b.h() - 2).max(1),
            Align::Center | Align::Inside,
        );
    });
    btn
}

// -----------------------------------------------------------------------------
// Custom-Drawn In-Window PopupMenu (replaces legacy FLTK MenuBar/Choice/MenuButton!)
// Works identically on X11, Wayland, macOS, and Windows without OS window placement quirks.
// -----------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct PopupItem {
    pub label: String,
    pub shortcut: String,
    pub italic: bool,
    pub checked: bool,
    pub divider_after: bool,
}

impl PopupItem {
    pub fn plain(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            shortcut: String::new(),
            italic: false,
            checked: false,
            divider_after: false,
        }
    }

    pub fn with_shortcut(mut self, sc: &str) -> Self {
        self.shortcut = sc.to_string();
        self
    }

    pub fn with_divider(mut self) -> Self {
        self.divider_after = true;
        self
    }

    pub fn with_checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn with_italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }
}

/// Shows a sleek, custom-drawn rounded dark popup menu anchored at `(anchor_x, anchor_y)`
/// inside `parent_win`. Returns `Some(selected_index)` or `None` if dismissed.
pub fn show_popup_menu(
    parent_win: &mut Window,
    anchor_x: i32,
    anchor_y: i32,
    min_width: i32,
    items: &[PopupItem],
) -> Option<usize> {
    if items.is_empty() || !parent_win.shown() {
        return None;
    }

    let fs = ui_font_size();
    let row_h = (fs + 16).max(26);
    const DIVIDER_EXTRA: i32 = 7;
    const PAD_Y: i32 = 5;
    const PAD_X: i32 = 5;

    // Calculate vertical offsets for each item
    let mut item_offsets = Vec::with_capacity(items.len());
    let mut content_h = 0i32;
    for item in items {
        item_offsets.push(content_h);
        content_h += row_h;
        if item.divider_after {
            content_h += DIVIDER_EXTRA;
        }
    }

    let has_checks = items.iter().any(|it| it.checked);
    let check_pad = if has_checks { 20 } else { 4 };

    // Estimate comfortable menu width scaled to active font size
    draw::set_font(Font::Helvetica, fs);
    let char_px = (fs * 68 / 100).max(7);
    let mut auto_w = min_width.max(128);
    for item in items {
        let lbl_w = (item.label.chars().count() as i32) * char_px + 30 + check_pad;
        let sc_w = if item.shortcut.is_empty() {
            0
        } else {
            (item.shortcut.chars().count() as i32) * char_px + 22
        };
        auto_w = auto_w.max(lbl_w + sc_w);
    }

    let win_w = parent_win.w();
    let win_h = parent_win.h();
    let space_below = win_h - anchor_y - 6;
    let max_menu_h = if space_below >= 116 {
        space_below.min(310)
    } else {
        (win_h - 12).clamp(80, 310)
    };
    let total_box_h = content_h + PAD_Y * 2;
    let menu_h = total_box_h.min(max_menu_h);
    let needs_scroll = total_box_h > menu_h;
    let scroll_w = if needs_scroll { 7 } else { 0 };
    let menu_w = (auto_w + scroll_w).min((win_w - 12).max(100));
    let max_scroll = (content_h - (menu_h - PAD_Y * 2)).max(0);

    let px = anchor_x.clamp(6, (win_w - menu_w - 6).max(6));
    let py = if anchor_y + menu_h + 6 <= win_h {
        anchor_y.max(6)
    } else {
        (anchor_y - menu_h - 4).clamp(6, (win_h - menu_h - 6).max(6))
    };

    Group::set_current(None::<&Group>);
    let mut overlay = Widget::new(0, 0, win_w, win_h, None);
    parent_win.add(&overlay);
    let _popup_guard = PopupGuard::enter();

    let open = Rc::new(Cell::new(true));
    let chosen: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
    let hovered: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
    let scroll_y = Rc::new(Cell::new(0i32));
    let dragging_scroll = Rc::new(Cell::new(false));
    let opened_at = Instant::now();

    let items_vec = items.to_vec();
    let offsets_rc = Rc::new(item_offsets);

    {
        let items_d = items_vec.clone();
        let offs = Rc::clone(&offsets_rc);
        let hov = Rc::clone(&hovered);
        let sc = Rc::clone(&scroll_y);

        overlay.draw(move |_| {
            draw::draw_rbox(
                px + 2,
                py + 3,
                (menu_w - 1).max(1),
                (menu_h - 1).max(1),
                CARD_RADIUS,
                true,
                POPUP_SHADOW,
            );
            draw::draw_rbox(
                px,
                py,
                (menu_w - 1).max(1),
                (menu_h - 1).max(1),
                CARD_RADIUS,
                true,
                POPUP_BG,
            );
            draw::draw_rbox(
                px,
                py,
                (menu_w - 1).max(1),
                (menu_h - 1).max(1),
                CARD_RADIUS,
                false,
                BTN_BORDER,
            );

            let inner_x = px + PAD_X;
            let inner_y = py + PAD_Y;
            let inner_w =
                (menu_w - PAD_X * 2 - scroll_w - if needs_scroll { 3 } else { 0 }).max(20);
            let inner_h = (menu_h - PAD_Y * 2).max(10);

            draw::push_clip(px + 2, inner_y, menu_w - 4, inner_h);

            let cur_scroll = sc.get();
            let cur_hov = hov.get();

            for (i, item) in items_d.iter().enumerate() {
                let ry = inner_y + offs[i] - cur_scroll;
                if ry + row_h >= inner_y && ry <= inner_y + inner_h {
                    let is_hov = cur_hov == Some(i);
                    if is_hov {
                        draw::draw_rbox(inner_x, ry, inner_w, row_h - 1, 4, true, POPUP_HOVER_BG);
                    }

                    if item.checked {
                        draw::set_draw_color(if is_hov {
                            FG_COLOR
                        } else {
                            CELL_SELECTED_BORDER
                        });
                        let cx = inner_x + 7;
                        let cy = ry + row_h / 2;
                        draw::draw_line(cx, cy, cx + 3, cy + 3);
                        draw::draw_line(cx + 3, cy + 3, cx + 9, cy - 3);
                    }

                    draw::set_font(
                        if item.italic {
                            Font::HelveticaItalic
                        } else {
                            Font::Helvetica
                        },
                        fs,
                    );
                    draw::set_draw_color(if is_hov {
                        FG_COLOR
                    } else if item.italic {
                        MUTED_FG
                    } else {
                        FG_COLOR
                    });

                    draw::draw_text2(
                        &item.label,
                        inner_x + 6 + check_pad,
                        ry,
                        (inner_w - 12 - check_pad).max(10),
                        row_h,
                        Align::Left | Align::Inside,
                    );

                    if !item.shortcut.is_empty() {
                        draw::set_font(Font::Helvetica, (fs - 1).max(10));
                        draw::set_draw_color(if is_hov { FG_COLOR } else { MUTED_FG });
                        draw::draw_text2(
                            &item.shortcut,
                            inner_x + 8,
                            ry,
                            (inner_w - 16).max(10),
                            row_h,
                            Align::Right | Align::Inside,
                        );
                    }
                }

                if item.divider_after {
                    let dy = inner_y + offs[i] + row_h + DIVIDER_EXTRA / 2 - cur_scroll;
                    if dy >= inner_y && dy <= inner_y + inner_h {
                        draw::set_draw_color(CELL_BORDER);
                        draw::draw_line(inner_x + 4, dy, inner_x + inner_w - 4, dy);
                    }
                }
            }

            if needs_scroll && max_scroll > 0 {
                let sx = px + menu_w - scroll_w - 4;
                let thumb_h = ((inner_h as f64 / content_h as f64) * inner_h as f64).round() as i32;
                let thumb_h = thumb_h.clamp(20, inner_h);
                let thumb_y = inner_y
                    + ((cur_scroll as f64 / max_scroll as f64) * (inner_h - thumb_h) as f64).round()
                        as i32;
                draw::draw_rbox(sx, inner_y, scroll_w, inner_h, 3, true, SCROLL_TRACK);
                draw::draw_rbox(sx, thumb_y, scroll_w, thumb_h, 3, true, SCROLL_THUMB);
            }

            draw::pop_clip();
        });
    }

    let hit_item = {
        let offs = Rc::clone(&offsets_rc);
        let sc = Rc::clone(&scroll_y);
        let count = items.len();
        move |mx: i32, my: i32| -> Option<usize> {
            let inner_x = px + PAD_X;
            let inner_y = py + PAD_Y;
            let inner_w = menu_w - PAD_X * 2 - scroll_w;
            let inner_h = menu_h - PAD_Y * 2;
            if mx < inner_x || mx >= inner_x + inner_w || my < inner_y || my >= inner_y + inner_h {
                return None;
            }
            let rel_y = my - inner_y + sc.get();
            for i in 0..count {
                if rel_y >= offs[i] && rel_y < offs[i] + row_h {
                    return Some(i);
                }
            }
            None
        }
    };

    {
        let open_c = Rc::clone(&open);
        let chosen_c = Rc::clone(&chosen);
        let hov_c = Rc::clone(&hovered);
        let sc_c = Rc::clone(&scroll_y);
        let drag_c = Rc::clone(&dragging_scroll);
        let offs_k = Rc::clone(&offsets_rc);
        let item_count = items.len();
        let mut pwin = parent_win.clone();

        let scroll_to_mouse = {
            let sc_m = Rc::clone(&scroll_y);
            let inner_y = py + PAD_Y;
            let inner_h = (menu_h - PAD_Y * 2).max(1);
            move |my: i32| {
                if max_scroll > 0 {
                    let ratio = ((my - inner_y) as f64 / inner_h as f64).clamp(0.0, 1.0);
                    sc_m.set((ratio * max_scroll as f64).round() as i32);
                }
            }
        };

        overlay.handle(move |ov, ev| match ev {
            Event::Focus | Event::Unfocus | Event::Enter => true,
            Event::Resize => {
                if ov.w() != pwin.w() || ov.h() != pwin.h() {
                    ov.resize(0, 0, pwin.w(), pwin.h());
                }
                true
            }
            Event::Move => {
                let h = hit_item(app::event_x(), app::event_y());
                if hov_c.get() != h {
                    hov_c.set(h);
                    pwin.redraw();
                }
                true
            }
            Event::MouseWheel if needs_scroll => {
                let delta = match app::event_dy() {
                    app::MouseWheel::Down => row_h,
                    app::MouseWheel::Up => -row_h,
                    _ => 0,
                };
                if delta != 0 {
                    sc_c.set((sc_c.get() + delta).clamp(0, max_scroll));
                    hov_c.set(hit_item(app::event_x(), app::event_y()));
                    pwin.redraw();
                }
                true
            }
            Event::Push => {
                // Guard against trailing right-click / touchpad events immediately after opening
                if app::event_mouse_button() == app::MouseButton::Right
                    && opened_at.elapsed() < Duration::from_millis(200)
                {
                    return true;
                }

                let mx = app::event_x();
                let my = app::event_y();
                if mx < px || mx >= px + menu_w || my < py || my >= py + menu_h {
                    open_c.set(false);
                    return true;
                }
                if needs_scroll && mx >= px + menu_w - scroll_w - 8 {
                    drag_c.set(true);
                    scroll_to_mouse(my);
                    pwin.redraw();
                    return true;
                }
                if matches!(
                    app::event_mouse_button(),
                    app::MouseButton::Left | app::MouseButton::Right
                ) && let Some(idx) = hit_item(mx, my)
                {
                    chosen_c.set(Some(idx));
                    open_c.set(false);
                }
                true
            }
            Event::Drag => {
                if drag_c.get() {
                    scroll_to_mouse(app::event_y());
                    pwin.redraw();
                }
                true
            }
            Event::Released => {
                drag_c.set(false);
                true
            }
            Event::KeyDown => {
                match app::event_key() {
                    Key::Escape => open_c.set(false),
                    Key::Down if item_count > 0 => {
                        let next = hov_c.get().map_or(0, |i| (i + 1).min(item_count - 1));
                        hov_c.set(Some(next));
                        if needs_scroll {
                            let inner_h = (menu_h - PAD_Y * 2).max(row_h);
                            let item_bottom = offs_k[next] + row_h;
                            if item_bottom - sc_c.get() > inner_h {
                                sc_c.set((item_bottom - inner_h).clamp(0, max_scroll));
                            }
                        }
                        pwin.redraw();
                    }
                    Key::Up if item_count > 0 => {
                        let prev = hov_c
                            .get()
                            .map_or(item_count - 1, |i| i.saturating_sub(1));
                        hov_c.set(Some(prev));
                        if needs_scroll && offs_k[prev] < sc_c.get() {
                            sc_c.set(offs_k[prev].clamp(0, max_scroll));
                        }
                        pwin.redraw();
                    }
                    Key::PageDown if needs_scroll => {
                        let step = (menu_h - PAD_Y * 2 - row_h).max(row_h);
                        sc_c.set((sc_c.get() + step).clamp(0, max_scroll));
                        pwin.redraw();
                    }
                    Key::PageUp if needs_scroll => {
                        let step = (menu_h - PAD_Y * 2 - row_h).max(row_h);
                        sc_c.set((sc_c.get() - step).clamp(0, max_scroll));
                        pwin.redraw();
                    }
                    Key::Enter => {
                        if let Some(idx) = hov_c.get() {
                            chosen_c.set(Some(idx));
                            open_c.set(false);
                        }
                    }
                    _ => {}
                }
                true
            }
            _ => true,
        });
    }

    let _ = overlay.take_focus();
    parent_win.redraw();

    while open.get() && parent_win.shown() {
        let _ = app::wait();
        if open.get() && parent_win.shown() && parent_win.damage() {
            parent_win.redraw();
        }
    }

    parent_win.remove(&overlay);
    Widget::delete(overlay);
    parent_win.redraw();

    chosen.get()
}

// -----------------------------------------------------------------------------
// Custom-Drawn DropdownPill (sleek replacement for FLTK Choice)
// -----------------------------------------------------------------------------

#[derive(Clone)]
pub struct DropdownPill {
    pub widget: Widget,
    label: Rc<RefCell<String>>,
    italic: Rc<Cell<bool>>,
}

impl DropdownPill {
    pub fn new(initial_label: &str) -> Self {
        let mut widget = Widget::default();
        let label = Rc::new(RefCell::new(initial_label.to_string()));
        let italic = Rc::new(Cell::new(false));
        let hovered = Rc::new(Cell::new(false));

        {
            let lbl = Rc::clone(&label);
            let it = Rc::clone(&italic);
            let hov = Rc::clone(&hovered);
            widget.draw(move |w| {
                draw_dropdown_pill_surface(w, &lbl.borrow(), it.get(), hov.get());
            });
        }

        let pill = Self {
            widget: widget.clone(),
            label,
            italic,
        };

        {
            let hov = Rc::clone(&hovered);
            widget.handle(move |w, ev| match ev {
                Event::Enter => {
                    hov.set(true);
                    w.redraw();
                    true
                }
                Event::Leave => {
                    hov.set(false);
                    w.redraw();
                    true
                }
                _ => false,
            });
        }

        pill
    }

    pub fn set_text(&mut self, text: &str, is_italic: bool) {
        *self.label.borrow_mut() = text.to_string();
        self.italic.set(is_italic);
        self.widget.redraw();
    }

    pub fn on_click<F: FnMut(i32, i32, i32) + 'static>(&mut self, cb: F) {
        let hovered = Rc::new(Cell::new(false));
        let lbl = Rc::clone(&self.label);
        let it = Rc::clone(&self.italic);
        let hov_d = Rc::clone(&hovered);
        let cb_rc = Rc::new(RefCell::new(cb));

        self.widget.draw(move |w| {
            draw_dropdown_pill_surface(w, &lbl.borrow(), it.get(), hov_d.get());
        });

        self.widget.handle(move |w, ev| match ev {
            Event::Enter => {
                hovered.set(true);
                w.redraw();
                true
            }
            Event::Leave => {
                hovered.set(false);
                w.redraw();
                true
            }
            Event::Push if app::event_mouse_button() == app::MouseButton::Left => {
                hovered.set(false);
                w.redraw();
                let ax = w.x();
                let ay = w.y() + w.h() + 2;
                let mw = w.w();
                let cb_c = Rc::clone(&cb_rc);
                app::add_timeout3(0.0, move |_| {
                    if !is_popup_open() {
                        (cb_c.borrow_mut())(ax, ay, mw);
                    }
                });
                true
            }
            _ => false,
        });
    }
}

fn draw_dropdown_pill_surface(w: &Widget, text: &str, is_italic: bool, is_hovered: bool) {
    let x = w.x();
    let y = w.y();
    let width = w.w();
    let height = w.h();

    draw::draw_rect_fill(x, y, width, height, WIN_BG);
    let (bg, border) = if is_hovered {
        (CELL_HOVER_BG, CELL_HOVER_BORDER)
    } else {
        (INPUT_BG, CELL_BORDER)
    };
    draw::draw_rbox(
        x,
        y,
        (width - 1).max(1),
        (height - 1).max(1),
        CARD_RADIUS,
        true,
        bg,
    );
    draw::draw_rbox(
        x,
        y,
        (width - 1).max(1),
        (height - 1).max(1),
        CARD_RADIUS,
        false,
        border,
    );

    let cx = x + width - 15;
    let cy = y + height / 2 - 2;
    draw::set_draw_color(MUTED_FG);
    draw::draw_line(cx, cy, cx + 4, cy + 4);
    draw::draw_line(cx + 4, cy + 4, cx + 8, cy);

    draw::push_clip(x + 8, y + 2, (width - 28).max(1), (height - 4).max(1));
    draw::set_font(
        if is_italic {
            Font::HelveticaItalic
        } else {
            Font::Helvetica
        },
        ui_font_size(),
    );
    draw::set_draw_color(if is_italic { MUTED_FG } else { FG_COLOR });
    draw::draw_text2(
        text,
        x + 10,
        y,
        (width - 30).max(1),
        height,
        Align::Left | Align::Inside,
    );
    draw::pop_clip();
}

// -----------------------------------------------------------------------------
// Custom-Drawn HeaderBar (sleek replacement for FLTK MenuBar)
// -----------------------------------------------------------------------------

pub fn make_header_bar<F>(labels: &[&'static str], version_badge: &str, on_tab: F) -> Widget
where
    F: FnMut(usize, i32, i32) + 'static,
{
    let mut bar = Widget::default();
    let hovered_tab: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
    let tabs: Vec<&'static str> = labels.to_vec();
    let ver = version_badge.to_string();
    let cb_rc = Rc::new(RefCell::new(on_tab));

    const LEFT_PAD: i32 = 6;

    let tab_width = || -> i32 {
        let fs = ui_font_size();
        (fs * 4 + 22).max(64)
    };

    {
        let hov = Rc::clone(&hovered_tab);
        let tabs_d = tabs.clone();
        bar.draw(move |w| {
            let x = w.x();
            let y = w.y();
            let width = w.w();
            let height = w.h();
            let fs = ui_font_size();
            let tw = tab_width();

            draw::draw_rect_fill(x, y, width, height, MENUBAR_BG);
            draw::set_draw_color(CELL_BORDER);
            draw::draw_line(x, y + height - 1, x + width, y + height - 1);

            for (i, &lbl) in tabs_d.iter().enumerate() {
                let tx = x + LEFT_PAD + (i as i32) * (tw + 2);
                if hov.get() == Some(i) {
                    draw::draw_rbox(tx, y + 3, tw, height - 7, 4, true, CELL_HOVER_BG);
                }
                draw::set_font(Font::Helvetica, fs);
                draw::set_draw_color(FG_COLOR);
                draw::draw_text2(lbl, tx, y, tw, height - 1, Align::Center | Align::Inside);
            }

            if !ver.is_empty() {
                draw::set_font(Font::Helvetica, (fs - 1).max(10));
                draw::set_draw_color(MUTED_FG);
                draw::draw_text2(
                    &ver,
                    x + width - 78,
                    y,
                    70,
                    height - 1,
                    Align::Right | Align::Inside,
                );
            }
        });
    }

    {
        let hov = Rc::clone(&hovered_tab);
        let tab_count = tabs.len();
        bar.handle(move |w, ev| {
            let tw = tab_width();
            let hit = |mx: i32, my: i32| -> Option<usize> {
                if my < w.y() || my >= w.y() + w.h() {
                    return None;
                }
                let rel = mx - (w.x() + LEFT_PAD);
                if rel < 0 {
                    return None;
                }
                let stride = tw + 2;
                let idx = (rel / stride) as usize;
                if idx < tab_count && (rel % stride) < tw {
                    Some(idx)
                } else {
                    None
                }
            };

            match ev {
                Event::Enter => true,
                Event::Leave => {
                    if hov.take().is_some() {
                        w.redraw();
                    }
                    true
                }
                Event::Move => {
                    let h = hit(app::event_x(), app::event_y());
                    if hov.get() != h {
                        hov.set(h);
                        w.redraw();
                    }
                    true
                }
                Event::Push if app::event_mouse_button() == app::MouseButton::Left => {
                    if let Some(idx) = hit(app::event_x(), app::event_y()) {
                        hov.set(None);
                        w.redraw();
                        let anchor_x = w.x() + LEFT_PAD + (idx as i32) * (tw + 2);
                        let anchor_y = w.y() + w.h() + 2;
                        let cb_c = Rc::clone(&cb_rc);
                        app::add_timeout3(0.0, move |_| {
                            if !is_popup_open() {
                                (cb_c.borrow_mut())(idx, anchor_x, anchor_y);
                            }
                        });
                    }
                    true
                }
                _ => false,
            }
        });
    }

    bar
}

// -----------------------------------------------------------------------------
// Shared Dark Modal Error & Recovery Dialogs
// -----------------------------------------------------------------------------

pub fn show_error(message: &str) {
    show_dark_error_modal("trawoti - Error", message);
}

pub fn show_dark_error_modal(title: &str, message: &str) {
    let fs = ui_font_size();
    let mut win = Window::default().with_size(408, 196).with_label(title);
    win.set_color(WIN_BG);
    win.make_resizable(true);
    win.size_range(340, 154, 0, 0);
    win.make_modal(true);

    let mut col = Flex::new(0, 0, 408, 196, None).column();
    col.set_margin(12);
    col.set_pad(10);

    let mut msg_box = Frame::default()
        .with_label(message)
        .with_align(Align::TopLeft | Align::Inside | Align::Wrap);
    msg_box.set_color(CELL_BG);
    msg_box.set_label_color(FG_COLOR);
    msg_box.set_label_font(Font::Helvetica);
    msg_box.set_label_size(fs);
    msg_box.set_frame(FrameType::BorderBox);

    let mut btn_row = Flex::default().row();
    let mut sp_l = Frame::default();
    sp_l.set_frame(FrameType::FlatBox);
    sp_l.set_color(WIN_BG);
    let mut ok_btn = make_primary_button("OK");
    let mut sp_r = Frame::default();
    sp_r.set_frame(FrameType::FlatBox);
    sp_r.set_color(WIN_BG);
    btn_row.fixed(&ok_btn, 96);
    btn_row.end();
    col.fixed(&btn_row, (fs + 20).max(32));

    col.end();
    win.resizable(&col);
    win.end();

    {
        let mut w = win.clone();
        ok_btn.set_callback(move |_| w.hide());
    }
    win.set_callback(|w| w.hide());

    win.show();
    while win.shown() {
        let _ = app::wait();
    }
}

pub fn ask_corrupted_recovery_modal(
    storage_file: &str,
    backup_file: &str,
    reason: &str,
) -> bool {
    let fs = ui_font_size();
    let confirmed = Rc::new(RefCell::new(false));

    let mut win = Window::default()
        .with_size(448, 266)
        .with_label(&format!("Corrupted {storage_file}"));
    win.set_color(WIN_BG);
    win.make_resizable(true);
    win.size_range(380, 224, 0, 0);
    win.make_modal(true);

    let mut col = Flex::new(0, 0, 448, 266, None).column();
    col.set_margin(12);
    col.set_pad(8);

    let mut hdr = Frame::default()
        .with_label(&format!("'{storage_file}' is corrupted and cannot be loaded:"))
        .with_align(Align::Left | Align::Inside);
    style_label(&mut hdr, Font::HelveticaBold, fs);
    col.fixed(&hdr, fs + 10);

    let mut err_box = Frame::default()
        .with_label(reason)
        .with_align(Align::TopLeft | Align::Inside | Align::Wrap);
    err_box.set_color(CELL_BG);
    err_box.set_label_color(FG_COLOR);
    err_box.set_label_font(Font::Helvetica);
    err_box.set_label_size(fs);
    err_box.set_frame(FrameType::BorderBox);

    let prompt_text = format!(
        "Create an empty '{storage_file}' from scratch?\nThe corrupted file will be renamed to '{backup_file}'."
    );
    let mut prompt = Frame::default()
        .with_label(&prompt_text)
        .with_align(Align::Left | Align::Inside | Align::Wrap);
    style_label(&mut prompt, Font::Helvetica, fs);
    prompt.set_label_color(MUTED_FG);
    col.fixed(&prompt, fs * 2 + 16);

    let mut btn_row = Flex::default().row();
    btn_row.set_pad(8);
    let mut spacer = Frame::default();
    spacer.set_frame(FrameType::FlatBox);
    spacer.set_color(WIN_BG);
    let mut no_btn = make_dark_button("No, Exit");
    let mut yes_btn = make_primary_button("Yes, Create Empty");
    btn_row.fixed(&no_btn, 114);
    btn_row.fixed(&yes_btn, 174);
    btn_row.end();
    col.fixed(&btn_row, (fs + 20).max(32));

    col.end();
    win.resizable(&col);
    win.end();

    {
        let mut w = win.clone();
        no_btn.set_callback(move |_| w.hide());
    }
    {
        let flag = Rc::clone(&confirmed);
        let mut w = win.clone();
        yes_btn.set_callback(move |_| {
            *flag.borrow_mut() = true;
            w.hide();
        });
    }
    win.set_callback(|w| w.hide());

    win.show();
    while win.shown() {
        let _ = app::wait();
    }

    let answer = *confirmed.borrow();
    answer
}
