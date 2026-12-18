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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AlongAxis {
    Start,
    End,
    Center,
}

struct PanelHint {
    edge: PanelEdge,
    margin: i32,
    output: Option<String>,
    thickness: i32,
    along: AlongAxis,
}

fn config_base() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|home| std::path::PathBuf::from(home).join(".config"))
        })?;
    Some(base)
}

fn edge_from_str(text: &str) -> Option<PanelEdge> {
    match text.trim().trim_matches('"').to_ascii_lowercase().as_str() {
        "top" => Some(PanelEdge::Top),
        "bottom" => Some(PanelEdge::Bottom),
        "left" => Some(PanelEdge::Left),
        "right" => Some(PanelEdge::Right),
        _ => None,
    }
}

fn cosmic_panel_dir() -> Option<std::path::PathBuf> {
    Some(config_base()?.join("cosmic/com.system76.CosmicPanel.Panel/v1"))
}

fn user_panel_hint_from_text(text: &str) -> Option<PanelHint> {
    let mut hint = PanelHint {
        edge: PanelEdge::Top,
        margin: 8,
        output: None,
        thickness: 0,
        along: AlongAxis::End,
    };
    let mut have_edge = false;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        match key.trim().to_ascii_lowercase().as_str() {
            "edge" => {
                hint.edge = edge_from_str(value)?;
                have_edge = true;
            }
            "margin" => {
                if let Ok(m) = value.parse::<i32>() {
                    hint.margin = m.clamp(0, 64);
                }
            }
            "thickness" | "height" => {
                if let Ok(t) = value.parse::<i32>() {
                    hint.thickness = t.clamp(0, 160);
                }
            }
            "along" => {
                hint.along = match value.to_ascii_lowercase().as_str() {
                    "start" | "left" | "top" => AlongAxis::Start,
                    "center" | "centre" => AlongAxis::Center,
                    _ => AlongAxis::End,
                };
            }
            "output" if !value.is_empty() && value != "All" => {
                hint.output = Some(value.to_string());
            }
            _ => {}
        }
    }
    have_edge.then_some(hint)
}

fn user_panel_hint() -> Option<PanelHint> {
    let path = config_base()?.join("rnetapplet/panel");
    user_panel_hint_from_text(&std::fs::read_to_string(path).ok()?)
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
        thickness: 0,
        along: AlongAxis::End,
    })
}

