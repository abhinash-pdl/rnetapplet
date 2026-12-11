use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

unsafe extern "C" {
    fn malloc_trim(pad: usize) -> i32;
}

pub(crate) fn trim_memory() {
    unsafe { malloc_trim(0) };
}

pub(crate) fn open_editor() {
    if let Err(e) = std::process::Command::new("nm-connection-editor").spawn() {
        tracing::warn!("could not launch nm-connection-editor: {e}");
    }
}

pub(crate) fn open_url(url: &str) {
    if let Err(e) = std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        tracing::warn!("could not launch xdg-open: {e}");
    }
}

pub(crate) fn output_scale_for_x(x: Option<i32>) -> i32 {
    let Some(display) = gtk4::gdk::Display::default() else {
        return 1;
    };
    let monitors = display.monitors();
    let mut first = 1;
    for i in 0..monitors.n_items() {
        let Some(obj) = monitors.item(i) else {
            continue;
        };
        let Ok(m) = obj.downcast::<gtk4::gdk::Monitor>() else {
            continue;
        };
        if i == 0 {
            first = m.scale_factor().max(1);
        }
        if let Some(x) = x {
            let g = m.geometry();
            if x >= g.x() && x <= g.x() + g.width() {
                return m.scale_factor().max(1);
            }
        }
    }
    first
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelEdge {
    Top,
    Bottom,
    Left,
    Right,
}

struct PanelHint {
    edge: PanelEdge,
    margin: i32,
    output: Option<String>,
}

fn cosmic_panel_dir() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
        })?;
    Some(base.join("cosmic/com.system76.CosmicPanel.Panel/v1"))
}

fn unquote(text: &str) -> &str {
    text.trim().trim_matches('"')
}

fn panel_hint() -> Option<PanelHint> {
    let dir = cosmic_panel_dir()?;
    let anchor = std::fs::read_to_string(dir.join("anchor")).ok()?;
    let edge = match unquote(&anchor) {
        "Bottom" => PanelEdge::Bottom,
        "Left" => PanelEdge::Left,
        "Right" => PanelEdge::Right,
        _ => PanelEdge::Top,
    };
    let margin = std::fs::read_to_string(dir.join("margin"))
        .ok()
        .and_then(|m| unquote(&m).parse::<i32>().ok())
        .unwrap_or(4);
    let output = std::fs::read_to_string(dir.join("output"))
        .ok()
        .map(|o| unquote(&o).to_string())
        .filter(|o| o != "All" && !o.is_empty());
    Some(PanelHint {
        edge,
        margin: (margin + 4).max(6),
        output,
    })
}

fn monitor_for(hint: Option<&PanelHint>, pos: Option<(i32, i32)>) -> Option<(i32, i32, i32, i32)> {
    let display = gtk4::gdk::Display::default()?;
    let monitors = display.monitors();
    let mut fallback = None;
    for i in 0..monitors.n_items() {
        let Some(obj) = monitors.item(i) else {
            continue;
        };
        let Ok(m) = obj.downcast::<gtk4::gdk::Monitor>() else {
            continue;
        };
        let g = m.geometry();
        let tuple = (g.x(), g.y(), g.width(), g.height());
        if fallback.is_none() {
            fallback = Some(tuple);
        }
        if let Some(name) = hint.and_then(|h| h.output.as_deref())
            && m.connector().is_some_and(|c| c.as_str() == name)
        {
            return Some(tuple);
        }
        if let Some((x, _)) = pos
            && x >= g.x()
            && x <= g.x() + g.width()
        {
            return Some(tuple);
        }
    }
    fallback
}

fn looks_panel_local(pos: Option<(i32, i32)>) -> bool {
    pos.is_none_or(|(x, y)| x.abs() <= 160 && y.abs() <= 160)
}

pub(crate) fn place_near(revealer: &gtk4::Revealer, x: i32, y: i32, card_w: i32, card_h: i32) {
    place(revealer, Some((x, y)), card_w, card_h);
}

pub(crate) fn place_default(revealer: &gtk4::Revealer, card_w: i32, card_h: i32) {
    place(revealer, None, card_w, card_h);
}

