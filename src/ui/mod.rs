pub(crate) mod child;
pub(crate) mod enterprise;
mod hidden;
mod hotspot;
mod list;
mod notify;
pub(crate) mod placement;
pub(crate) mod row;
mod state;
mod theme;
mod vpn;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::state::MSG_WRONG_PASSWORD;
use gtk4::gdk::Key;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use list::{apply_model, refresh_list, request_rebuild};
use placement::{hide_popup, open_editor, output_scale_for_x, place_default, place_near};
use row::flat_icon_button;
use state::UiHandles;
use theme::{header_icon_px, themed_icon};

use crate::state::{BackendCmd, Model, Ssid, UiEvent};

const POPUP_W: i32 = 425;

const POPUP_MAX_H: i32 = 530;

const POPUP_MIN_LIST_H: i32 = 96;

mod motion;
use motion::{MIN_HEIGHT_JITTER, SizeAnim};

const CSS: &str = "
window.rnet-window, window.rnet-window > .background, window.rnet-window:backdrop, window.rnet-window:backdrop > .background, window.rnet-window.background, window.rnet-window.background:backdrop { background-color: transparent; background-image: none; box-shadow: none; border: none; border-radius: 0; }
.rnet-card {
    background-color: alpha(@theme_bg_color, 0.94);
    background-image: linear-gradient(180deg, alpha(@theme_fg_color, 0.05), alpha(@theme_fg_color, 0.0) 16%);
    border: 1px solid alpha(@theme_fg_color, 0.10);
    border-radius: 16px;
    padding: 10px 8px;
    box-shadow: 0 8px 28px 0 rgba(0, 0, 0, 0.38);
}
 .rnet-window list, .rnet-window listview { background-color: transparent; }
 .rnet-window scrolledwindow > overshoot { background: transparent; box-shadow: none; } .rnet-header { padding: 2px 2px 6px; }
 .rnet-title { margin: 0; font-weight: 700; font-size: 1.08em; }
 .rnet-window spinner { color: @theme_fg_color; }
 .rnet-hbtn {
     min-height: 28px;
     min-width: 28px;
     padding: 4px;
     margin: 0;
     border-radius: 999px;
     transition: background-color 120ms ease-in-out;
 }
 .rnet-hbtn > image { -gtk-icon-size: 16px; }
 .rnet-hbtn:hover { background-color: alpha(@theme_fg_color, 0.10); }
 .rnet-hbtn:active { background-color: alpha(@theme_fg_color, 0.16); }
 .rnet-section-row { background-color: transparent; }
 .rnet-section-row:hover, .rnet-section-row:active, .rnet-section-row:selected { background-color: transparent; }
 .rnet-section { font-size: 0.76em; font-weight: 700; opacity: 0.62; }
 .rnet-row {
     min-height: 42px;
     margin: 1px 2px;
     border-radius: 10px;
     background-color: transparent;
     background-image: none;
     transition: background-color 120ms ease-in-out;
 }
 .rnet-row:hover { background-color: alpha(@theme_fg_color, 0.06); background-image: none; }
 .rnet-row:active { background-color: alpha(@theme_fg_color, 0.12); background-image: none; }
 .flat { transition: background-color 120ms ease-in-out; }
 .rnet-chip {
     padding: 1px 8px;
     margin-left: 2px;
     border-radius: 999px;
     background-image: none;
     background-color: alpha(@theme_selected_bg_color, 0.24);
     color: alpha(@theme_fg_color, 0.92);
     font-size: 0.78em;
     font-weight: 700;
 }
 .rnet-chip-saved {
     padding: 1px 8px;
     margin-left: 2px;
     border-radius: 999px;
     background-image: none;
     background-color: alpha(@theme_fg_color, 0.09);
     color: alpha(@theme_fg_color, 0.70);
     font-size: 0.78em;
     font-weight: 700;
 }
    .error { color: @error_color; }
 .disconnect-label { color: @error_color; }
 .rnet-qr { padding-left: 10px; padding-right: 10px; }
.rnet-toolbar { padding: 2px 0 6px; }
.rnet-hotspot-toggle { border-radius: 999px; padding: 0; }
.rnet-hotspot-toggle.active {
    background-color: alpha(@theme_selected_bg_color, 0.32);
    color: @theme_selected_fg_color;
    box-shadow: none;
}
.rnet-toolbar entry {
    min-height: 8px;
    padding-top: 0;
    padding-bottom: 0;
    border-radius: 999px;
}
.rnet-window entry { caret-color: @theme_fg_color; }
.rnet-window entry > text > selection { background-color: alpha(@theme_fg_color, 0.25); color: @theme_fg_color; }
.rnet-window entry:focus-within { border-image: radial-gradient(circle closest-corner at center calc(100% - 1px), alpha(@theme_fg_color, 0.6) 100%, transparent 100%) 2/0 0 2px; outline-color: alpha(@theme_fg_color, 0.4); box-shadow: none; }
.rnet-field {
    min-height: 20px;
    padding: 7px 14px;
    border-radius: 999px;
    background-color: alpha(@theme_fg_color, 0.06);
    border: 1px solid alpha(@theme_fg_color, 0.12);
    box-shadow: none;
}
.rnet-window entry.rnet-field:focus-within {
    border-image: none;
    background-color: alpha(@theme_fg_color, 0.09);
    border-color: alpha(@theme_selected_bg_color, 0.55);
    outline-color: alpha(@theme_selected_bg_color, 0.35);
    box-shadow: none;
}
dropdown.rnet-field {
    background: transparent;
    border: none;
    box-shadow: none;
    padding: 0;
}
dropdown.rnet-field > button {
    min-height: 20px;
    padding: 7px 14px;
    border-radius: 999px;
    background-color: alpha(@theme_fg_color, 0.06);
    border: 1px solid alpha(@theme_fg_color, 0.12);
    box-shadow: none;
}
dropdown.rnet-field:focus-within > button {
    background-color: alpha(@theme_fg_color, 0.09);
    border-color: alpha(@theme_selected_bg_color, 0.55);
}
.rnet-copy { min-height: 0; min-width: 0; padding: 3px; border-radius: 999px; opacity: 0.55; }
.rnet-copy:hover { opacity: 1; background-color: alpha(@theme_fg_color, 0.10); }
.rnet-action {
    border-radius: 8px;
    min-height: 0;
    padding: 6px 14px;
    font-size: 0.92em;
    background-color: transparent;
    border: none;
    box-shadow: none;
    transition: background-color 120ms ease-in-out;
}
.rnet-chev { min-height: 0; min-width: 0; padding: 4px; }
.rnet-action:hover { background-color: alpha(@theme_fg_color, 0.10); }
.rnet-action:active { background-color: alpha(@theme_fg_color, 0.16); }
.rnet-action:disabled { opacity: 0.45; }
.rnet-window button:focus-visible { outline: 2px solid alpha(@theme_selected_bg_color, 0.6); outline-offset: 1px; }
.rnet-focused { background-color: alpha(@theme_selected_bg_color, 0.35); outline: 2px solid alpha(@theme_selected_bg_color, 0.7); outline-offset: 1px; border-radius: 8px; }
.rnet-subtitle { font-size: 0.85em; }
.rnet-lock-badge { background-color: @theme_base_color; border-radius: 999px; padding: 0.5px; }
.rnet-window scrolledwindow scrollbar { background: transparent; border: none; }
.rnet-window scrolledwindow scrollbar slider { min-width: 4px; min-height: 4px; border-radius: 999px; background-color: alpha(@theme_fg_color, 0.22); }
";

fn measure_chrome(
    card: &gtk4::Box,
    list_scroll: &gtk4::ScrolledWindow,
    w: i32,
    min_list: i32,
) -> i32 {
    card.set_size_request(w, -1);
    list_scroll.set_size_request(-1, min_list);
    let (_, at_floor, _, _) = card.measure(gtk4::Orientation::Vertical, w);
    (at_floor - min_list).max(0)
}

fn scale_limits(scale: i32) -> (i32, i32, i32) {
    let s = scale.max(1);
    (
        (POPUP_W as f64 / s as f64).ceil() as i32,
        (POPUP_MAX_H as f64 / s as f64).ceil() as i32,
        (POPUP_MIN_LIST_H as f64 / s as f64).ceil() as i32,
    )
}

