use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

pub(crate) fn open_editor_checked() -> bool {
    match std::process::Command::new("nm-connection-editor")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(e) => {
            tracing::warn!("could not launch nm-connection-editor: {e}");
            false
        }
    }
}

pub(crate) fn open_editor() {
    let _ = open_editor_checked();
}

pub(crate) fn open_url(url: &str) {
    match std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => {
            tracing::warn!("could not launch xdg-open: {e}");
        }
    }
}

pub(crate) fn output_scale_for_x(x: Option<i32>) -> i32 {
    let Some(display) = gtk4::gdk::Display::default() else {
        return 1;
    };
    let monitors = display.monitors();
    let mut first: Option<i32> = None;
    for i in 0..monitors.n_items() {
        let Some(obj) = monitors.item(i) else {
            continue;
        };
        let Ok(m) = obj.downcast::<gtk4::gdk::Monitor>() else {
            continue;
        };
        if first.is_none() {
            first = Some(m.scale_factor().max(1));
        }
        if let Some(x) = x {
            let g = m.geometry();
            if x >= g.x() && x < g.x() + g.width() {
                return m.scale_factor().max(1);
            }
        }
    }
    first.unwrap_or(1)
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
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|home| std::path::PathBuf::from(home).join(".config"))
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
        margin: margin.saturating_add(4).max(6),
        output,
    })
}

fn pick_monitor_index(
    monitors: &[(i32, i32, i32, i32, Option<&str>)],
    hint_output: Option<&str>,
    pos: Option<(i32, i32)>,
) -> Option<usize> {
    if let Some((x, _)) = pos
        && let Some(i) = monitors
            .iter()
            .position(|(mx, _, mw, _, _)| x >= *mx && x < *mx + *mw)
    {
        return Some(i);
    }
    if let Some(name) = hint_output
        && let Some(i) = monitors.iter().position(|m| m.4 == Some(name))
    {
        return Some(i);
    }
    if monitors.is_empty() { None } else { Some(0) }
}

fn monitor_for(hint: Option<&PanelHint>, pos: Option<(i32, i32)>) -> Option<(i32, i32, i32, i32)> {
    let display = gtk4::gdk::Display::default()?;
    let monitors = display.monitors();
    let mut entries: Vec<(i32, i32, i32, i32, Option<String>)> = Vec::new();
    for i in 0..monitors.n_items() {
        let Some(obj) = monitors.item(i) else {
            continue;
        };
        let Ok(m) = obj.downcast::<gtk4::gdk::Monitor>() else {
            continue;
        };
        let g = m.geometry();
        entries.push((
            g.x(),
            g.y(),
            g.width(),
            g.height(),
            m.connector().map(|c| c.to_string()),
        ));
    }
    let view: Vec<(i32, i32, i32, i32, Option<&str>)> = entries
        .iter()
        .map(|(x, y, w, h, c)| (*x, *y, *w, *h, c.as_deref()))
        .collect();
    let idx = pick_monitor_index(&view, hint.and_then(|h| h.output.as_deref()), pos)?;
    let (x, y, w, h, _) = entries[idx].clone();
    Some((x, y, w, h))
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
        revealer.set_margin_start(0);
        revealer.set_margin_end(0);
        revealer.set_margin_top(0);
        revealer.set_margin_bottom(0);
        revealer.set_halign(gtk4::Align::Center);
        revealer.set_valign(gtk4::Align::Center);
        return;
    };
    let scale = output_scale_for_x(pos.map(|(x, _)| x));
    let w = if card_w > 0 {
        card_w
    } else {
        (super::POPUP_W as f64 / scale as f64).ceil() as i32
    };
    let w = if mon_w > 0 { w.min(mon_w) } else { w };
    let room = (mon_w - w).max(0);
    let local = looks_panel_local(pos);
    let edge = match (local, pos) {
        (false, Some((x, y))) => {
            let rel_x = x - mon_x;
            let rel_y = y - mon_y;
            let mid_y = rel_y > mon_h / 4 && rel_y < mon_h * 3 / 4;
            if mid_y && rel_x < 48 {
                PanelEdge::Left
            } else if mid_y && rel_x > mon_w - 48 {
                PanelEdge::Right
            } else if rel_y >= mon_h * 2 / 3 {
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
                revealer.set_margin_top(0);
            } else {
                revealer.set_valign(gtk4::Align::End);
                revealer.set_margin_bottom(0);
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
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::pick_monitor_index;

    fn mons() -> Vec<(i32, i32, i32, i32, Option<&'static str>)> {
        vec![
            (0, 0, 1920, 1080, Some("HDMI-A-1")),
            (1920, 0, 1920, 1080, Some("DP-1")),
        ]
    }

    #[test]
    fn position_wins_over_hint() {
        assert_eq!(
            pick_monitor_index(&mons(), Some("DP-1"), Some((100, 5))),
            Some(0)
        );
        assert_eq!(
            pick_monitor_index(&mons(), Some("DP-1"), Some((2000, 5))),
            Some(1)
        );
    }

    #[test]
    fn boundary_x_belongs_to_right_monitor() {
        assert_eq!(pick_monitor_index(&mons(), None, Some((1920, 0))), Some(1));
        assert_eq!(pick_monitor_index(&mons(), None, Some((1919, 0))), Some(0));
    }

    #[test]
    fn hint_then_first_fallback() {
        assert_eq!(pick_monitor_index(&mons(), Some("DP-1"), None), Some(1));
        assert_eq!(pick_monitor_index(&mons(), Some("nope"), None), Some(0));
        assert_eq!(pick_monitor_index(&mons(), None, None), Some(0));
        assert_eq!(pick_monitor_index(&[], None, Some((0, 0))), None);
    }
}
