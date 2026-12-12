use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    static SLIDE_TICK: RefCell<Option<gtk4::TickCallbackId>> = const { RefCell::new(None) };
    static SLIDE_GEN: Cell<u64> = const { Cell::new(0) };
}

fn slide_in(revealer: &gtk4::Revealer, edge: PanelEdge, final_margin: i32, dist: i32) {
    SLIDE_TICK.with(|slot| {
        if let Some(id) = slot.borrow_mut().take() {
            id.remove();
        }
    });
    let generation = SLIDE_GEN.with(|g| {
        let v = g.get() + 1;
        g.set(v);
        v
    });
    let span = super::motion::reveal_ms();
    let start_margin = -dist.max(1);
    let code = match edge {
        PanelEdge::Left => 0,
        PanelEdge::Right => 1,
        PanelEdge::Top => 2,
        PanelEdge::Bottom => 3,
    };
    let apply = move |rev: &gtk4::Revealer, m: i32| match code {
        0 => rev.set_margin_start(m),
        1 => rev.set_margin_end(m),
        2 => rev.set_margin_top(m),
        _ => rev.set_margin_bottom(m),
    };
    if span == 0 || dist <= 0 {
        apply(revealer, final_margin);
        return;
    }
    apply(revealer, start_margin);
    let rev = revealer.clone();
    let t0 = Rc::new(Cell::new(0i64));
    let t0c = t0.clone();
    let id = revealer.add_tick_callback(move |_, _| {
        let now = super::motion::now_ms();
        if t0c.get() == 0 {
            t0c.set(now);
        }
        let p = ((now - t0c.get()) as f64 / span as f64).clamp(0.0, 1.0);
        if p >= 1.0 {
            apply(&rev, final_margin);
            if SLIDE_GEN.with(|g| g.get()) == generation {
                SLIDE_TICK.with(|slot| {
                    slot.borrow_mut().take();
                });
            }
            gtk4::glib::ControlFlow::Break
        } else {
            let m = start_margin
                + ((final_margin - start_margin) as f64 * super::motion::ease_out_cubic(p)).round()
                    as i32;
            apply(&rev, m);
            gtk4::glib::ControlFlow::Continue
        }
    });
    SLIDE_TICK.with(|slot| *slot.borrow_mut() = Some(id));
}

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

fn edge_from_qml_text(text: &str) -> Option<PanelEdge> {
    let has = |edge: &str| {
        text.contains(&format!("{edge}: true")) || text.contains(&format!("{edge}:true"))
    };
    let (top, bottom, left, right) = (has("top"), has("bottom"), has("left"), has("right"));
    match (top, bottom, left, right) {
        (true, false, _, _) => Some(PanelEdge::Top),
        (false, true, _, _) => Some(PanelEdge::Bottom),
        (_, _, true, false) => Some(PanelEdge::Left),
        (_, _, false, true) => Some(PanelEdge::Right),
        _ => None,
    }
}