fn fitted_heights(rows_natural: i32, chrome: i32, min_list: i32, max_h: i32) -> (i32, i32) {
    let room = (max_h - chrome).max(0);
    let list_h = rows_natural.clamp(min_list.min(room), room);
    ((chrome + list_h).min(max_h), list_h)
}

pub(crate) fn measure_popup(
    card: &gtk4::Box,
    list_scroll: &gtk4::ScrolledWindow,
    scale: i32,
    chrome: i32,
) -> (i32, i32, i32) {
    let (w, max_h, min_list) = scale_limits(scale);
    let (_, natural_w, _, _) = card.measure(gtk4::Orientation::Horizontal, -1);
    if natural_w > w {
        tracing::warn!(
            natural = natural_w,
            requested = w,
            "popup content wants more width than requested; it would show wider"
        );
    }
    let measure_w = if list_scroll.width() > 0 {
        list_scroll.width()
    } else {
        w
    };
    let rows_natural = list_scroll
        .child()
        .map(|c| c.measure(gtk4::Orientation::Vertical, measure_w).1)
        .unwrap_or(0);
    let (h, list_h) = fitted_heights(rows_natural, chrome, min_list, max_h);
    (w, h, list_h)
}

pub(crate) fn apply_popup_height(
    revealer: &gtk4::Revealer,
    card: &gtk4::Box,
    list_scroll: &gtk4::ScrolledWindow,
    w: i32,
    h: i32,
    list_h: i32,
    max_h: i32,
) {
    card.set_size_request(w, h);
    revealer.set_size_request(w, -1);
    list_scroll.set_size_request(-1, list_h);
    tracing::debug!(
        w,
        h,
        list_h,
        max_h,
        card_ah = card.height(),
        "popup height pinned"
    );
}