fn waybar_quoted_after(text: &str, key: &str) -> Option<String> {
    let at = text.find(&format!("\"{key}\""))?;
    let rest = &text[at..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn waybar_number_after(text: &str, key: &str) -> Option<i32> {
    let at = text.find(&format!("\"{key}\""))?;
    let rest = &text[at..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<i32>().ok()
}

fn waybar_list_has(text: &str, key: &str) -> bool {
    let Some(at) = text.find(&format!("\"{key}\"")) else {
        return false;
    };
    let rest = &text[at..];
    let Some(open) = rest.find('[') else {
        return false;
    };
    let Some(close) = rest[open..].find(']') else {
        return false;
    };
    rest[open..open + close].contains("tray")
}

fn panel_hint_from_waybar_text(text: &str) -> PanelHint {
    let edge = waybar_quoted_after(text, "position")
        .and_then(|value| edge_from_str(&value))
        .unwrap_or(PanelEdge::Top);
    let thickness = waybar_number_after(text, "height")
        .filter(|height| (10..=200).contains(height))
        .unwrap_or(0);
    let along = if waybar_list_has(text, "modules-left") {
        AlongAxis::Start
    } else if waybar_list_has(text, "modules-center") {
        AlongAxis::Center
    } else {
        AlongAxis::End
    };
    PanelHint {
        edge,
        margin: 8,
        output: None,
        thickness,
        along,
    }
}

fn waybar_panel_hint() -> Option<PanelHint> {
    let base = config_base()?.join("waybar");
    for name in ["config.jsonc", "config.json", "config"] {
        if let Ok(text) = std::fs::read_to_string(base.join(name)) {
            return Some(panel_hint_from_waybar_text(&text));
        }
    }
    None
}

fn json_edge(value: &serde_json::Value) -> Option<PanelEdge> {
    value.as_str().and_then(edge_from_str)
}

fn bar_thickness(obj: &serde_json::Value) -> i32 {
    for key in ["height", "thickness", "barHeight", "bar_height"] {
        if let Some(t) = obj.get(key).and_then(serde_json::Value::as_i64)
            && (16..=128).contains(&t)
        {
            return t as i32;
        }
    }
    0
}

fn edge_from_bar_obj(obj: &serde_json::Value) -> Option<(PanelEdge, i32)> {
    obj.as_object()?;
    let thickness = bar_thickness(obj);
    if let Some(edge) = obj.get("position").and_then(json_edge) {
        return Some((edge, thickness));
    }
    if let Some(edge) = obj.get("edge").and_then(json_edge) {
        return Some((edge, thickness));
    }
    let vertical = obj.get("vertical").and_then(serde_json::Value::as_bool);
    let bottom = obj.get("bottom").and_then(serde_json::Value::as_bool);
    let edge = match (vertical, bottom) {
        (Some(true), Some(true)) => PanelEdge::Right,
        (Some(true), _) => PanelEdge::Left,
        (Some(false), Some(true)) => PanelEdge::Bottom,
        (Some(false), _) => PanelEdge::Top,
        (None, Some(true)) => PanelEdge::Bottom,
        (None, Some(false)) => PanelEdge::Top,
        (None, None) => return None,
    };
    Some((edge, thickness))
}

fn shell_hint_from_json(value: &serde_json::Value) -> Option<PanelHint> {
    let obj = value.as_object()?;
    let hint = |edge: PanelEdge, thickness: i32| PanelHint {
        edge,
        margin: 8,
        output: None,
        thickness,
        along: AlongAxis::End,
    };
    if let Some(bar) = obj.get("bar")
        && let Some((edge, thickness)) = edge_from_bar_obj(bar)
    {
        return Some(hint(edge, thickness));
    }
    let family = obj
        .get("panelFamily")
        .and_then(serde_json::Value::as_str)
        .map(str::to_ascii_lowercase);
    let sections: &[&str] = match family.as_deref() {
        Some("waffle" | "waffles") => &["waffles", "waffle"],
        Some("iris") => &["iris"],
        Some("nihil") => &["nihil"],
        _ => &["material"],
    };
    for name in sections {
        if let Some(bar) = obj.get(*name).and_then(|s| s.get("bar"))
            && let Some((edge, thickness)) = edge_from_bar_obj(bar)
        {
            return Some(hint(edge, thickness));
        }
    }
    for section in obj.values() {
        let Some(bar) = section.get("bar") else {
            continue;
        };
        if let Some(edge) = bar.get("position").and_then(json_edge) {
            return Some(hint(edge, bar_thickness(bar)));
        }
        if let Some(edge) = bar.get("edge").and_then(json_edge) {
            return Some(hint(edge, bar_thickness(bar)));
        }
    }
    if let Some(edge) = obj.get("barPosition").and_then(json_edge) {
        return Some(hint(edge, 0));
    }
    None
}

fn collect_files(base: &std::path::Path, ext: &str) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![(base.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                if depth < 3 && name != "node_modules" && !name.starts_with('.') {
                    stack.push((path, depth + 1));
                }
            } else if path.extension().is_some_and(|e| e == ext) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

fn shell_panel_hint_from_file(path: &std::path::Path) -> Option<PanelHint> {
    if std::fs::metadata(path).map(|m| m.len()).unwrap_or(u64::MAX) > 2_000_000 {
        return None;
    }
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    shell_hint_from_json(&value)
}

fn shell_panel_hint() -> Option<PanelHint> {
    let base = config_base()?;
    let direct = [
        base.join("inir/config.json"),
        base.join("illogical-impulse/config.json"),
        base.join("noctalia/settings.json"),
        base.join("DankMaterialShell/settings.json"),
    ];
    for path in &direct {
        if let Some(hint) = shell_panel_hint_from_file(path) {
            return Some(hint);
        }
    }
    for path in collect_files(&base.join("quickshell"), "json") {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !matches!(
            name,
            "config.json" | "settings.json" | "state.json" | "shell.json"
        ) {
            continue;
        }
        if let Some(hint) = shell_panel_hint_from_file(&path) {
            return Some(hint);
        }
    }
    quickshell_hint_edge().map(|edge| PanelHint {
        edge,
        margin: 8,
        output: None,
        thickness: 0,
        along: AlongAxis::End,
    })
}

fn edge_from_qml_text(text: &str) -> Option<PanelEdge> {
    let has = |edge: &str| {
        text.contains(&format!("{edge}: true")) || text.contains(&format!("{edge}:true"))
    };
    let (top, bottom, left, right) = (has("top"), has("bottom"), has("left"), has("right"));
    let anchored = match (top, bottom, left, right) {
        (true, false, _, _) => Some(PanelEdge::Top),
        (false, true, _, _) => Some(PanelEdge::Bottom),
        (_, _, true, false) => Some(PanelEdge::Left),
        (_, _, false, true) => Some(PanelEdge::Right),
        _ => None,
    };
    if anchored.is_some() {
        return anchored;
    }
    let named: [(PanelEdge, &str, &str); 4] = [
        (PanelEdge::Top, "top", "Top"),
        (PanelEdge::Bottom, "bottom", "Bottom"),
        (PanelEdge::Left, "left", "Left"),
        (PanelEdge::Right, "right", "Right"),
    ];
    let mut found: Option<PanelEdge> = None;
    for (edge, lower, upper) in named {
        let hits = [
            format!("position: \"{lower}\""),
            format!("position:\"{lower}\""),
            format!("position = \"{lower}\""),
            format!("barPosition: \"{lower}\""),
            format!("barPosition:\"{lower}\""),
            format!("ScreenEdge.{upper}"),
            format!("Edges.{upper}"),
        ]
        .iter()
        .any(|pattern| text.contains(pattern.as_str()));
        if !hits {
            continue;
        }
        if found.is_some_and(|previous| previous != edge) {
            return None;
        }
        found = Some(edge);
    }
    found
}

fn quickshell_hint_edge() -> Option<PanelEdge> {
    let base = config_base()?.join("quickshell");
    collect_files(&base, "qml").iter().find_map(|f| {
        std::fs::read_to_string(f)
            .ok()
            .and_then(|text| edge_from_qml_text(&text))
    })
}

fn item_local_unknown(pos: Option<(i32, i32)>) -> bool {
    pos.is_some_and(|(x, y)| x.abs() <= 64 && y.abs() <= 64)
}

fn is_panel_local(pos: Option<(i32, i32)>, hint: Option<PanelEdge>) -> bool {
    let Some((x, y)) = pos else {
        return false;
    };
    if x.abs() <= 160 && y.abs() <= 160 {
        return true;
    }
    if (0..=64).contains(&y) && x > 160 {
        return true;
    }
    (0..=64).contains(&x)
        && y > 160
        && matches!(hint, Some(PanelEdge::Left) | Some(PanelEdge::Right))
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

fn fallback_gap(thickness: i32, margin: i32, inset: i32) -> i32 {
    let base = if thickness > 0 {
        thickness + margin.max(6)
    } else {
        44
    };
    inset.max(base)
}

fn gap_from_start(click: i32, mon_start: i32) -> i32 {
    let off = if click >= mon_start {
        click - mon_start
    } else {
        click
    };
    off + 20
}

fn gap_from_end(click: i32, mon_start: i32, mon_len: i32, thickness: i32, margin: i32) -> i32 {
    let rel = click - mon_start;
    if rel > mon_len - 160 && rel <= mon_len {
        (mon_len - rel) + 20
    } else if thickness > 0 {
        (thickness - click).max(0) + 20
    } else {
        fallback_gap(thickness, margin, 0)
    }
}

fn clamp_centered(center: i32, size: i32, area_start: i32, area_len: i32) -> i32 {
    if size <= 0 || area_len <= size {
        return area_start;
    }
    (center - size / 2).clamp(area_start, area_start + area_len - size)
}

fn place(revealer: &gtk4::Revealer, pos: Option<(i32, i32)>, card_w: i32, card_h: i32) {
    let hint = user_panel_hint()
        .or_else(panel_hint)
        .or_else(waybar_panel_hint)
        .or_else(shell_panel_hint);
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
    let local_like = is_panel_local(pos, hint.as_ref().map(|h| h.edge));
    let effective_pos = if pos == Some((0, 0)) { None } else { pos };
    let edge = decide_edge(
        local_like,
        effective_pos,
        info.geo,
        info.area,
        hint.as_ref().map(|h| h.edge),
    );
    let margin = hint.as_ref().map(|h| h.margin).unwrap_or(6);
    let thickness = hint.as_ref().map(|h| h.thickness).unwrap_or(0);
    let along = hint.as_ref().map(|h| h.along).unwrap_or(AlongAxis::End);
    let (mut inset_l, mut inset_r, mut inset_t, mut inset_b) = (0, 0, 0, 0);
    if !local_like && let Some((x, y)) = pos {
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

    revealer.set_margin_start(0);
    revealer.set_margin_end(0);
    revealer.set_margin_top(0);
    revealer.set_margin_bottom(0);

    match edge {
        PanelEdge::Top | PanelEdge::Bottom => {
            match effective_pos {
                Some((x, _)) if !item_local_unknown(effective_pos) => {
                    let rel = x - mon_x;
                    let center = if rel < 0 { x } else { rel };
                    let left = clamp_centered(center, w, area_x, area_w);
                    revealer.set_halign(gtk4::Align::Start);
                    revealer.set_margin_start(left);
                }
                _ => match along {
                    AlongAxis::Start => {
                        revealer.set_halign(gtk4::Align::Start);
                        revealer.set_margin_start(area_x + margin);
                    }
                    AlongAxis::Center => {
                        revealer.set_halign(gtk4::Align::Center);
                    }
                    AlongAxis::End => {
                        revealer.set_halign(gtk4::Align::End);
                        revealer.set_margin_end(right_inset + margin);
                    }
                },
            }
            let vert_gap = match effective_pos {
                Some((_, y)) => {
                    let g = if edge == PanelEdge::Top {
                        gap_from_start(y, mon_y)
                    } else {
                        gap_from_end(y, mon_y, mon_h, thickness, margin)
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
                        fallback_gap(thickness, margin, area_y)
                    } else {
                        fallback_gap(thickness, margin, bottom_inset)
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
            let side_gap = match effective_pos {
                Some((x, _)) => {
                    if edge == PanelEdge::Left {
                        gap_from_start(x, mon_x).max(0)
                    } else {
                        gap_from_end(x, mon_x, mon_w, thickness, margin).max(0)
                    }
                }
                _ => {
                    if edge == PanelEdge::Left {
                        fallback_gap(thickness, margin, area_x)
                    } else {
                        fallback_gap(thickness, margin, right_inset)
                    }
                }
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
                Some((_, y)) if !item_local_unknown(effective_pos) => {
                    let rel = y - mon_y;
                    let center = if rel < 0 { y } else { rel };
                    let top = clamp_centered(center, card_h, area_y, area_h);
                    revealer.set_valign(gtk4::Align::Start);
                    revealer.set_margin_top(top);
                }
                _ => match along {
                    AlongAxis::Start => {
                        revealer.set_valign(gtk4::Align::Start);
                        revealer.set_margin_top(area_y + margin);
                    }
                    AlongAxis::Center => {
                        revealer.set_valign(gtk4::Align::Center);
                    }
                    AlongAxis::End => {
                        revealer.set_valign(gtk4::Align::End);
                        revealer.set_margin_bottom(bottom_inset + margin);
                    }
                },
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
        local_like,
        thickness,
        along = ?along,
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
    use super::{
        AlongAxis, PanelEdge, clamp_centered, decide_edge, edge_from_qml_text, fallback_gap,
        gap_from_end, gap_from_start, is_panel_local, item_local_unknown,
        panel_hint_from_waybar_text, pick_monitor_index, shell_hint_from_json,
        user_panel_hint_from_text,
    };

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
    fn inir_material_bar_shapes() {
        let top = serde_json::json!({
            "panelFamily": "ii",
            "material": { "bar": { "vertical": false, "bottom": false, "height": 40 } }
        });
        let hint = shell_hint_from_json(&top).unwrap();
        assert_eq!(hint.edge, PanelEdge::Top);
        assert_eq!(hint.thickness, 40);
        let bottom = serde_json::json!({
            "panelFamily": "ii",
            "material": { "bar": { "vertical": false, "bottom": true, "height": 44 } }
        });
        assert_eq!(
            shell_hint_from_json(&bottom).unwrap().edge,
            PanelEdge::Bottom
        );
        let left = serde_json::json!({
            "panelFamily": "ii",
            "material": { "bar": { "vertical": true, "bottom": false, "height": 52 } }
        });
        assert_eq!(shell_hint_from_json(&left).unwrap().edge, PanelEdge::Left);
        let right = serde_json::json!({
            "panelFamily": "ii",
            "material": { "bar": { "vertical": true, "bottom": true, "height": 52 } }
        });
        assert_eq!(shell_hint_from_json(&right).unwrap().edge, PanelEdge::Right);
    }

    #[test]
    fn inir_family_bar_shapes() {
        let waffle = serde_json::json!({
            "panelFamily": "waffle",
            "waffles": { "bar": { "bottom": true } }
        });
        assert_eq!(
            shell_hint_from_json(&waffle).unwrap().edge,
            PanelEdge::Bottom
        );
        let iris = serde_json::json!({
            "panelFamily": "iris",
            "iris": { "bar": { "position": "right", "height": 42 } }
        });
        let hint = shell_hint_from_json(&iris).unwrap();
        assert_eq!(hint.edge, PanelEdge::Right);
        assert_eq!(hint.thickness, 42);
        let legacy = serde_json::json!({ "bar": { "position": "bottom", "height": 36 } });
        let hint = shell_hint_from_json(&legacy).unwrap();
        assert_eq!(hint.edge, PanelEdge::Bottom);
        assert_eq!(hint.thickness, 36);
        assert!(
            shell_hint_from_json(&serde_json::json!({ "osd": { "position": "bottom" } })).is_none()
        );
    }

    #[test]
    fn user_panel_override_parse() {
        let hint = user_panel_hint_from_text("edge=bottom\nmargin=10\nthickness=48\noutput=DP-1\n")
            .unwrap();
        assert_eq!(hint.edge, PanelEdge::Bottom);
        assert_eq!(hint.margin, 10);
        assert_eq!(hint.thickness, 48);
        assert_eq!(hint.output.as_deref(), Some("DP-1"));
        assert!(user_panel_hint_from_text("margin=4\n").is_none());
        assert!(user_panel_hint_from_text("edge=diagonal\n").is_none());
    }

    #[test]
    fn local_classification_uses_hint() {
        assert!(is_panel_local(Some((1200, 20)), None));
        assert!(is_panel_local(Some((24, 40)), None));
        assert!(!is_panel_local(Some((20, 500)), None));
        assert!(is_panel_local(Some((20, 500)), Some(PanelEdge::Right)));
        assert!(is_panel_local(Some((20, 500)), Some(PanelEdge::Left)));
        assert!(is_panel_local(Some((1200, 20)), Some(PanelEdge::Bottom)));
        assert!(!is_panel_local(Some((1888, 950)), Some(PanelEdge::Right)));
        assert!(!is_panel_local(Some((900, 1060)), Some(PanelEdge::Bottom)));
        assert!(!is_panel_local(None, Some(PanelEdge::Bottom)));
    }

    #[test]
    fn qml_position_string_detects_edge() {
        assert_eq!(
            edge_from_qml_text("barPosition: \"bottom\""),
            Some(PanelEdge::Bottom)
        );
        assert_eq!(
            edge_from_qml_text("position: \"right\""),
            Some(PanelEdge::Right)
        );
        assert_eq!(
            edge_from_qml_text("position: ScreenEdge.Top"),
            Some(PanelEdge::Top)
        );
    }

    #[test]
    fn fallback_gap_tracks_bar_thickness() {
        assert_eq!(fallback_gap(28, 8, 0), 36);
        assert_eq!(fallback_gap(40, 8, 0), 48);
        assert_eq!(fallback_gap(0, 6, 0), 44);
        assert_eq!(fallback_gap(28, 8, 50), 50);
    }

    #[test]
    fn item_local_coords_are_position_unknown() {
        assert!(item_local_unknown(Some((24, 20))));
        assert!(item_local_unknown(Some((0, 0))));
        assert!(!item_local_unknown(Some((24, 500))));
        assert!(!item_local_unknown(Some((1200, 20))));
        assert!(!item_local_unknown(Some((1888, 950))));
        assert!(!item_local_unknown(None));
    }

    #[test]
    fn waybar_config_gives_edge_height_and_tray_side() {
        let text = r#"{
            // bar setup
            "position": "top",
            "height": 32,
            "modules-left": ["custom/arch", "niri/workspaces"],
            "modules-center": ["clock"],
            "modules-right": ["pulseaudio", "tray", "battery"],
        }"#;
        let hint = panel_hint_from_waybar_text(text);
        assert_eq!(hint.edge, PanelEdge::Top);
        assert_eq!(hint.thickness, 32);
        assert_eq!(hint.along, AlongAxis::End);
        let left_tray = panel_hint_from_waybar_text(
            r#"{"position":"bottom","modules-left":["tray","clock"],"modules-right":["battery"]}"#,
        );
        assert_eq!(left_tray.edge, PanelEdge::Bottom);
        assert_eq!(left_tray.along, AlongAxis::Start);
        let center_tray = panel_hint_from_waybar_text(
            r#"{"position":"left","modules-center":["tray"],"modules-right":[]}"#,
        );
        assert_eq!(center_tray.edge, PanelEdge::Left);
        assert_eq!(center_tray.along, AlongAxis::Center);
        let defaulted = panel_hint_from_waybar_text("{}");
        assert_eq!(defaulted.edge, PanelEdge::Top);
        assert_eq!(defaulted.thickness, 0);
    }

    #[test]
    fn user_override_along_axis() {
        let hint = user_panel_hint_from_text("edge=top\nalong=start\n").unwrap();
        assert_eq!(hint.along, AlongAxis::Start);
        let hint = user_panel_hint_from_text("edge=left\nalong=center\n").unwrap();
        assert_eq!(hint.along, AlongAxis::Center);
    }

    #[test]
    fn gaps_follow_the_click() {
        assert_eq!(gap_from_start(4, 0), 24);
        assert_eq!(gap_from_start(28, 0), 48);
        assert_eq!(gap_from_start(1108, 1080), 48);
        assert_eq!(gap_from_end(1060, 0, 1080, 32, 8), 40);
        assert_eq!(gap_from_end(28, 0, 1080, 32, 8), 24);
        assert_eq!(gap_from_end(4, 0, 1080, 32, 8), 48);
        assert_eq!(gap_from_end(20, 0, 1080, 0, 8), 44);
    }

    #[test]
    fn hint_then_first_fallback() {
        assert_eq!(pick_monitor_index(&mons(), Some("DP-1"), None), Some(1));
        assert_eq!(pick_monitor_index(&mons(), Some("nope"), None), Some(0));
        assert_eq!(pick_monitor_index(&mons(), None, None), Some(0));
        assert_eq!(pick_monitor_index(&[], None, Some((0, 0))), None);
    }
}