fn place(revealer: &gtk4::Revealer, pos: Option<(i32, i32)>, card_w: i32, card_h: i32) {
    let hint = panel_hint();
    let Some((mon_x, mon_y, mon_w, mon_h)) = monitor_for(hint.as_ref(), pos) else {
        tracing::warn!("no monitor found; skipping popup placement");
        return;
    };
    let scale = output_scale_for_x(pos.map(|(x, _)| x));
    let w = if card_w > 0 {
        card_w
    } else {
        (super::POPUP_W as f64 / scale as f64).ceil() as i32
    };
    let room = (mon_w - w).max(0);
    let local = looks_panel_local(pos);
    let edge = match (local, pos) {
        (false, Some((_, y))) => {
            if y - mon_y >= mon_h * 2 / 3 {
                PanelEdge::Bottom
            } else {
                PanelEdge::Top
            }
        }
        _ => hint.as_ref().map(|h| h.edge).unwrap_or(PanelEdge::Top),
    };
    let margin = hint.as_ref().map(|h| h.margin).unwrap_or(6);

    revealer.set_margin_start(0);
    revealer.set_margin_end(0);
    revealer.set_margin_top(0);
    revealer.set_margin_bottom(0);

    match edge {
        PanelEdge::Top | PanelEdge::Bottom => {
            match pos {
                Some((x, _)) if !local => {
                    let gap = margin.min(room / 2);
                    let max_left = (mon_w - w - gap).max(gap);
                    let left = (x - mon_x - w / 2).clamp(gap, max_left);
                    revealer.set_halign(gtk4::Align::Start);
                    revealer.set_margin_start(left);
                }
                _ => {
                    revealer.set_halign(gtk4::Align::End);
                    revealer.set_margin_end(margin);
                }
            }
            if edge == PanelEdge::Top {
                revealer.set_valign(gtk4::Align::Start);
            } else {
                revealer.set_valign(gtk4::Align::End);
            }
        }
        PanelEdge::Left | PanelEdge::Right => {
            revealer.set_valign(gtk4::Align::Start);
            revealer.set_margin_top(margin);
            if edge == PanelEdge::Left {
                revealer.set_halign(gtk4::Align::Start);
            } else {
                revealer.set_halign(gtk4::Align::End);
            }
        }
    }

    tracing::debug!(
        x = ?pos,
        mon_x,
        mon_y,
        mon_w,
        mon_h,
        w,
        card_h,
        local,
        edge = ?edge,
        margin,
        "popup placed"
    );
}

pub(crate) fn hide_popup(
    window: &gtk4::ApplicationWindow,
    outer: &gtk4::Revealer,
    size: &crate::ui::motion::SizeAnim,
    visible: &Rc<Cell<bool>>,
    hide_gen: &Rc<Cell<u64>>,
) {
    visible.set(false);
    let g = hide_gen.get() + 1;
    hide_gen.set(g);

    size.stop();
    let seen = hide_gen.clone();
    let outer_c = outer.clone();
    gtk4::glib::timeout_add_local_once(
        std::time::Duration::from_millis(crate::ui::motion::CLOSE_DELAY_MS as u64),
        move || {
            if seen.get() == g {
                outer_c.set_reveal_child(false);
            }
        },
    );
    let seen = hide_gen.clone();
    let window = window.clone();
    gtk4::glib::timeout_add_local_once(
        std::time::Duration::from_millis(
            (crate::ui::motion::CLOSE_DELAY_MS + crate::ui::motion::REVEAL_MS) as u64,
        ),
        move || {
            if seen.get() == g {
                window.set_visible(false);
                trim_memory();
            }
        },
    );
    let seen = hide_gen.clone();
    gtk4::glib::timeout_add_local_once(
        std::time::Duration::from_millis(
            (crate::ui::motion::CLOSE_DELAY_MS + crate::ui::motion::REVEAL_MS + 2500) as u64,
        ),
        move || {
            if seen.get() == g {
                trim_memory();
            }
        },
    );
}