pub(crate) fn load_css() {
    static CSS_ONCE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if CSS_ONCE.get().is_some() {
        return;
    }
    let Some(display) = gtk4::gdk::Display::default() else {
        tracing::warn!("no display; deferring applet CSS");
        return;
    };
    CSS_ONCE.get_or_init(|| {
        let provider = gtk4::CssProvider::new();
        provider.load_from_data(CSS);
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER,
        );
    });
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    initial: Model,
    ui_rx: async_channel::Receiver<UiEvent>,
    quit_rx: async_channel::Receiver<()>,
    cmd_tx: async_channel::Sender<BackendCmd>,
    popup_visible: Arc<AtomicBool>,
    scan_frozen: Arc<AtomicBool>,
) {
    gtk4::glib::log_set_default_handler(|_d, level, msg| {
        let loud = matches!(
            level,
            gtk4::glib::LogLevel::Error
                | gtk4::glib::LogLevel::Critical
                | gtk4::glib::LogLevel::Warning
        );
        if loud {
            eprintln!("{msg}");
        }
    });

    let app = gtk4::Application::new(Some("dev.abhinash-pdl.rnetapplet"), Default::default());

    let built_once = Rc::new(Cell::new(false));
    let built_guard = built_once.clone();
    app.connect_activate(move |app| {
        if built_guard.replace(true) {
            return;
        }
        load_css();
        let ui_rx = ui_rx.clone();
        let quit_rx = quit_rx.clone();
        let cmd_tx = cmd_tx.clone();
        let popup_visible = popup_visible.clone();
        let scan_frozen = scan_frozen.clone();

        let report_vis: Rc<dyn Fn(bool)> = {
            let tx = cmd_tx.clone();
            Rc::new(move |vis| {
                if tx.try_send(BackendCmd::PopupVisibility(vis)).is_err() {
                    tracing::warn!("popup visibility report dropped; backend channel full");
                }
            })
        };

        let model = Rc::new(RefCell::new(Arc::new(initial.clone())));
        let query = Rc::new(RefCell::new(String::new()));
        let visible = Rc::new(Cell::new(false));
        let prog_guard = Rc::new(Cell::new(false));
        let errors: Rc<RefCell<HashMap<Ssid, String>>> = Rc::new(RefCell::new(HashMap::new()));
        let pw_drafts: Rc<RefCell<HashMap<Ssid, String>>> = Rc::new(RefCell::new(HashMap::new()));
        let focus_ssid: Rc<RefCell<Option<Ssid>>> = Rc::new(RefCell::new(None));
        let pending_secret_paths: Rc<RefCell<HashMap<Ssid, String>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let connecting: Rc<RefCell<HashMap<Ssid, std::time::Instant>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let pw_attempt: Rc<RefCell<HashSet<Ssid>>> = Rc::new(RefCell::new(HashSet::new()));
        let unsaved_attempt: Rc<RefCell<HashSet<Ssid>>> = Rc::new(RefCell::new(HashSet::new()));
        let hidden_expanded: Rc<Cell<bool>> = Rc::new(Cell::new(false));
        let hidden_extra: Rc<Cell<i32>> = Rc::new(Cell::new(0));
        let hotspot_extra: Rc<Cell<i32>> = Rc::new(Cell::new(0));
        let hidden_closing: Rc<Cell<bool>> = Rc::new(Cell::new(false));
        let hidden_card: Rc<RefCell<Option<(gtk4::Revealer, gtk4::ListBoxRow)>>> =
            Rc::new(RefCell::new(None));
        let hidden_error: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let hotspot_error: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let hotspot_expanded: Rc<Cell<bool>> = Rc::new(Cell::new(false));
        let hotspot_closing: Rc<Cell<bool>> = Rc::new(Cell::new(false));
        let hotspot_card: Rc<RefCell<Option<(gtk4::Revealer, gtk4::ListBoxRow)>>> =
            Rc::new(RefCell::new(None));
        let hotspot_ssid: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
        let hotspot_psk: Rc<RefCell<crate::state::Secret>> =
            Rc::new(RefCell::new(crate::state::Secret::from("")));
        let speeds: Rc<RefCell<(Option<u64>, Option<u64>)>> = Rc::new(RefCell::new((None, None)));
        let speed_labels: Rc<RefCell<Option<(gtk4::Label, gtk4::Label)>>> =
            Rc::new(RefCell::new(None));
        let revealers: Rc<RefCell<HashMap<Ssid, gtk4::Revealer>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let chevrons: Rc<RefCell<HashMap<Ssid, gtk4::Image>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let rows: Rc<RefCell<HashMap<Ssid, gtk4::ListBoxRow>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let action_btns: Rc<RefCell<HashMap<Ssid, state::ActionBtn>>> = Default::default();
        let card_actions: Rc<RefCell<HashMap<Ssid, gtk4::Box>>> = Default::default();
        let status: Rc<RefCell<HashMap<Ssid, gtk4::Box>>> = Rc::new(RefCell::new(HashMap::new()));
        let error_labels: Rc<RefCell<HashMap<Ssid, gtk4::Label>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let ssid_labels: Rc<RefCell<HashMap<Ssid, gtk4::Label>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let pw_entries: Rc<RefCell<HashMap<Ssid, gtk4::PasswordEntry>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let strength_setters: Rc<RefCell<HashMap<Ssid, theme::StrengthSetter>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let hide_gen: Rc<Cell<u64>> = Rc::new(Cell::new(0));
        let pending_height: Rc<Cell<i32>> = Rc::new(Cell::new(0));
        let pending_rebuild = Rc::new(Cell::new(false));

        let idle_secs: u32 = std::env::var("RNETAPPLET_POPUP_IDLE_SECS")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(90);
        let idle_source: Rc<RefCell<Option<gtk4::glib::SourceId>>> = Rc::new(RefCell::new(None));
        let arm_idle = {
            let app = app.clone();
            let vis = visible.clone();
            let generation = hide_gen.clone();
            let idle_source = idle_source.clone();
            Rc::new(move || {
                if idle_secs == 0 {
                    return;
                }
                let seen = generation.get();
                let app = app.clone();
                let vis = vis.clone();
                let gen_now = generation.clone();
                if let Some(old) = idle_source.borrow_mut().take() {
                    old.remove();
                }
                let id = gtk4::glib::timeout_add_seconds_local_once(idle_secs, move || {
                    tracing::debug!(
                        visible = vis.get(),
                        gen = gen_now.get(),
                        seen,
                        idle_secs,
                        "popup idle timer fired"
                    );
                    if !vis.get() && gen_now.get() == seen {
                        app.quit();
                    }
                });
                *idle_source.borrow_mut() = Some(id);
            })
        };

        let window = gtk4::ApplicationWindow::new(app);
        window.set_title(Some("Networks"));
        window.add_css_class("rnet-window");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        for edge in [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left] {
            window.set_anchor(edge, true);
        }
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::OnDemand);

        {
            #![allow(deprecated)]
            let sc = window.style_context();
            let shade = |name: &str| {
                sc.lookup_color(name)
                    .map(|rgba| {
                        format!(
                            "#{:02x}{:02x}{:02x}",
                            (rgba.red() * 255.) as u8,
                            (rgba.green() * 255.) as u8,
                            (rgba.blue() * 255.) as u8
                        )
                    })
                    .unwrap_or_else(|| "<unresolved>".to_string())
            };
            let theme = gtk4::Settings::default()
                .and_then(|s| s.gtk_theme_name())
                .map(|g| g.to_string())
                .unwrap_or_else(|| "<default>".to_string());
            tracing::info!(
                theme,
                bg = %shade("theme_bg_color"),
                base = %shade("theme_base_color"),
                fg = %shade("theme_fg_color"),
                sel = %shade("theme_selected_bg_color"),
                "theme bootstrap"
            );
            if let Some(display) = gtk4::gdk::Display::default() {
                let monitors = display.monitors();
                for i in 0..monitors.n_items() {
                    if let Some(obj) = monitors.item(i)
                        && let Ok(m) = obj.downcast::<gtk4::gdk::Monitor>()
                    {
                        let g = m.geometry();
                        tracing::info!(
                            x = g.x(),
                            w = g.width(),
                            h = g.height(),
                            scale = m.scale_factor(),
                            "output"
                        );
                    }
                }
            }
        }

        let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        vbox.add_css_class("rnet-card");

        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        header.add_css_class("rnet-header");
        header.set_margin_start(8);
        header.set_margin_end(8);
        let title = gtk4::Label::new(Some("Networks"));
        title.set_halign(gtk4::Align::Start);
        title.set_hexpand(true);
        title.add_css_class("rnet-title");
        header.append(&title);
        let px = header_icon_px();
        let rescan = flat_icon_button("view-refresh-symbolic", px, "Rescan");
        header.append(&rescan);
        let hidden = flat_icon_button("list-add-symbolic", px, "Hidden network");
        header.append(&hidden);
        let settings = flat_icon_button("preferences-system-symbolic", px, "Network settings");
        header.append(&settings);
        vbox.append(&header);
        settings.connect_clicked(move |_| open_editor());

        let toolbar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        toolbar.add_css_class("rnet-toolbar");
        toolbar.set_margin_start(4);
        toolbar.set_margin_end(4);

        let wifi_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        let wifi_icon = gtk4::Image::from_icon_name(&themed_icon(&[
            "network-wireless-symbolic",
            "network-wireless-disabled-symbolic",
        ]));
        wifi_icon.set_pixel_size(18);
        wifi_icon.set_valign(gtk4::Align::Center);
        wifi_icon.set_tooltip_text(Some("Wi-Fi"));
        wifi_row.append(&wifi_icon);
        let wifi_switch = gtk4::Switch::new();
        wifi_switch.set_valign(gtk4::Align::Center);
        wifi_switch.set_active(model.borrow().wifi_enabled);
        wifi_switch.set_tooltip_text(Some("Wi-Fi"));
        wifi_row.append(&wifi_switch);
        toolbar.append(&wifi_row);

        let air_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        let air_icon = gtk4::Image::from_icon_name(&themed_icon(&[
            "airplane-mode-symbolic",
            "network-wireless-disabled-symbolic",
        ]));
        air_icon.set_pixel_size(18);
        air_icon.set_valign(gtk4::Align::Center);
        air_icon.set_tooltip_text(Some("All networking"));
        air_row.append(&air_icon);
        let air_switch = gtk4::Switch::new();
        air_switch.set_valign(gtk4::Align::Center);
        air_switch.set_active(model.borrow().airplane_mode());
        air_switch.set_tooltip_text(Some("All networking"));
        air_row.append(&air_switch);
        toolbar.append(&air_row);

        let wifi_want: Rc<RefCell<Option<bool>>> = Rc::new(RefCell::new(None));
        let air_want: Rc<RefCell<Option<bool>>> = Rc::new(RefCell::new(None));
        let wifi_gen = Rc::new(Cell::new(0u64));
        let air_gen = Rc::new(Cell::new(0u64));
        let arm_radio_timeout =
            |sw: &gtk4::Switch, want: &Rc<RefCell<Option<bool>>>, gen_cell: &Rc<Cell<u64>>| {
                let generation = gen_cell.get() + 1;
                gen_cell.set(generation);
                let sw_w = sw.downgrade();
                let want2 = want.clone();
                let gen2 = gen_cell.clone();
                gtk4::glib::timeout_add_local_once(std::time::Duration::from_secs(12), move || {
                    if gen2.get() == generation && want2.borrow().is_some() {
                        *want2.borrow_mut() = None;
                        if let Some(sw) = sw_w.upgrade() {
                            sw.set_sensitive(true);
                        }
                    }
                });
            };
        {
            let tx = cmd_tx.clone();
            let guard = prog_guard.clone();
            let want = wifi_want.clone();
            let arm = arm_radio_timeout;
            let radio_gen = wifi_gen.clone();
            wifi_switch.connect_state_set(move |sw, state| {
                if !guard.get() && want.borrow().is_none() {
                    *want.borrow_mut() = Some(state);
                    sw.set_sensitive(false);
                    arm(sw, &want, &radio_gen);
                    if tx.try_send(BackendCmd::SetWifi(state)).is_err() {
                        tracing::warn!("SetWifi command dropped; backend channel full");
                        *want.borrow_mut() = None;
                        sw.set_sensitive(true);
                    }
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        {
            let tx = cmd_tx.clone();
            let guard = prog_guard.clone();
            let want = air_want.clone();
            let arm = arm_radio_timeout;
            let radio_gen = air_gen.clone();
            air_switch.connect_state_set(move |sw, state| {
                if !guard.get() && want.borrow().is_none() {
                    *want.borrow_mut() = Some(state);
                    sw.set_sensitive(false);
                    arm(sw, &want, &radio_gen);
                    if tx.try_send(BackendCmd::SetAirplane(state)).is_err() {
                        tracing::warn!("SetAirplane command dropped; backend channel full");
                        *want.borrow_mut() = None;
                        sw.set_sensitive(true);
                    }
                }
                gtk4::glib::Propagation::Proceed
            });
        }

        let hotspot_icon = gtk4::Image::from_icon_name(&themed_icon(&[
            "network-wireless-hotspot-symbolic",
            "network-wireless-hotspot",
            "hotspot-symbolic",
            "network-wireless-symbolic",
        ]));
        hotspot_icon.set_pixel_size(18);
        let hotspot_btn = gtk4::Button::new();
        hotspot_btn.set_child(Some(&hotspot_icon));
        hotspot_btn.set_focus_on_click(false);
        hotspot_btn.set_focusable(false);
        hotspot_btn.set_tooltip_text(Some("Hotspot"));
        hotspot_btn.add_css_class("rnet-hotspot-toggle");
        toolbar.append(&hotspot_btn);

        let search = gtk4::SearchEntry::new();
        search.set_placeholder_text(Some("Search..."));
        search.set_width_chars(2);

        search.set_max_width_chars(11);
        search.set_hexpand(true);
        search.set_margin_end(10);
        toolbar.append(&search);

        let qr_icon = gtk4::Image::from_icon_name(&themed_icon(&[
            "scanner-symbolic",
            "camera-photo-symbolic",
        ]));
        qr_icon.set_pixel_size(22);
        let qr = gtk4::Button::new();
        qr.set_child(Some(&qr_icon));
        qr.set_tooltip_text(Some("Scan QR"));
        qr.add_css_class("rnet-qr");
        qr.set_focusable(false);
        qr.set_focus_on_click(false);
        toolbar.append(&qr);
        vbox.append(&toolbar);

        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_vexpand(true);

        scroll.set_propagate_natural_width(false);
        scroll.set_overlay_scrolling(true);

        scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);

        scroll.vscrollbar().set_visible(false);
        scroll.hscrollbar().set_visible(false);
        let list = gtk4::ListBox::new();
        list.set_selection_mode(gtk4::SelectionMode::None);
        scroll.set_child(Some(&list));
        vbox.append(&scroll);

        let backdrop = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        backdrop.set_hexpand(true);
        backdrop.set_vexpand(true);
        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&backdrop));
        window.set_child(Some(&overlay));

        let popup_revealer = gtk4::Revealer::new();
        popup_revealer.set_transition_type(gtk4::RevealerTransitionType::Crossfade);
        popup_revealer.set_transition_duration(motion::reveal_ms());
        popup_revealer.set_reveal_child(false);
        popup_revealer.set_child(Some(&vbox));
        popup_revealer.set_halign(gtk4::Align::End);
        popup_revealer.set_valign(gtk4::Align::Start);
        overlay.add_overlay(&popup_revealer);

        let expanded = Rc::new(std::cell::RefCell::new(None::<Ssid>));
        let extra_heights = Rc::new(std::cell::RefCell::new(std::collections::HashMap::<
            Ssid,
            i32,
        >::new()));
        let popup_scale = Rc::new(std::cell::Cell::new(output_scale_for_x(None)));
        let base_list_h = Rc::new(std::cell::Cell::new(0));
        let anim_until = Rc::new(std::cell::Cell::new(0i64));

        let chrome = Rc::new(std::cell::Cell::new(0));
        {
            let (w, max_h, min_list) = scale_limits(popup_scale.get());
            chrome.set(measure_chrome(&vbox, &scroll, w, min_list));
            let (w, h, list_h) = measure_popup(&vbox, &scroll, popup_scale.get(), chrome.get());
            apply_popup_height(&popup_revealer, &vbox, &scroll, w, h, list_h, max_h);
        }

        let size = {
            let rev = popup_revealer.clone();
            let card = vbox.clone();
            let sc = scroll.clone();
            let scale = popup_scale.clone();
            let chrome = chrome.clone();
            let apply: Rc<dyn Fn(i32)> = Rc::new(move |h| {
                let (w, max_h, min_list) = scale_limits(scale.get());
                let list_h = (h - chrome.get()).max(min_list);
                apply_popup_height(&rev, &card, &sc, w, h, list_h, max_h);
            });
            SizeAnim::new(&vbox, apply)
        };
        {
            let (_, h, _) = measure_popup(&vbox, &scroll, popup_scale.get(), chrome.get());
            size.sync(h);
        }

        let grow: Rc<dyn Fn(i32)> = {
            let scale = popup_scale.clone();
            let chrome = chrome.clone();
            let base = base_list_h.clone();
            let size = size.clone();
            Rc::new(move |reserved| {
                let (_, max_h, min_list) = scale_limits(scale.get());
                let ch = chrome.get();
                let want = (base.get().max(min_list) + ch + reserved)
                    .clamp((min_list + ch).min(max_h), max_h);
                tracing::debug!(want, base = base.get(), reserved, "grow popup");
                if want != size.to.get() {
                    size.run(want);
                }
            })
        };

        let grow_by: Rc<dyn Fn(i32)> = {
            let scale = popup_scale.clone();
            let chrome = chrome.clone();
            let size = size.clone();
            Rc::new(move |delta: i32| {
                let (_, max_h, min_list) = scale_limits(scale.get());
                let want = (size.to.get().saturating_add(delta))
                    .clamp((min_list + chrome.get()).min(max_h), max_h);
                if want != size.to.get() {
                    tracing::debug!(want, delta, "grow_by popup");
                    size.run(want);
                }
            })
        };

        let fit: Rc<dyn Fn()> = {
            let card = vbox.clone();
            let expanded2 = expanded.clone();
            let base2 = base_list_h.clone();
            let hidden_open = hidden_expanded.clone();
            let hotspot_open = hotspot_expanded.clone();
            let sc = scroll.clone();
            let scale = popup_scale.clone();
            let busy = anim_until.clone();
            let chrome = chrome.clone();
            let size = size.clone();
            let shown = visible.clone();
            let dirty = Rc::new(Cell::new(false));
            let queued = Rc::new(Cell::new(false));
            let last = Rc::new(Cell::new(0i64));
            type RetrySlot = Rc<RefCell<Option<Rc<dyn Fn()>>>>;
            let attempt: RetrySlot = Rc::new(RefCell::new(None));
            let run_attempt = {
                let card2 = card.clone();
                let sc2 = sc.clone();
                let dirty2 = dirty.clone();
                let queued2 = queued.clone();
                let last2 = last.clone();
                let expanded3 = expanded2.clone();
                let extra3 = extra_heights.clone();
                let hidden_extra2 = hidden_extra.clone();
                let hotspot_extra2 = hotspot_extra.clone();
                let base3 = base2.clone();
                let hidden_open2 = hidden_open.clone();
                let hotspot_open2 = hotspot_open.clone();
                let busy2 = busy.clone();
                let size2 = size.clone();
                let attempt2 = attempt.clone();
                let shown3 = shown.clone();
                let revealers3 = revealers.clone();
                Rc::new(move || {
                    queued2.set(false);
                    if !shown3.get() {
                        return;
                    }
                    if !dirty2.get() {
                        return;
                    }
                    let now = motion::now_ms();
                    if now < busy2.get() {
                        let delay = (busy2.get() - now).max(0) as u64 + 30;
                        if let Some(retry) = attempt2.borrow().clone() {
                            gtk4::glib::timeout_add_local_once(
                                std::time::Duration::from_millis(delay),
                                move || {
                                    retry();
                                },
                            );
                        }
                        return;
                    }
                    dirty2.set(false);
                    let (_, measured, list_h) =
                        measure_popup(&card2, &sc2, scale.get(), chrome.get());
                    if expanded3.borrow().is_none() && !hidden_open2.get() && !hotspot_open2.get() {
                        base3.set(list_h);
                    }
                    let (_, max_h, min_list) = scale_limits(scale.get());
                    let expanded_now = expanded3.borrow().clone();
                    let extra_now = expanded_now
                        .as_ref()
                        .and_then(|s| extra3.borrow().get(s).copied());
                    let effective_extra = match extra_now {
                        Some(e) => e,
                        None if hidden_open2.get() => hidden_extra2.get(),
                        None if hotspot_open2.get() => hotspot_extra2.get(),
                        None => 0,
                    };
                    let fully_revealed = expanded_now
                        .as_ref()
                        .and_then(|s| revealers3.borrow().get(s).cloned())
                        .is_some_and(|r| r.is_child_revealed());
                    if (expanded_now.is_none() || fully_revealed)
                        && effective_extra > 0
                        && measured < max_h
                    {
                        base3.set((list_h - effective_extra).max(min_list));
                    }
                    let want = match extra_now {
                        Some(extra) => (chrome.get() + base3.get() + extra)
                            .clamp((min_list + chrome.get()).min(max_h), max_h),
                        None if hidden_open2.get() && hidden_extra2.get() > 0 => {
                            (chrome.get() + base3.get() + hidden_extra2.get())
                                .clamp((min_list + chrome.get()).min(max_h), max_h)
                        }
                        None if hotspot_open2.get() && hotspot_extra2.get() > 0 => {
                            (chrome.get() + base3.get() + hotspot_extra2.get())
                                .clamp((min_list + chrome.get()).min(max_h), max_h)
                        }
                        None => measured.clamp((min_list + chrome.get()).min(max_h), max_h),
                    };
                    let diff = want - size2.to.get();
                    if diff.abs() < MIN_HEIGHT_JITTER {
                        return;
                    }
                    size2.run(want);
                    last2.set(motion::now_ms());
                    tracing::debug!(diff, want, base = list_h, "popup refitted to rows");
                })
            };
            *attempt.borrow_mut() = Some(run_attempt);
            Rc::new(move || {
                dirty.set(true);
                if !shown.get() {
                    return;
                }
                if queued.get() {
                    return;
                }
                queued.set(true);
                let now = motion::now_ms();
                let wait = (motion::FIT_GAP_MS - (now - last.get())).max(0);
                let attempt3 = attempt.clone();
                gtk4::glib::idle_add_local_once(move || {
                    gtk4::glib::timeout_add_local_once(
                        std::time::Duration::from_millis(wait as u64),
                        move || {
                            if let Some(run) = attempt3.borrow().clone() {
                                run();
                            }
                        },
                    );
                });
            })
        };
        let h = UiHandles {
            fit,
            grow,
            grow_by,
            extra_heights: extra_heights.clone(),
            anim_until,
            scroll: scroll.clone(),
            list: list.clone(),
            root: window.clone().upcast(),
            model: model.clone(),
            query: query.clone(),
            expanded: expanded.clone(),
            errors: errors.clone(),
            vpn_errors: Rc::new(RefCell::new(HashMap::new())),
            focus_ssid: focus_ssid.clone(),
            pw_drafts: pw_drafts.clone(),
            identity_drafts: Rc::new(RefCell::new(HashMap::new())),
            identity_entries: Rc::new(RefCell::new(HashMap::new())),
            eap_drafts: Rc::new(RefCell::new(HashMap::new())),
            eap_widgets: Rc::new(RefCell::new(Vec::new())),
            kb_focus_idx: Rc::new(Cell::new(-1)),
            scroll_tick: Rc::new(RefCell::new(None)),
            fade_rows: Rc::new(RefCell::new(Vec::new())),
            force_rebuild: Rc::new(Cell::new(false)),
            hidden_extra: hidden_extra.clone(),
            hotspot_extra: hotspot_extra.clone(),
            row_cache: Rc::new(RefCell::new(HashMap::new())),
            connecting: connecting.clone(),
            pw_attempt: pw_attempt.clone(),
            unsaved_attempt: unsaved_attempt.clone(),
            pending_secret_paths: pending_secret_paths.clone(),
            hidden_expanded: hidden_expanded.clone(),
            hidden_closing: hidden_closing.clone(),
            hidden_card: hidden_card.clone(),
            hidden_error: hidden_error.clone(),
            hidden_error_label: Rc::new(RefCell::new(None)),
            hidden_pass_entry: Rc::new(RefCell::new(None)),
            hidden_ssid_entry: Rc::new(RefCell::new(None)),
            hidden_inflight: Rc::new(Cell::new(false)),
            hotspot_error: hotspot_error.clone(),
            hotspot_expanded: hotspot_expanded.clone(),
            hotspot_closing: hotspot_closing.clone(),
            hotspot_card: hotspot_card.clone(),
            hotspot_ssid: hotspot_ssid.clone(),
            hotspot_psk: hotspot_psk.clone(),
            hotspot_ssid_dirty: Rc::new(Cell::new(false)),
            hotspot_psk_dirty: Rc::new(Cell::new(false)),
            hotspot_error_label: Rc::new(RefCell::new(None)),
            hotspot_btn: hotspot_btn.clone(),
            hotspot_pending: Rc::new(Cell::new(0)),
            hotspot_pending_gen: Rc::new(Cell::new(0)),
            shift_ticks: Rc::new(RefCell::new(std::collections::HashMap::new())),
            refresh_intervals: Rc::new(RefCell::new(std::collections::HashMap::new())),
            flip_gens: Rc::new(RefCell::new(std::collections::HashMap::new())),
            cert_pick_pending: Rc::new(Cell::new(false)),
            focus_map_pending: Rc::new(RefCell::new(std::collections::HashSet::new())),
            empty_drops: Rc::new(Cell::new(0)),
            blocked_timeout_pending: Rc::new(Cell::new(false)),
            speeds: speeds.clone(),
            speed_labels: speed_labels.clone(),
            revealers: revealers.clone(),
            chevrons: chevrons.clone(),
            rows: rows.clone(),
            action_btns: action_btns.clone(),
            card_actions: card_actions.clone(),
            status: status.clone(),
            error_labels: error_labels.clone(),
            ssid_labels: ssid_labels.clone(),
            pw_entries: pw_entries.clone(),
            strength_setters: strength_setters.clone(),
            visible: visible.clone(),
            search_entry: Rc::new(RefCell::new(None)),
            hidden_entries: Rc::new(RefCell::new(Vec::new())),
            hotspot_entries: Rc::new(RefCell::new(Vec::new())),
            was_editing: Rc::new(Cell::new(false)),
            notify_gen: Rc::new(Cell::new(0)),
            in_refresh: Rc::new(Cell::new(false)),
            pw_hovered: Rc::new(Cell::new(false)),
            scan_frozen: scan_frozen.clone(),
            pending_model: Rc::new(RefCell::new(None)),
            pending_rebuild: pending_rebuild.clone(),
            rebuild_queued: Rc::new(Cell::new(false)),
            last_strengths: Rc::new(RefCell::new(HashMap::new())),
            cmd_tx: cmd_tx.clone(),
        };
        *h.search_entry.borrow_mut() = Some(search.clone().upcast());

        {
            let visible = visible.clone();
            let pending = pending_height.clone();
            let size_m = size.clone();
            popup_revealer.connect_map(move |rev| {
                if visible.get() {
                    rev.set_reveal_child(true);
                }
                let target = pending.take();
                if target > 0 {
                    size_m.run(target);
                }
            });
        }

        {
            let visible = visible.clone();
            let flag = popup_visible.clone();
            let window_c = window.clone();
            let revealer_c = popup_revealer.clone();
            let size_c = size.clone();
            let hide_gen_c = hide_gen.clone();
            let h_c = h.clone();
            let report = report_vis.clone();
            let arm = arm_idle.clone();
            window.connect_close_request(move |_| {
                if visible.get() {
                    flag.store(false, Ordering::Relaxed);
                    hide_popup(&window_c, &revealer_c, &size_c, &visible, &hide_gen_c);
                    (h_c.grow_by)(i32::MIN);
                    list::schedule_teardown(&h_c);
                    report(false);
                    arm();
                }
                gtk4::glib::Propagation::Stop
            });
        }

        {
            let window_b = window.clone();
            let revealer_b = popup_revealer.clone();
            let size_b = size.clone();
            let visible_b = visible.clone();
            let flag_b = popup_visible.clone();
            let hide_gen_b = hide_gen.clone();
            let h_b = h.clone();
            let report = report_vis.clone();
            let arm = arm_idle.clone();
            let gesture = gtk4::GestureClick::new();
            gesture.connect_pressed(move |_, _, _, _| {
                if visible_b.get() {
                    flag_b.store(false, Ordering::Relaxed);
                    hide_popup(&window_b, &revealer_b, &size_b, &visible_b, &hide_gen_b);
                    (h_b.grow_by)(i32::MIN);
                    list::schedule_teardown(&h_b);
                    report(false);
                    arm();
                }
            });
            backdrop.add_controller(gesture);
        }

        {
            let h = h.clone();
            hidden.connect_clicked(move |_| {
                if h.hidden_expanded.get() {
                    hidden::collapse_hidden(&h);
                } else {
                    hidden::expand_hidden(&h);
                }
            });
        }

        {
            let h = h.clone();
            hotspot_btn.connect_clicked(move |_| {
                if h.hotspot_pending.get() != 0 {
                    return;
                }
                let hs = h.model.borrow().hotspot.clone();
                if hs.as_ref().is_some_and(|x| x.active) {
                    h.hotspot_error.borrow_mut().take();
                    hotspot::set_hotspot_pending(&h, 2);
                    hotspot::try_send_hotspot(&h, BackendCmd::StopHotspot);
                    refresh_list(&h);
                    return;
                }
                if let Some(cfg) = hs {
                    let psk = if h.hotspot_psk_dirty.get() {
                        h.hotspot_psk.borrow().clone()
                    } else {
                        cfg.psk.clone().unwrap_or_else(|| "".into())
                    };
                    let ssid = if h.hotspot_ssid_dirty.get() {
                        h.hotspot_ssid.borrow().clone().into()
                    } else {
                        cfg.ssid.clone()
                    };
                    if !ssid.trim().is_empty()
                        && ssid.trim().len() <= 32
                        && psk.is_ascii()
                        && (8..=63).contains(&psk.len())
                    {
                        h.hotspot_error.borrow_mut().take();
                        hotspot::set_hotspot_pending(&h, 1);
                        hotspot::try_send_hotspot(&h, BackendCmd::CreateHotspot { ssid, psk });
                        refresh_list(&h);
                        return;
                    }
                }
                let next = !h.hotspot_expanded.get();
                if next {
                    hotspot::expand_hotspot(&h);
                } else {
                    hotspot::collapse_hotspot(&h);
                }
            });
        }

        {
            let h = h.clone();
            let rescan_w = rescan.downgrade();
            rescan.connect_clicked(move |_| {
                if h.cmd_tx.try_send(BackendCmd::Refresh).is_err() {
                    tracing::warn!("refresh command dropped; backend channel full");
                }
                if h.cmd_tx.try_send(BackendCmd::Rescan).is_err() {
                    tracing::warn!("rescan command dropped; backend channel full");
                }
                if let Some(btn) = rescan_w.upgrade() {
                    btn.set_sensitive(false);
                    gtk4::glib::timeout_add_local_once(
                        std::time::Duration::from_secs(10),
                        move || btn.set_sensitive(true),
                    );
                }
            });
        }

        {
            let tx = cmd_tx.clone();
            if let Some(settings) = gtk4::Settings::default() {
                let h2 = h.clone();
                let window2 = window.clone();
                let revealer2 = popup_revealer.clone();
                let vbox_r = vbox.clone();
                let scroll_r = scroll.clone();
                let chrome_r = chrome.clone();
                let scale_r = popup_scale.clone();
                let refresh = Rc::new(move || {
                    theme::clear_caches();
                    let (w, _, min_list) = scale_limits(scale_r.get());
                    chrome_r.set(measure_chrome(&vbox_r, &scroll_r, w, min_list));
                    revealer2.set_transition_duration(motion::reveal_ms());
                    (h2.fit)();
                    request_rebuild(&h2);
                    window2.queue_resize();
                    window2.queue_draw();
                    revealer2.queue_resize();
                    revealer2.queue_draw();
                });
                let t1 = tx.clone();
                let r1 = refresh.clone();
                settings.connect_gtk_icon_theme_name_notify(move |_| {
                    r1();
                    if t1.try_send(BackendCmd::RefreshTray).is_err() {
                        tracing::warn!("tray refresh command dropped; backend channel full");
                    }
                });
                let t2 = tx.clone();
                let r2 = refresh.clone();
                settings.connect_gtk_theme_name_notify(move |_| {
                    r2();
                    if t2.try_send(BackendCmd::RefreshTray).is_err() {
                        tracing::warn!("tray refresh command dropped; backend channel full");
                    }
                });
                let t3 = tx.clone();
                let r3 = refresh.clone();
                settings.connect_gtk_xft_dpi_notify(move |_| {
                    r3();
                    if t3.try_send(BackendCmd::RefreshTray).is_err() {
                        tracing::warn!("tray refresh command dropped; backend channel full");
                    }
                });
            }
        }

        {
            let cmd_tx = cmd_tx.clone();
            let busy = Arc::new(AtomicBool::new(false));
            qr.connect_clicked(move |_| {
                if busy.swap(true, Ordering::SeqCst) {
                    tracing::warn!("scanner already running");
                    return;
                }
                let cmd_tx = cmd_tx.clone();
                let busy = busy.clone();
                std::thread::spawn(move || {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                            .expect("scanner runtime")
                            .block_on(crate::qr_scan::run_scanner_child())
                    }))
                    .map_err(|_| "QR scanner panicked".to_string());
                    gtk4::glib::MainContext::default().invoke(move || {
                        match outcome {
                            Ok(Ok(Some(cmd))) => {
                                if cmd_tx.try_send(cmd).is_err() {
                                    tracing::warn!(
                                        "connector command dropped; backend channel full"
                                    );
                                }
                            }
                            Ok(Ok(None)) => {}
                            Ok(Err(e)) => {
                                tracing::warn!("QR scanner failed: {e}");
                                notify::send("QR scanner failed", &e);
                            }
                            Err(e) => {
                                tracing::warn!("QR scanner failed: {e}");
                            }
                        }
                        busy.store(false, Ordering::SeqCst);
                    });
                });
            });
        }

        window.set_visible(false);

        {
            let h = h.clone();
            let search_gen = Rc::new(Cell::new(0u64));
            search.connect_search_changed(move |entry| {
                let text = entry.text().to_string();
                if *h.query.borrow() == text {
                    return;
                }
                *h.query.borrow_mut() = text;
                let stamp = search_gen.get() + 1;
                search_gen.set(stamp);
                let h2 = h.clone();
                let gen_cell = search_gen.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(120),
                    move || {
                        if gen_cell.get() == stamp {
                            list::request_rebuild_coalesced(&h2);
                        }
                    },
                );
            });
        }

        {
            let h = h.clone();
            search.connect_activate(move |_| {
                let m = h.model.borrow().clone();
                let q = h.query.borrow().clone();
                let v = list::visible(&m, &q);
                let first = v
                    .connected
                    .map(|ap| ap.ssid.clone())
                    .or_else(|| v.available.first().map(|ap| ap.ssid.clone()));
                if let Some(ssid) = first {
                    row::set_expanded(&h, Some(&ssid));
                }
            });
        }

        {
            let hf = h.clone();
            window.connect_focus_widget_notify(move |w| {
                if let Some(f) = gtk4::prelude::GtkWindowExt::focus(w) {
                    tracing::debug!(focused = %f.css_name(), "focus changed");
                }
                hf.sync_focus();
            });
        }

        {
            let rev_s = popup_revealer.clone();
            let vbox_s = vbox.clone();
            let scroll_s = scroll.clone();
            let scale_s = popup_scale.clone();
            let chrome_s = chrome.clone();
            let size_s = size.clone();
            window.connect_scale_factor_notify(move |w| {
                let scale = w.scale_factor();
                scale_s.set(scale);
                let (width, _, min_list) = scale_limits(scale);
                chrome_s.set(measure_chrome(&vbox_s, &scroll_s, width, min_list));
                let (width, h, list_h) = measure_popup(&vbox_s, &scroll_s, scale, chrome_s.get());
                let (_, max_h, _) = scale_limits(scale);
                apply_popup_height(&rev_s, &vbox_s, &scroll_s, width, h, list_h, max_h);
                size_s.sync(h);
            });
        }
        {
            let window_e = window.clone();
            let revealer_e = popup_revealer.clone();
            let size_e = size.clone();
            let visible_e = visible.clone();
            let flag_e = popup_visible.clone();
            let hide_gen_e = hide_gen.clone();
            let h_e = h.clone();
            let report = report_vis.clone();
            let arm = arm_idle.clone();
            let search_e = search.clone();
            let keys = gtk4::EventControllerKey::new();
            keys.connect_key_pressed(move |_, key, _, state| {
                let ctrl = state.contains(gtk4::gdk::ModifierType::CONTROL_MASK);
                if key == Key::Escape {
                    if !visible_e.get() {
                        return gtk4::glib::Propagation::Proceed;
                    }
                    if h_e.search_is_focused() && !search_e.text().is_empty() {
                        search_e.set_text("");
                        return gtk4::glib::Propagation::Stop;
                    }
                    if h_e.expanded.borrow().is_some() {
                        row::set_expanded(&h_e, None);
                        return gtk4::glib::Propagation::Stop;
                    }
                    if h_e.hotspot_expanded.get() {
                        hotspot::collapse_hotspot(&h_e);
                        return gtk4::glib::Propagation::Stop;
                    }
                    if h_e.hidden_expanded.get() {
                        hidden::collapse_hidden(&h_e);
                        return gtk4::glib::Propagation::Stop;
                    }
                    flag_e.store(false, Ordering::Relaxed);
                    hide_popup(&window_e, &revealer_e, &size_e, &visible_e, &hide_gen_e);
                    (h_e.grow_by)(i32::MIN);
                    list::schedule_teardown(&h_e);
                    report(false);
                    arm();
                    gtk4::glib::Propagation::Stop
                } else if (key == Key::Down || key == Key::Up)
                    && !h_e.typing_in_password()
                    && !h_e.identity_is_focused()
                    && !h_e.eap_is_focused()
                    && !h_e.hidden_is_focused()
                    && !h_e.hotspot_is_focused()
                {
                    if row::focus_adjacent_chevron(&h_e, key == Key::Down) {
                        gtk4::glib::Propagation::Stop
                    } else {
                        gtk4::glib::Propagation::Proceed
                    }
                } else if (key == Key::slash && !h_e.any_entry_focused()) || (ctrl && key == Key::f)
                {
                    search_e.grab_focus();
                    gtk4::glib::Propagation::Stop
                } else {
                    gtk4::glib::Propagation::Proceed
                }
            });
            keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
            window.add_controller(keys);
        }

        {
            let h = h.clone();
            let wifi_switch = wifi_switch.clone();
            let air_switch = air_switch.clone();
            let wifi_icon = wifi_icon.clone();
            let air_icon = air_icon.clone();
            let prog_guard = prog_guard.clone();
            let wifi_want = wifi_want.clone();
            let air_want = air_want.clone();
            let window_t = window.clone();
            let popup_revealer_t = popup_revealer.clone();
            let size_t = size.clone();
            let hide_gen_t = hide_gen.clone();
            let visible_t = visible.clone();
            let flag_t = popup_visible.clone();
            let search_t = search.clone();
            let vbox_t = vbox.clone();
            let scroll_t = scroll.clone();
            let chrome_t = chrome.clone();
            let popup_scale_t = popup_scale.clone();
            let expanded_t = expanded.clone();
            let extra_heights_t = extra_heights.clone();
            let base_list_h_t = base_list_h.clone();
            let pending_height_t = pending_height.clone();
            let report_t = report_vis.clone();
            let arm_t = arm_idle.clone();
            gtk4::glib::MainContext::default().spawn_local(async move {
                while let Ok(ev) = ui_rx.recv().await {
                    match ev {
                        UiEvent::Model(m) => {
                            if wifi_switch.state() != m.wifi_enabled && !m.airplane_mode() {
                                prog_guard.set(true);
                                wifi_switch.set_active(m.wifi_enabled);
                                prog_guard.set(false);
                            }
                            if let Some(want) = wifi_want.borrow().as_ref()
                                && *want == m.wifi_enabled
                            {
                                *wifi_want.borrow_mut() = None;
                                wifi_switch.set_sensitive(true);
                            }
                            if air_switch.state() != m.airplane_mode() {
                                prog_guard.set(true);
                                air_switch.set_active(m.airplane_mode());
                                prog_guard.set(false);
                            }
                            if let Some(want) = air_want.borrow().as_ref()
                                && *want == m.airplane_mode()
                            {
                                *air_want.borrow_mut() = None;
                                air_switch.set_sensitive(true);
                            }
                            wifi_switch.set_sensitive(!m.airplane_mode());
                            if m.airplane_mode() && wifi_switch.state() {
                                prog_guard.set(true);
                                wifi_switch.set_active(false);
                                prog_guard.set(false);
                            }
                            if wifi_want.borrow().is_some() {
                                wifi_switch.set_sensitive(false);
                            }
                            if air_want.borrow().is_some() {
                                air_switch.set_sensitive(false);
                            }
                            let wifi_on = m.wifi_enabled && !m.airplane_mode();
                            wifi_icon.set_icon_name(Some(&themed_icon(if wifi_on {
                                &[
                                    "network-wireless-symbolic",
                                    "network-wireless-disabled-symbolic",
                                ]
                            } else {
                                &[
                                    "network-wireless-disabled-symbolic",
                                    "network-wireless-symbolic",
                                ]
                            })));
                            wifi_icon.set_opacity(if wifi_on { 1.0 } else { 0.5 });
                            air_icon.set_opacity(if m.airplane_mode() { 1.0 } else { 0.5 });
                            let hs_active = UiHandles::hotspot_active(&m);

                            {
                                let prev = h.model.borrow().active_ssid.clone();
                                let hs_turned_on =
                                    hs_active && !UiHandles::hotspot_active(&h.model.borrow());
                                if prev.as_deref() != m.active_ssid.as_deref() && !hs_turned_on {
                                    let target = m.active_ssid.clone();
                                    let epoch = h.notify_gen.get() + 1;
                                    h.notify_gen.set(epoch);
                                    let h2 = h.clone();
                                    let delay =
                                        std::time::Duration::from_secs(if target.is_some() {
                                            1
                                        } else {
                                            3
                                        });
                                    gtk4::glib::timeout_add_local_once(delay, move || {
                                        if h2.notify_gen.get() != epoch {
                                            return;
                                        }
                                        let cur = h2.model.borrow().active_ssid.clone();
                                        if cur != target {
                                            return;
                                        }
                                        match target.as_deref() {
                                            Some(ssid) => notify::send("Connected", ssid),
                                            None => {
                                                if let Some(was) = prev.as_deref() {
                                                    notify::send("Disconnected", was);
                                                }
                                            }
                                        }
                                    });
                                }
                            }

                            if let Some(active) = m.active_ssid.as_deref() {
                                h.focus_ssid.borrow_mut().take();
                                h.errors.borrow_mut().remove(active);
                                h.connecting.borrow_mut().remove(active);
                                h.pw_attempt.borrow_mut().remove(active);
                                h.unsaved_attempt.borrow_mut().remove(active);
                                h.pw_drafts.borrow_mut().remove(active);
                                h.identity_drafts.borrow_mut().remove(active);
                            }

                            let was_active = UiHandles::hotspot_active(&h.model.borrow());
                            if h.hotspot_pending.get() == 1 && hs_active {
                                hotspot::set_hotspot_pending(&h, 0);
                            }
                            if h.hotspot_pending.get() == 2 && !hs_active {
                                hotspot::set_hotspot_pending(&h, 0);
                            }
                            if hs_active {
                                h.hotspot_btn.add_css_class("active");
                            } else {
                                h.hotspot_btn.remove_css_class("active");
                            }
                            h.hotspot_btn.set_sensitive(h.hotspot_pending.get() == 0);
                            if hs_active && !was_active {
                                h.hotspot_expanded.set(true);
                                h.hotspot_btn.add_css_class("active");
                                if h.hotspot_pending.get() == 1 {
                                    hotspot::set_hotspot_pending(&h, 0);
                                }
                                h.hotspot_btn.set_sensitive(true);
                                if let Some(hs) = m.hotspot.as_ref() {
                                    notify::send("Hotspot turned on", &hs.ssid.to_string());
                                }
                            } else if was_active && !hs_active {
                                h.hotspot_expanded.set(false);
                                h.hotspot_error.borrow_mut().take();
                                h.hotspot_btn.remove_css_class("active");
                                if h.hotspot_pending.get() == 2 {
                                    hotspot::set_hotspot_pending(&h, 0);
                                }
                                h.hotspot_btn.set_sensitive(true);
                                if let Some(hs) = h.model.borrow().hotspot.as_ref() {
                                    notify::send("Hotspot turned off", &hs.ssid.to_string());
                                }
                            }

                            if let Some(hs) = m.hotspot.as_ref() {
                                if !h.hotspot_ssid_dirty.get() && h.hotspot_ssid.borrow().is_empty()
                                {
                                    *h.hotspot_ssid.borrow_mut() = hs.ssid.to_string();
                                }
                                if !h.hotspot_psk_dirty.get()
                                    && h.hotspot_psk.borrow().is_empty()
                                    && let Some(psk) = hs.psk.clone()
                                {
                                    *h.hotspot_psk.borrow_mut() = psk;
                                }
                            }
                            apply_model(&h, m);
                        }
                        UiEvent::SecretsNeeded {
                            ssid,
                            path,
                            request_new,
                        } => {
                            h.connecting.borrow_mut().remove(&ssid);
                            row::set_row_connecting(&h, &ssid, false);
                            if request_new {
                                if h.unsaved_attempt.borrow_mut().remove(&ssid) {
                                    h.pending_secret_paths.borrow_mut().remove(&ssid);
                                    let _ = h.cmd_tx.try_send(BackendCmd::Forget(ssid.clone()));
                                } else {
                                    h.pending_secret_paths
                                        .borrow_mut()
                                        .insert(ssid.clone(), path);
                                    let _ =
                                        h.cmd_tx.try_send(BackendCmd::CancelAttempt(ssid.clone()));
                                }

                                if let Some(entry) = h.pw_entries.borrow().get(&ssid).cloned() {
                                    let typed = entry.text().to_string();
                                    h.pw_drafts.borrow_mut().insert(ssid.clone(), typed);
                                }
                                row::flash_error(&h, &ssid, MSG_WRONG_PASSWORD);
                                row::set_expanded(&h, Some(&ssid));
                            } else {
                                h.errors.borrow_mut().remove(&ssid);
                                row::show_error_label(&h, &ssid, None);
                                h.pending_secret_paths
                                    .borrow_mut()
                                    .insert(ssid.clone(), path);
                                request_rebuild(&h);
                                row::set_expanded(&h, Some(&ssid));
                            }
                        }
                        UiEvent::EnterpriseSecretsNeeded {
                            ssid,
                            path,
                            request_new,
                            identity,
                        } => {
                            h.connecting.borrow_mut().remove(&ssid);
                            row::set_row_connecting(&h, &ssid, false);
                            if let Some(id) = identity
                                && !id.trim().is_empty()
                            {
                                h.identity_drafts.borrow_mut().insert(ssid.clone(), id);
                            }
                            if request_new {
                                if h.unsaved_attempt.borrow_mut().remove(&ssid) {
                                    h.pending_secret_paths.borrow_mut().remove(&ssid);
                                    let _ = h.cmd_tx.try_send(BackendCmd::Forget(ssid.clone()));
                                } else {
                                    h.pending_secret_paths
                                        .borrow_mut()
                                        .insert(ssid.clone(), path);
                                    let _ =
                                        h.cmd_tx.try_send(BackendCmd::CancelAttempt(ssid.clone()));
                                }
                                if let Some(entry) = h.pw_entries.borrow().get(&ssid).cloned() {
                                    let typed = entry.text().to_string();
                                    h.pw_drafts.borrow_mut().insert(ssid.clone(), typed);
                                }
                                row::flash_error(&h, &ssid, crate::state::MSG_WRONG_ENTERPRISE);
                                row::set_expanded(&h, Some(&ssid));
                            } else {
                                h.errors.borrow_mut().remove(&ssid);
                                row::show_error_label(&h, &ssid, None);
                                h.pending_secret_paths
                                    .borrow_mut()
                                    .insert(ssid.clone(), path);
                                request_rebuild(&h);
                                row::set_expanded(&h, Some(&ssid));
                            }
                        }
                        UiEvent::SsidError { ssid, message } => {
                            h.connecting.borrow_mut().remove(&ssid);
                            h.pw_attempt.borrow_mut().remove(&ssid);
                            h.unsaved_attempt.borrow_mut().remove(&ssid);
                            h.pw_drafts.borrow_mut().remove(&ssid);
                            if let Some(id) = h.refresh_intervals.borrow_mut().remove(&ssid) {
                                id.remove();
                            }
                            row::set_row_connecting(&h, &ssid, false);
                            if h.ssid_labels.borrow().contains_key(&ssid) {
                                if !h.errors.borrow().contains_key(&ssid) {
                                    row::flash_error(&h, &ssid, &message);
                                }
                                row::set_expanded(&h, Some(&ssid));
                            } else {
                                tracing::info!(ssid = %ssid.as_str(), "connect failed: {message}");
                                hidden::expand_hidden(&h);
                                *h.hidden_error.borrow_mut() =
                                    Some(format!("Failed to connect to \u{201c}{ssid}\u{201d}"));
                                hidden::flash_hidden_error(&h);
                            }
                        }
                        UiEvent::BackendError(message) => {
                            let was_pending = h.hotspot_pending.get() != 0;
                            hotspot::set_hotspot_pending(&h, 0);
                            *h.hotspot_error.borrow_mut() = Some(message.clone());
                            if was_pending {
                                notify::send("Hotspot failed", &message);
                            }
                            request_rebuild(&h);
                        }
                        UiEvent::HotspotSettled => {
                            hotspot::set_hotspot_pending(&h, 0);
                        }
                        UiEvent::ExpandRow(ssid) => {
                            row::set_expanded(&h, Some(&ssid));
                        }
                        UiEvent::OpenHidden { ssid } => {
                            hidden::expand_hidden(&h);
                            if let Some(entry) = h.hidden_ssid_entry.borrow().clone() {
                                entry.set_text(ssid.as_str());
                                entry.set_position(-1);
                            }
                        }
                        UiEvent::VpnError { id, message } => {
                            h.vpn_errors.borrow_mut().insert(id.clone(), message);
                            request_rebuild(&h);
                        }
                        UiEvent::ClearConnecting(ssid) => {
                            h.connecting.borrow_mut().remove(&ssid);
                            row::set_row_connecting(&h, &ssid, false);
                        }
                        UiEvent::Speeds { up_bps, down_bps } => {
                            *h.speeds.borrow_mut() = (up_bps, down_bps);
                            if let Some((down_label, up_label)) = h.speed_labels.borrow().clone() {
                                down_label.set_text(&format!(
                                    "↓ {}",
                                    crate::state::format_rate(down_bps)
                                ));
                                up_label
                                    .set_text(&format!("↑ {}", crate::state::format_rate(up_bps)));
                            }
                        }
                        UiEvent::Toggle { x, y } => {
                            let pos = x.zip(y);
                            let t_toggle = std::time::Instant::now();
                            if visible_t.get() {
                                flag_t.store(false, Ordering::Relaxed);
                                hide_popup(
                                    &window_t,
                                    &popup_revealer_t,
                                    &size_t,
                                    &visible_t,
                                    &hide_gen_t,
                                );
                                (h.grow_by)(i32::MIN);
                                list::schedule_teardown(&h);
                                report_t(false);
                                arm_t();
                            } else {
                                *h.expanded.borrow_mut() = None;
                                h.kb_focus_idx.set(-1);
                                h.focus_ssid.borrow_mut().take();
                                h.errors.borrow_mut().clear();
                                h.vpn_errors.borrow_mut().clear();
                                h.hidden_expanded.set(false);
                                h.hidden_closing.set(false);
                                h.hidden_error.borrow_mut().take();
                                if h.hotspot_pending.get() == 0 {
                                    h.hotspot_error.borrow_mut().take();
                                }
                                h.hotspot_expanded.set(false);
                                *h.speeds.borrow_mut() = (None, None);
                                *h.query.borrow_mut() = String::new();
                                search_t.set_text("");

                                visible_t.set(true);
                                flag_t.store(true, Ordering::Relaxed);
                                {
                                    let tx = h.cmd_tx.clone();
                                    gtk4::glib::idle_add_local_once(move || {
                                        if tx.try_send(crate::state::BackendCmd::Rescan).is_err() {
                                            tracing::warn!(
                                                "open-rescan command dropped; backend channel full"
                                            );
                                        }
                                    });
                                }
                                let entry = if pos.is_some() { "tray" } else { "ipc" };
                                let scale = output_scale_for_x(pos.map(|(x, _)| x));
                                tracing::debug!(entry, scale, "opening popup");
                                popup_scale_t.set(scale);
                                refresh_list(&h);
                                let (w, final_h, list_h) =
                                    measure_popup(&vbox_t, &scroll_t, scale, chrome_t.get());
                                base_list_h_t.set(list_h);
                                pending_height_t.set(final_h);
                                if let Some((x, y)) = pos {
                                    place_near(&popup_revealer_t, x, y, w, final_h);
                                } else {
                                    place_default(&popup_revealer_t, w, final_h);
                                }
                                *expanded_t.borrow_mut() = None;
                                extra_heights_t.borrow_mut().clear();
                                h.anim_until.set(0);
                                (h.fit)();

                                hide_gen_t.set(hide_gen_t.get() + 1);
                                popup_revealer_t.set_reveal_child(false);
                                window_t.set_visible(true);
                                window_t.present();
                                if motion::trace_enabled() {
                                    tracing::info!(
                                        us = t_toggle.elapsed().as_micros(),
                                        "trace popup present"
                                    );
                                }
                                report_t(true);
                                if popup_revealer_t.is_mapped() {
                                    let target = pending_height_t.take();
                                    if target > 0 {
                                        size_t.run(target);
                                    }
                                    popup_revealer_t.set_reveal_child(true);
                                }
                            }
                        }
                    }
                }
            });
        }

        arm_idle();
        {
            let app = app.clone();
            gtk4::glib::MainContext::default().spawn_local(async move {
                if quit_rx.recv().await.is_ok() {
                    app.quit();
                }
            });
        }
    });

    app.run_with_args::<&str>(&[]);
}

#[cfg(test)]
mod tests {
    use super::{fitted_heights, scale_limits};

    #[test]
    fn fitted_heights_never_exceeds_max() {
        for chrome in [0, 50, 434, 435, 530, 1000] {
            let (h, list_h) = fitted_heights(400, chrome, 96, 530);
            assert!(h <= 530, "chrome={chrome} h={h}");
            assert!(h == 530 || chrome + list_h == h);
        }
        assert_eq!(fitted_heights(400, 100, 96, 530), (500, 400));
        assert_eq!(fitted_heights(10, 100, 96, 530), (196, 96));
    }

    #[test]
    fn scale_limits_floor_at_one() {
        let (w, h, m) = scale_limits(0);
        assert_eq!((w, h, m), (425, 530, 96));
        let (w2, h2, _) = scale_limits(2);
        assert_eq!((w2, h2), (213, 265));
    }
}