fn quickshell_hint_edge() -> Option<PanelEdge> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|home| std::path::PathBuf::from(home).join(".config"))
        })?
        .join("quickshell");
    let mut files = Vec::new();
    let mut stack = vec![(base, 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < 3 {
                    stack.push((path, depth + 1));
                }
            } else if path.extension().is_some_and(|e| e == "qml") {
                files.push(path);
            }
        }
    }
    files.sort();
    files.iter().find_map(|f| {
        std::fs::read_to_string(f)
            .ok()
            .and_then(|text| edge_from_qml_text(&text))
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

struct MonitorInfo {
    geo: (i32, i32, i32, i32),
    area: (i32, i32, i32, i32),
}

fn monitor_for(hint: Option<&PanelHint>, pos: Option<(i32, i32)>) -> Option<MonitorInfo> {
    let display = gtk4::gdk::Display::default()?;
    let monitors = display.monitors();
    struct Entry {
        geo: (i32, i32, i32, i32),
        area: (i32, i32, i32, i32),
        connector: Option<String>,
    }
    let mut entries: Vec<Entry> = Vec::new();
    for i in 0..monitors.n_items() {
        let Some(obj) = monitors.item(i) else {
            continue;
        };
        let Ok(m) = obj.downcast::<gtk4::gdk::Monitor>() else {
            continue;
        };
        let g = m.geometry();
        let geo = (g.x(), g.y(), g.width(), g.height());
        let area = geo;
        entries.push(Entry {
            geo,
            area,
            connector: m.connector().map(|c| c.to_string()),
        });
    }
    let view: Vec<(i32, i32, i32, i32, Option<&str>)> = entries
        .iter()
        .map(|e| (e.geo.0, e.geo.1, e.geo.2, e.geo.3, e.connector.as_deref()))
        .collect();
    let idx = pick_monitor_index(&view, hint.and_then(|h| h.output.as_deref()), pos)?;
    let entry = &entries[idx];
    Some(MonitorInfo {
        geo: entry.geo,
        area: entry.area,
    })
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

fn decide_edge(
    local: bool,
    pos: Option<(i32, i32)>,
    geo: (i32, i32, i32, i32),
    area: (i32, i32, i32, i32),
    hint: Option<PanelEdge>,
) -> PanelEdge {
    if local {
        return hint.unwrap_or(PanelEdge::Top);
    }
    let Some((x, y)) = pos else {
        return hint.unwrap_or(PanelEdge::Top);
    };
    let (mon_x, mon_y, mon_w, mon_h) = geo;
    let (a_x, a_y, a_w, a_h) = area;
    let rel_x = x - mon_x;
    let rel_y = y - mon_y;
    let area_x = a_x - mon_x;
    let area_y = a_y - mon_y;
    if rel_x < area_x {
        return PanelEdge::Left;
    }
    if rel_x >= area_x + a_w {
        return PanelEdge::Right;
    }
    if rel_y < area_y {
        return PanelEdge::Top;
    }
    if rel_y >= area_y + a_h {
        return PanelEdge::Bottom;
    }
    let d_left = rel_x;
    let d_right = mon_w - rel_x;
    let d_top = rel_y;
    let d_bottom = mon_h - rel_y;
    let side = if d_left <= 128 {
        Some(PanelEdge::Left)
    } else if d_right <= 128 {
        Some(PanelEdge::Right)
    } else {
        None
    };
    let horiz = if d_top <= 48 {
        Some(PanelEdge::Top)
    } else if d_bottom <= 48 {
        Some(PanelEdge::Bottom)
    } else {
        None
    };
    match (side, horiz) {
        (Some(s), Some(h)) => {
            let d_side = match s {
                PanelEdge::Left => d_left,
                _ => d_right,
            };
            let d_horiz = match h {
                PanelEdge::Top => d_top,
                _ => d_bottom,
            };
            if d_horiz < d_side { h } else { s }
        }
        (Some(s), None) => s,
        (None, Some(h)) => h,
        (None, None) => {
            if rel_y >= mon_h * 2 / 3 {
                PanelEdge::Bottom
            } else {
                PanelEdge::Top
            }
        }
    }
}

fn clamp_centered(center: i32, size: i32, area_start: i32, area_len: i32) -> i32 {
    if size <= 0 || area_len <= size {
        return area_start;
    }
    (center - size / 2).clamp(area_start, area_start + area_len - size)
}

fn place(revealer: &gtk4::Revealer, pos: Option<(i32, i32)>, card_w: i32, card_h: i32) {
    let hint = panel_hint();
    let Some(info) = monitor_for(hint.as_ref(), pos) else {
        tracing::warn!("no monitor found; skipping popup placement");
        revealer.set_margin_start(0);
        revealer.set_margin_end(0);
        revealer.set_margin_top(0);
        revealer.set_margin_bottom(0);
        revealer.set_halign(gtk4::Align::Center);
        revealer.set_valign(gtk4::Align::Center);
        return;
    };
    let (mon_x, mon_y, mon_w, mon_h) = info.geo;
    let local_probe = looks_panel_local(pos);
    let (mut inset_l, mut inset_r, mut inset_t, mut inset_b) = (0, 0, 0, 0);
    if !local_probe && let Some((x, y)) = pos {
        let rel_x = x - mon_x;
        let rel_y = y - mon_y;
        if rel_x <= 128 {
            inset_l = rel_x + 20;
        }
        if rel_x > mon_w - 128 {
            inset_r = mon_w - rel_x + 20;
        }
        if rel_y < 48 {
            inset_t = rel_y + 20;
        }
        if rel_y > mon_h - 48 {
            inset_b = mon_h - rel_y + 20;
        }
    }
    let area_x = inset_l;
    let area_y = inset_t;
    let area_w = (mon_w - inset_l - inset_r).max(0);
    let area_h = (mon_h - inset_t - inset_b).max(0);
    let right_inset = inset_r;
    let bottom_inset = inset_b;
    let scale = output_scale_for_x(pos.map(|(x, _)| x));
    let w = if card_w > 0 {
        card_w
    } else {
        (super::POPUP_W as f64 / scale as f64).ceil() as i32
    };
    let w = if area_w > 0 { w.min(area_w) } else { w };
    let local = looks_panel_local(pos);
    let local_like = local || pos.is_some_and(|(x, y)| (0..=64).contains(&y) && x > 160);
    let effective_pos = if pos == Some((0, 0)) { None } else { pos };
    let edge_hint = hint.as_ref().map(|h| h.edge).or_else(quickshell_hint_edge);
    let edge = decide_edge(local_like, effective_pos, info.geo, info.area, edge_hint);
    let margin = hint.as_ref().map(|h| h.margin).unwrap_or(6);

    revealer.set_margin_start(0);
    revealer.set_margin_end(0);
    revealer.set_margin_top(0);
    revealer.set_margin_bottom(0);

    match edge {
        PanelEdge::Top | PanelEdge::Bottom => {
            match effective_pos {
                Some((x, _)) => {
                    let left = clamp_centered(x - mon_x, w, area_x, area_w);
                    revealer.set_halign(gtk4::Align::Start);
                    revealer.set_margin_start(left);
                }
                _ => {
                    revealer.set_halign(gtk4::Align::End);
                    revealer.set_margin_end(right_inset + margin);
                }
            }
            let vert_gap = match effective_pos {
                Some((_, y)) => {
                    let g = if edge == PanelEdge::Top {
                        (y - mon_y) + 20
                    } else if local_like {
                        y + 20
                    } else {
                        (mon_h - (y - mon_y)) + 20
                    }
                    .max(0);
                    if card_h > 0 {
                        g.min((mon_h - card_h).max(0))
                    } else {
                        g
                    }
                }
                _ => {
                    if edge == PanelEdge::Top {
                        area_y.max(44)
                    } else {
                        bottom_inset.max(44)
                    }
                }
            };
            if edge == PanelEdge::Top {
                revealer.set_valign(gtk4::Align::Start);
                revealer.set_margin_top(vert_gap);
            } else {
                revealer.set_valign(gtk4::Align::End);
                revealer.set_margin_bottom(vert_gap);
            }
            slide_in(revealer, edge, vert_gap, card_h);
        }
        PanelEdge::Left | PanelEdge::Right => {
            let side_gap = match pos {
                Some((x, _)) if !local => {
                    if edge == PanelEdge::Left {
                        (x - mon_x) + 20
                    } else {
                        (mon_w - (x - mon_x)) + 20
                    }
                }
                _ => margin,
            };
            if edge == PanelEdge::Left {
                revealer.set_halign(gtk4::Align::Start);
                revealer.set_margin_start(side_gap);
            } else {
                revealer.set_halign(gtk4::Align::End);
                revealer.set_margin_end(side_gap);
            }
            slide_in(revealer, edge, side_gap, w);
            match effective_pos {
                Some((_, y)) => {
                    let top = clamp_centered(y - mon_y, card_h, area_y, area_h);
                    revealer.set_valign(gtk4::Align::Start);
                    revealer.set_margin_top(top);
                }
                _ => {
                    revealer.set_valign(gtk4::Align::Start);
                    revealer.set_margin_top(area_y + margin);
                }
            }
        }
    }

    tracing::debug!(
        x = ?pos,
        mon_x,
        mon_y,
        mon_w,
        mon_h,
        area = ?info.area,
        w,
        card_h,
        local,
        edge = ?edge,
        margin,
        "popup placed"
    );
}

fn purge_allocator_arenas() {
    use tikv_jemalloc_ctl::{Access, AsName};
    let nn: u32 = b"arenas.narenas\0".name().read().unwrap_or(0);
    for i in 0..nn {
        let pg = format!("arena.{i}.purge\0");
        let _ = pg.as_bytes().name().write(0u64);
    }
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
                purge_allocator_arenas();
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::{PanelEdge, clamp_centered, decide_edge, edge_from_qml_text, pick_monitor_index};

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
    fn right_panel_icon_any_height_is_right_edge() {
        let geo = (0, 0, 1920, 1080);
        let area = (0, 0, 1856, 1080);
        assert_eq!(
            decide_edge(false, Some((1828, 896)), geo, geo, None),
            PanelEdge::Right
        );
        assert_eq!(
            decide_edge(false, Some((1888, 950)), geo, area, None),
            PanelEdge::Right
        );
        assert_eq!(
            decide_edge(false, Some((1888, 60)), geo, area, None),
            PanelEdge::Right
        );
        assert_eq!(
            decide_edge(false, Some((30, 1000)), geo, (64, 0, 1856, 1080), None),
            PanelEdge::Left
        );
    }

    #[test]
    fn top_and_bottom_panel_icons() {
        let geo = (0, 0, 1920, 1080);
        assert_eq!(
            decide_edge(false, Some((900, 20)), geo, (0, 40, 1920, 1040), None),
            PanelEdge::Top
        );
        assert_eq!(
            decide_edge(false, Some((900, 1060)), geo, (0, 0, 1920, 1040), None),
            PanelEdge::Bottom
        );
        assert_eq!(
            decide_edge(false, Some((900, 500)), geo, geo, None),
            PanelEdge::Top
        );
        assert_eq!(
            decide_edge(false, Some((1800, 20)), geo, geo, None),
            PanelEdge::Top
        );
    }

    #[test]
    fn local_coords_use_hint() {
        let geo = (0, 0, 1920, 1080);
        assert_eq!(
            decide_edge(true, Some((24, 40)), geo, geo, Some(PanelEdge::Right)),
            PanelEdge::Right
        );
        assert_eq!(decide_edge(true, None, geo, geo, None), PanelEdge::Top);
    }

    #[test]
    fn clamp_centered_stays_in_area() {
        assert_eq!(clamp_centered(1888, 425, 0, 1856), 1856 - 425);
        assert_eq!(clamp_centered(960, 425, 0, 1856), 960 - 212);
        assert_eq!(clamp_centered(950, 530, 0, 1080), 1080 - 530);
        assert_eq!(clamp_centered(500, 2000, 10, 1000), 10);
        assert_eq!(clamp_centered(500, 0, 10, 1000), 10);
    }

    #[test]
    fn qml_anchor_text_detects_bar_edge() {
        assert_eq!(
            edge_from_qml_text("anchors { top: true; left: true; right: true }"),
            Some(PanelEdge::Top)
        );
        assert_eq!(
            edge_from_qml_text("anchors { bottom: true; left: true }"),
            Some(PanelEdge::Bottom)
        );
        assert_eq!(
            edge_from_qml_text("anchors { right: true; top: true; bottom: true }"),
            Some(PanelEdge::Right)
        );
        assert_eq!(edge_from_qml_text("anchors { }"), None);
        assert_eq!(edge_from_qml_text("top: true bottom: true"), None);
    }

    #[test]
    fn hint_then_first_fallback() {
        assert_eq!(pick_monitor_index(&mons(), Some("DP-1"), None), Some(1));
        assert_eq!(pick_monitor_index(&mons(), Some("nope"), None), Some(0));
        assert_eq!(pick_monitor_index(&mons(), None, None), Some(0));
        assert_eq!(pick_monitor_index(&[], None, Some((0, 0))), None);
    }
}
