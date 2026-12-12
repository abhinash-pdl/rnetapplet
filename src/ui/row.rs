use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;

use super::list::request_rebuild;
use super::state::UiHandles;
use super::theme::{net_icon_live, themed_icon};
use crate::nm_client::aps::Bands;
use crate::state::{Ap, BackendCmd, Ssid};

pub(crate) const SSID_CHARS: i32 = 20;

pub(crate) fn a11y_label(widget: &impl IsA<gtk4::Accessible>, label: &str) {
    widget.update_property(&[gtk4::accessible::Property::Label(label)]);
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) fn grab_focus_keep_scroll(h: &UiHandles, w: &gtk4::Widget) {
    let adj = h.scroll.vadjustment();
    let pre = adj.value();
    w.grab_focus();
    adj.set_value(pre);
}

pub(crate) fn ensure_expanded_visible(h: &UiHandles, ssid: &Ssid) {
    let adj = h.scroll.vadjustment();
    let page = adj.page_size();
    if page <= 0.0 {
        return;
    }
    let Some(row) = h.rows.borrow().get(ssid).cloned() else {
        return;
    };
    let Some(bounds) = row.compute_bounds(&h.list) else {
        return;
    };
    let extra = h.extra_heights.borrow().get(ssid).copied().unwrap_or(0) as f64;
    let top = f64::from(bounds.y());
    let bottom = top + f64::from(bounds.height()) + extra;
    let max = (adj.upper() - page).max(0.0);
    if bottom > adj.value() + page {
        animate_scroll_to(h, (bottom - page).clamp(0.0, max));
    } else if top < adj.value() {
        animate_scroll_to(h, top.clamp(0.0, max));
    }
}

fn scroll_span_ms(base_span: u32, dist: f64) -> u32 {
    ((base_span as f64 * (dist / 300.0).max(1.0)).min(420.0)) as u32
}

pub(crate) fn animate_scroll_to(h: &UiHandles, target: f64) {
    let adj = h.scroll.vadjustment();
    let start = adj.value();
    let clamped = |adj: &gtk4::Adjustment, v: f64| {
        let max = (adj.upper() - adj.page_size()).max(0.0);
        v.clamp(0.0, max)
    };
    if (target - start).abs() < 1.0 {
        adj.set_value(clamped(&adj, target));
        return;
    }
    let base_span = crate::ui::motion::reveal_ms();
    if base_span == 0 {
        adj.set_value(clamped(&adj, target));
        return;
    }
    let dist = (target - start).abs();
    let span = scroll_span_ms(base_span, dist);
    if let Some(id) = h.scroll_tick.borrow_mut().take() {
        id.remove();
    }
    let t0 = crate::ui::motion::now_ms();
    let scroll = h.scroll.clone();
    let slot = h.scroll_tick.clone();
    let span_f = span as f64;
    let expected = std::rc::Rc::new(std::cell::Cell::new(start));
    let expected_tick = expected.clone();
    let id = scroll.clone().add_tick_callback(move |_, _| {
        let p = ((crate::ui::motion::now_ms() - t0) as f64 / span_f).clamp(0.0, 1.0);
        let adj = scroll.vadjustment();
        if p < 1.0 && (adj.value() - expected_tick.get()).abs() > 1.5 {
            slot.borrow_mut().take();
            return gtk4::glib::ControlFlow::Break;
        }
        if p >= 1.0 {
            slot.borrow_mut().take();
            let max = (adj.upper() - adj.page_size()).max(0.0);
            adj.set_value(target.clamp(0.0, max));
            gtk4::glib::ControlFlow::Break
        } else {
            let eased = p * p * (3.0 - 2.0 * p);
            let max = (adj.upper() - adj.page_size()).max(0.0);
            let v = (start + (target - start) * eased).clamp(0.0, max);
            expected_tick.set(v);
            adj.set_value(v);
            gtk4::glib::ControlFlow::Continue
        }
    });
    *h.scroll_tick.borrow_mut() = Some(id);
}

pub(crate) fn focus_adjacent_chevron(h: &UiHandles, down: bool) -> bool {
    let mut buttons: Vec<(Ssid, gtk4::Button)> = Vec::new();
    let mut child = h.list.first_child();
    while let Some(c) = child {
        child = c.next_sibling();
        let widget: gtk4::Widget = c.clone().upcast();
        let ssid = h
            .rows
            .borrow()
            .iter()
            .find(|(_, r)| r.upcast_ref::<gtk4::Widget>() == &widget)
            .map(|(s, _)| s.clone());
        let Some(ssid) = ssid else { continue };
        let Some(img) = h.chevrons.borrow().get(&ssid).cloned() else {
            continue;
        };
        if let Some(btn) = img.parent().and_then(|p| p.downcast::<gtk4::Button>().ok()) {
            buttons.push((ssid, btn));
        }
    }
    if buttons.is_empty() {
        return false;
    }
    let focused = h.focus_widget();
    let found = focused.as_ref().and_then(|f| {
        buttons
            .iter()
            .position(|(_, b)| b.upcast_ref::<gtk4::Widget>() == f)
    });
    let tracked = h.kb_focus_idx.get();
    let current = found.or(if tracked >= 0 && (tracked as usize) < buttons.len() {
        Some(tracked as usize)
    } else {
        None
    });
    let target = match current {
        None => {
            if down {
                0
            } else {
                buttons.len() - 1
            }
        }
        Some(i) if down => (i + 1).min(buttons.len() - 1),
        Some(i) => i.saturating_sub(1),
    };
    h.kb_focus_idx.set(target as i32);
    for (_, b) in &buttons {
        b.remove_css_class("rnet-focused");
    }
    let (target_ssid, btn) = buttons[target].clone();
    btn.add_css_class("rnet-focused");
    grab_focus_keep_scroll(h, btn.upcast_ref());
    if let Some(row) = h.rows.borrow().get(&target_ssid).cloned()
        && let Some(bounds) = row.compute_bounds(&h.list)
    {
        let adj = h.scroll.vadjustment();
        let page = adj.page_size();
        if page > 0.0 {
            let top = f64::from(bounds.y());
            let bottom = top + f64::from(bounds.height());
            let max = (adj.upper() - page).max(0.0);
            if bottom > adj.value() + page {
                animate_scroll_to(h, (bottom - page).clamp(0.0, max));
            } else if top < adj.value() {
                animate_scroll_to(h, top.clamp(0.0, max));
            }
        }
    }
    true
}

pub(crate) fn detail_line(text: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.set_halign(gtk4::Align::Start);
    l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    l.set_max_width_chars(48);
    l.add_css_class("dim-label");
    l
}

fn copyable_line(label: &str, value: &str) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let text = detail_line(&format!("{label}: {value}"));
    text.set_hexpand(true);
    text.set_valign(gtk4::Align::Center);
    row.append(&text);
    let btn = gtk4::Button::new();
    let img = gtk4::Image::from_icon_name(&themed_icon(&["edit-copy-symbolic"]));
    img.set_pixel_size(13);
    btn.set_child(Some(&img));
    btn.add_css_class("flat");
    btn.add_css_class("rnet-copy");
    btn.set_valign(gtk4::Align::Center);
    btn.set_tooltip_text(Some("Copy"));
    btn.set_focus_on_click(false);
    a11y_label(&btn, &format!("Copy {label}"));
    let value = value.to_string();
    btn.connect_clicked(move |btn| {
        if let Some(display) = gtk4::gdk::Display::default() {
            display.clipboard().set_text(&value);
            btn.set_tooltip_text(Some("Copied"));
            let btn2 = btn.clone();
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
                btn2.set_tooltip_text(Some("Copy"));
            });
        } else {
            tracing::warn!("clipboard unavailable; copy failed");
            btn.set_tooltip_text(Some("Clipboard unavailable"));
        }
    });
    row.append(&btn);
    row
}

pub(crate) fn section_label(text: &str) -> gtk4::ListBoxRow {
    let row = gtk4::ListBoxRow::new();
    row.set_activatable(false);
    row.set_focusable(false);
    row.add_css_class("rnet-section-row");
    let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    hbox.set_margin_start(8);
    hbox.set_margin_end(8);
    hbox.set_margin_top(10);
    let l = gtk4::Label::new(Some(text));
    l.add_css_class("rnet-section");
    hbox.append(&l);
    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
    sep.set_hexpand(true);
    sep.set_valign(gtk4::Align::Center);
    hbox.append(&sep);
    row.set_child(Some(&hbox));
    row
}

pub(crate) fn flat_icon_button(icon: &str, pixel: i32, tooltip: &str) -> gtk4::Button {
    let img = gtk4::Image::from_icon_name(&themed_icon(&[icon]));
    img.set_pixel_size(pixel);
    img.set_valign(gtk4::Align::Center);
    img.set_halign(gtk4::Align::Center);
    let btn = gtk4::Button::new();
    btn.set_child(Some(&img));
    btn.add_css_class("flat");
    btn.add_css_class("rnet-hbtn");
    btn.set_valign(gtk4::Align::Center);
    btn.set_halign(gtk4::Align::Center);
    btn.set_tooltip_text(Some(tooltip));
    btn.set_focusable(true);
    btn.set_focus_on_click(false);
    a11y_label(&btn, tooltip);
    btn
}

pub(crate) fn action_button(
    label: &str,
    connected: bool,
    cmd: BackendCmd,
    h: &UiHandles,
) -> gtk4::Button {
    let h2 = h.clone();
    let cmd2 = cmd.clone();
    action_button_with(label, connected, move || {
        if let Some(ssid) = target_ssid(&cmd2) {
            mark_connecting(&h2, &ssid, false, false);
            set_row_connecting(&h2, &ssid, true);
        }
        if h2.cmd_tx.try_send(cmd2.clone()).is_err() {
            tracing::warn!("command dropped; backend channel full");
            if let Some(ssid) = target_ssid(&cmd2) {
                h2.connecting.borrow_mut().remove(&ssid);
                if let Some(id) = h2.refresh_intervals.borrow_mut().remove(&ssid) {
                    id.remove();
                }
                set_row_connecting(&h2, &ssid, false);
            }
        }
    })
}

pub(crate) fn action_button_with(
    label: &str,
    connected: bool,
    on_click: impl Fn() + 'static,
) -> gtk4::Button {
    let btn = gtk4::Button::new();
    if connected {
        let img = gtk4::Image::from_icon_name(&themed_icon(&["system-shutdown-symbolic"]));
        img.set_pixel_size(16);
        let text = gtk4::Label::new(Some(label));
        img.add_css_class("disconnect-label");
        text.add_css_class("disconnect-label");
        let inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        inner.append(&img);
        inner.append(&text);
        btn.set_child(Some(&inner));
        btn.add_css_class("rnet-action");
    } else {
        btn.set_label(label);
        btn.add_css_class("rnet-action");
    }
    btn.add_css_class("flat");
    btn.connect_clicked(move |_| on_click());
    btn
}

fn target_ssid(cmd: &BackendCmd) -> Option<Ssid> {
    match cmd {
        BackendCmd::ConnectOpen(s)
        | BackendCmd::ConnectSaved(s)
        | BackendCmd::ConnectSecure { ssid: s, .. }
        | BackendCmd::ConnectEnterprise { ssid: s, .. } => Some(s.clone()),
        _ => None,
    }
}

fn flip_connect_button(
    h: &UiHandles,
    ssid: &Ssid,
    btn: &gtk4::Button,
    into_card: bool,
    actions: &gtk4::Box,
    home: &gtk4::Box,
    anchor: &gtk4::Box,
) {
    let span = crate::ui::motion::reveal_ms();
    let generation = {
        let mut gens = h.flip_gens.borrow_mut();
        let next = gens.get(ssid).copied().unwrap_or(0) + 1;
        gens.insert(ssid.clone(), next);
        next
    };
    if span == 0 {
        btn.unparent();
        if into_card {
            actions.prepend(btn);
        } else {
            home.insert_child_after(btn, Some(anchor));
        }
        btn.set_opacity(1.0);
        btn.set_margin_top(0);
        btn.set_margin_bottom(0);
        return;
    }
    let from = btn.compute_bounds(&h.list);
    btn.unparent();
    if into_card {
        actions.prepend(btn);
    } else {
        home.insert_child_after(btn, Some(anchor));
    }
    btn.set_opacity(0.0);
    let h2 = h.clone();
    let ssid_owned = ssid.clone();
    let started = std::cell::Cell::new(false);
    let t0 = std::cell::Cell::new(0i64);
    let dy = std::cell::Cell::new(0i32);
    let span_f = span as f64;
    btn.clone().add_tick_callback(move |w, _| {
        if h2.flip_gens.borrow().get(&ssid_owned) != Some(&generation) {
            return gtk4::glib::ControlFlow::Break;
        }
        if !started.replace(true) {
            let widget = w.clone();
            let from = from;
            let to = widget.compute_bounds(&h2.list);
            let (Some(from), Some(to)) = (from, to) else {
                widget.set_opacity(1.0);
                return gtk4::glib::ControlFlow::Break;
            };
            let ddy = (from.y() - to.y()).round() as i32;
            dy.set(ddy);
            t0.set(crate::ui::motion::now_ms());
            widget.set_margin_top(ddy);
            widget.set_margin_bottom(-ddy);
            widget.set_opacity(1.0);
            if ddy == 0 {
                return gtk4::glib::ControlFlow::Break;
            }
            return gtk4::glib::ControlFlow::Continue;
        }
        let p = ((crate::ui::motion::now_ms() - t0.get()) as f64 / span_f).clamp(0.0, 1.0);
        let eased = crate::ui::motion::ease_out_cubic(p);
        let off = (dy.get() as f64 * (1.0 - eased)).round() as i32;
        w.set_margin_top(off);
        w.set_margin_bottom(-off);
        if p >= 1.0 {
            w.set_margin_top(0);
            w.set_margin_bottom(0);
            gtk4::glib::ControlFlow::Break
        } else {
            gtk4::glib::ControlFlow::Continue
        }
    });
}

pub(crate) fn animate_expansion(h: &UiHandles, target: &Option<Ssid>) {
    let target = target.as_ref();
    for (ssid, rev) in h.revealers.borrow().clone().iter() {
        let open = target == Some(ssid);
        rev.set_transition_duration(crate::ui::motion::reveal_ms());
        rev.set_reveal_child(open);
    }
    for (ssid, img) in h.chevrons.borrow().clone().iter() {
        let name = if target == Some(ssid) {
            "pan-up-symbolic"
        } else {
            "pan-down-symbolic"
        };
        img.set_icon_name(Some(&themed_icon(&[name])));
    }
    for (ssid, (btn, home, anchor)) in h.action_btns.borrow().clone().iter() {
        let _ = &anchor;
        if h.model
            .borrow()
            .aps
            .iter()
            .any(|ap| &ap.ssid == ssid && !ap.security.is_secured())
        {
            continue;
        }
        let open = target == Some(ssid);
        let Some(actions) = h.card_actions.borrow().get(ssid).cloned() else {
            continue;
        };
        let was_in_card = btn
            .parent()
            .is_some_and(|p| &p == actions.upcast_ref::<gtk4::Widget>());
        if open {
            if !was_in_card {
                flip_connect_button(h, ssid, btn, true, &actions, home, anchor);
            }
        } else if was_in_card {
            flip_connect_button(h, ssid, btn, false, &actions, home, anchor);
        } else {
            btn.set_visible(true);
            btn.set_opacity(1.0);
            btn.set_margin_top(0);
            btn.set_margin_bottom(0);
            btn.unparent();
            home.insert_child_after(btn, Some(anchor));
        }
    }
    for (ssid, l) in h.ssid_labels.borrow().clone().iter() {
        if target == Some(ssid) {
            l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            l.set_max_width_chars(SSID_CHARS + 8);
        } else {
            l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            l.set_max_width_chars(SSID_CHARS);
        }
    }
    if let Some(ssid) = target {
        let entry = h.pw_entries.borrow().get(ssid).cloned();
        let identity_entry = h.identity_entries.borrow().get(ssid).cloned();
        if entry.is_some() || identity_entry.is_some() {
            let h2 = h.clone();
            let expanded = h.expanded.clone();
            let ssid = ssid.clone();
            gtk4::glib::timeout_add_local_once(
                std::time::Duration::from_millis(crate::ui::motion::reveal_ms() as u64 + 180),
                move || {
                    if !h2.visible.get() || h2.any_entry_focused() {
                        return;
                    }
                    if !h2.should_grab_password_focus(&ssid) {
                        return;
                    }
                    if expanded.borrow().as_ref() != Some(&ssid) {
                        return;
                    }
                    let wants_identity = identity_entry.as_ref().is_some_and(|e| {
                        e.text().trim().is_empty()
                            && !h2.pending_secret_paths.borrow().contains_key(&ssid)
                    });
                    if wants_identity
                        && let Some(id_entry) = &identity_entry
                        && id_entry.is_mapped()
                    {
                        grab_focus_keep_scroll(&h2, id_entry.upcast_ref());
                        ensure_expanded_visible(&h2, &ssid);
                        return;
                    }
                    if let Some(entry) = &entry
                        && entry.is_mapped()
                    {
                        grab_focus_keep_scroll(&h2, entry.upcast_ref());
                        ensure_expanded_visible(&h2, &ssid);
                    }
                },
            );
        }
    }
}

pub(crate) fn show_error_label(h: &UiHandles, ssid: &Ssid, message: Option<&str>) {
    if let Some(label) = h.error_labels.borrow().get(ssid).cloned() {
        match message {
            Some(msg) => {
                label.set_text(msg);
                label.set_visible(true);
            }
            None => {
                label.set_text("");
                label.set_visible(false);
            }
        }
        return;
    }
    request_rebuild(h);
}

pub(crate) fn set_expanded(h: &UiHandles, ssid: Option<&Ssid>) {
    let target = ssid.cloned();
    if target.is_some() && h.hidden_expanded.get() {
        super::hidden::collapse_hidden(h);
    }
    let previous = h.expanded.borrow().clone();
    *h.focus_ssid.borrow_mut() = target.clone();
    *h.expanded.borrow_mut() = target.clone();
    let built = match target.as_ref() {
        Some(s) => h.revealers.borrow().contains_key(s),
        None => true,
    };
    clear_stale_errors(h, target.as_ref());
    if built {
        animate_expansion(h, &target);
        if target.is_some() {
            h.sync_focus();
        }
    } else {
        request_rebuild(h);
    }

    let key = target.clone().or_else(|| previous.clone());
    let card_child = {
        let map = h.revealers.borrow();
        key.as_ref()
            .and_then(|k| map.get(k))
            .and_then(|rev| rev.child())
    };
    let extra = match (&card_child, &key) {
        (Some(cardw), _) if h.scroll.width() > 0 => cardw
            .measure(gtk4::Orientation::Vertical, h.scroll.width())
            .1
            .max(0),
        _ => 0,
    };

    let reserved = match target.as_ref() {
        Some(_) if extra > 0 => {
            if let Some(k) = key.as_ref() {
                h.extra_heights.borrow_mut().insert(k.clone(), extra);
            }
            extra
        }

        Some(_) => key
            .as_ref()
            .and_then(|k| h.extra_heights.borrow().get(k).copied())
            .unwrap_or(0),
        None => {
            if let Some(k) = key.as_ref() {
                h.extra_heights.borrow_mut().remove(k);
            }
            0
        }
    };
    (h.grow)(reserved);
    if let Some(ssid) = target.as_ref()
        && let Some(row) = h.rows.borrow().get(ssid).cloned()
        && let Some(bounds) = row.compute_bounds(&h.list)
    {
        let adj = h.scroll.vadjustment();
        let page = adj.page_size();
        if page > 0.0 {
            let top = f64::from(bounds.y());
            let bottom = top + f64::from(bounds.height()) + reserved as f64;
            let max = (adj.upper() - page).max(0.0);
            if bottom > adj.value() + page {
                animate_scroll_to(h, (bottom - page).clamp(0.0, max));
            } else if top < adj.value() {
                animate_scroll_to(h, top.clamp(0.0, max));
            }
        }
    }
    h.anim_until
        .set(gtk4::glib::monotonic_time() / 1000 + crate::ui::motion::reveal_ms() as i64 + 80);
    (h.fit)();
    h.sync_focus();

    let h2 = h.clone();
    gtk4::glib::timeout_add_local_once(
        std::time::Duration::from_millis(crate::ui::motion::reveal_ms() as u64 + 40),
        move || {
            (h2.fit)();
        },
    );
}

pub(crate) fn expander(h: &UiHandles) -> Rc<dyn Fn(Option<Ssid>)> {
    let h = h.clone();
    Rc::new(move |v| {
        set_expanded(&h, v.as_ref());
    })
}

pub(crate) fn flash_error(h: &UiHandles, ssid: &Ssid, message: &str) {
    h.errors
        .borrow_mut()
        .insert(ssid.clone(), message.to_string());
    if let Some(entry) = h.pw_entries.borrow().get(ssid) {
        entry.set_visible(true);
    }
    show_error_label(h, ssid, Some(message));
}

pub(crate) fn clear_stale_errors(h: &UiHandles, keep: Option<&Ssid>) {
    let stale: Vec<Ssid> = h
        .errors
        .borrow()
        .keys()
        .filter(|s| Some(*s) != keep)
        .cloned()
        .collect();
    for ssid in stale {
        h.errors.borrow_mut().remove(&ssid);
        show_error_label(h, &ssid, None);
    }
}

pub(crate) fn set_row_connecting(h: &UiHandles, ssid: &Ssid, on: bool) {
    let Some((btn, _, _)) = h.action_btns.borrow().get(ssid).cloned() else {
        return;
    };
    btn.set_sensitive(!on);
    a11y_label(
        &btn,
        &if on {
            format!("Connecting to {}", ssid.as_str())
        } else {
            format!("Connect to {}", ssid.as_str())
        },
    );
    let inner = btn.child();
    if let Some(bx) = inner.and_then(|c| c.downcast::<gtk4::Box>().ok()) {
        let mut child = bx.first_child();
        while let Some(w) = child {
            child = w.next_sibling();
            if let Some(spin) = w.downcast_ref::<gtk4::Spinner>() {
                spin.set_visible(on);
                if on {
                    spin.start();
                } else {
                    spin.stop();
                }
            } else if let Some(l) = w.downcast_ref::<gtk4::Label>() {
                l.set_text(if on { "Connecting…" } else { "Connect" });
            }
        }
    }
}

pub(crate) fn mark_connecting(h: &UiHandles, ssid: &Ssid, with_password: bool, unsaved: bool) {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    h.connecting.borrow_mut().insert(ssid.clone(), deadline);
    if with_password {
        h.pw_attempt.borrow_mut().insert(ssid.clone());
    }
    if unsaved {
        h.unsaved_attempt.borrow_mut().insert(ssid.clone());
    }
    h.errors.borrow_mut().remove(ssid);
    if let Some(old_id) = h.refresh_intervals.borrow_mut().remove(ssid) {
        old_id.remove();
    }

    {
        let h2 = h.clone();
        let ssid_iv = ssid.clone();
        let id = gtk4::glib::timeout_add_local(Duration::from_secs(1), move || {
            if h2.connecting.borrow().get(&ssid_iv) == Some(&deadline) {
                let _ = h2.cmd_tx.try_send(BackendCmd::Refresh);
                gtk4::glib::ControlFlow::Continue
            } else {
                gtk4::glib::ControlFlow::Break
            }
        });
        h.refresh_intervals.borrow_mut().insert(ssid.clone(), id);
    }
    let h2 = h.clone();
    let ssid = ssid.clone();
    gtk4::glib::timeout_add_local_once(CONNECT_TIMEOUT, move || {
        let expired =
            h2.connecting.borrow().get(&ssid) == Some(&deadline) && Instant::now() >= deadline;
        let still_off = h2.model.borrow().active_ssid.as_ref() != Some(&ssid);
        if !expired || !still_off {
            return;
        }
        h2.connecting.borrow_mut().remove(&ssid);
        if let Some(id) = h2.refresh_intervals.borrow_mut().remove(&ssid) {
            id.remove();
        }
        let used_pw = h2.pw_attempt.borrow_mut().remove(&ssid);
        let was_unsaved = h2.unsaved_attempt.borrow_mut().remove(&ssid);
        h2.pw_drafts.borrow_mut().remove(&ssid);
        if let Some(d) = h2.eap_drafts.borrow_mut().get_mut(&ssid) {
            d.key_password.clear();
        }
        if was_unsaved {
            let _ = h2.cmd_tx.try_send(BackendCmd::Forget(ssid.clone()));
        }
        if used_pw {
            set_expanded(&h2, Some(&ssid));
            flash_error(&h2, &ssid, crate::state::MSG_WRONG_PASSWORD);
        } else {
            h2.errors
                .borrow_mut()
                .insert(ssid.clone(), crate::state::MSG_FAILED.into());
            request_rebuild(&h2);
        }
    });
}

fn aps_band(freq_mhz: Option<u32>) -> Bands {
    Bands::from_freq(freq_mhz)
}

pub(crate) struct ActiveInfo<'a> {
    pub iface: Option<&'a str>,
    pub ipv4: Option<&'a str>,
    pub ipv6: Option<&'a str>,
    pub bssid: Option<&'a str>,
    pub gateway: Option<&'a str>,
    pub dns: Option<&'a str>,
    pub freq_mhz: Option<u32>,
}

impl ActiveInfo<'_> {
    pub fn none() -> Self {
        Self {
            iface: None,
            ipv4: None,
            ipv6: None,
            bssid: None,
            gateway: None,
            dns: None,
            freq_mhz: None,
        }
    }

    fn band_name(freq_mhz: u32) -> &'static str {
        let bands = Bands::from_freq(Some(freq_mhz));
        if bands == Bands::B6G {
            "6 GHz"
        } else if bands == Bands::B5G {
            "5 GHz"
        } else if bands == Bands::B2G {
            "2.4 GHz"
        } else {
            ""
        }
    }
}

pub(crate) fn wired_row(info: &crate::state::WiredInfo, h: &UiHandles) -> gtk4::ListBoxRow {
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    vbox.set_valign(gtk4::Align::Center);
    let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    hbox.set_margin_start(8);
    hbox.set_margin_end(8);
    hbox.set_margin_top(8);
    hbox.set_margin_bottom(if info.ipv4.is_some() { 2 } else { 8 });
    let icon =
        gtk4::Image::from_icon_name(&themed_icon(&["network-wired-symbolic", "network-wired"]));
    icon.set_pixel_size(24);
    icon.set_valign(gtk4::Align::Center);
    hbox.append(&icon);
    let name_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    name_box.set_hexpand(true);
    let label = gtk4::Label::new(Some(&info.id));
    label.set_halign(gtk4::Align::Start);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_max_width_chars(24);
    name_box.append(&label);
    hbox.append(&name_box);
    hbox.append(&action_button(
        "Disconnect",
        true,
        BackendCmd::DisconnectActive,
        h,
    ));
    vbox.append(&hbox);
    if !info.iface.is_empty() {
        let l = detail_line(&format!("Device: {}", info.iface));
        l.set_margin_start(40);
        l.set_margin_end(12);
        vbox.append(&l);
    }
    if let Some(ip) = info.ipv4.as_deref() {
        let l = detail_line(&format!("IPv4: {ip}"));
        l.set_margin_start(40);
        l.set_margin_end(12);
        vbox.append(&l);
    }
    if let Some(mbps) = info.speed_mbps {
        let l = detail_line(&format!("Link: {mbps} Mb/s"));
        l.set_margin_start(40);
        l.set_margin_end(12);
        vbox.append(&l);
    }
    let last = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    last.set_margin_bottom(8);
    vbox.append(&last);
    let row = gtk4::ListBoxRow::new();
    row.set_child(Some(&vbox));
    row.set_activatable(false);
    row.add_css_class("rnet-row");
    row
}

fn connect_action_button(ap: &Ap, h: &UiHandles) -> gtk4::Button {
    let ssid = ap.ssid.clone();
    let secured = ap.security.is_secured();
    let enterprise = ap.security.is_enterprise();
    let wep = ap.security.is_wep();
    let saved = ap.saved;
    let h2 = h.clone();
    let already_connecting = h.connecting.borrow().contains_key(&ap.ssid);
    let btn = gtk4::Button::new();
    btn.add_css_class("flat");
    btn.add_css_class("rnet-action");
    btn.set_sensitive(!already_connecting);
    let spin = gtk4::Spinner::new();
    spin.set_size_request(14, 14);
    spin.set_visible(already_connecting);
    if already_connecting {
        spin.start();
    }
    let status_label = gtk4::Label::new(Some(if already_connecting {
        "Connecting…"
    } else {
        "Connect"
    }));
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bx.append(&spin);
    bx.append(&status_label);
    btn.set_child(Some(&bx));
    btn.connect_clicked(move |_| {
            if h2.connecting.borrow().contains_key(&ssid) {
                return;
            }
            if enterprise {
                let pw_typed = h2
                    .pw_drafts
                    .borrow()
                    .get(&ssid)
                    .is_some_and(|p| !p.is_empty());
                let id_typed = h2
                    .identity_drafts
                    .borrow()
                    .get(&ssid)
                    .is_some_and(|i| !i.trim().is_empty());
                let has_pending = h2.pending_secret_paths.borrow().contains_key(&ssid);
                let draft = h2.eap_draft(&ssid);
                let is_tls = draft.method.trim().eq_ignore_ascii_case("tls");
                let tls_ready = draft
                    .cert_bytes
                    .as_ref()
                    .is_some_and(|b| !b.is_empty())
                    && draft.key_bytes.as_ref().is_some_and(|b| !b.is_empty());
                if super::enterprise::enterprise_connect_ready(pw_typed, tls_ready, id_typed, has_pending, saved, is_tls)
                {
                    super::enterprise::submit_enterprise(&h2, &ssid, saved);
                    return;
                }
                if saved && !has_pending {
                    mark_connecting(&h2, &ssid, false, false);
                    set_row_connecting(&h2, &ssid, true);
                    if h2
                        .cmd_tx
                        .try_send(BackendCmd::ConnectSaved(ssid.clone()))
                        .is_err()
                    {
                        h2.connecting.borrow_mut().remove(&ssid);
                        set_row_connecting(&h2, &ssid, false);
                    }
                    h2.sync_focus();
                    return;
                }
                if let Some(entry) = h2.identity_entries.borrow().get(&ssid).cloned() {
                    entry.grab_focus();
                } else if let Some(entry) = h2.pw_entries.borrow().get(&ssid).cloned() {
                    entry.grab_focus();
                }
                return;
            }
            let typed = h2
                .pw_drafts
                .borrow()
                .get(&ssid)
                .map(|p| super::enterprise::password_problem(p).is_none())
                .unwrap_or(false);
            if secured && typed {
                super::enterprise::submit_password(&h2, &ssid, saved);
            } else if !secured {
                mark_connecting(&h2, &ssid, false, false);
                set_row_connecting(&h2, &ssid, true);
                if h2
                    .cmd_tx
                    .try_send(BackendCmd::ConnectOpen(ssid.clone()))
                    .is_err()
                {
                    tracing::warn!(ssid = %ssid.as_str(), "connect command dropped: backend channel full");
                    h2.connecting.borrow_mut().remove(&ssid);
                    set_row_connecting(&h2, &ssid, false);
                }
            } else if saved {
                mark_connecting(&h2, &ssid, false, false);
                set_row_connecting(&h2, &ssid, true);
                if h2
                    .cmd_tx
                    .try_send(BackendCmd::ConnectSaved(ssid.clone()))
                    .is_err()
                {
                    tracing::warn!(ssid = %ssid.as_str(), "connect-saved command dropped: backend channel full");
                    h2.connecting.borrow_mut().remove(&ssid);
                    set_row_connecting(&h2, &ssid, false);
                }
            } else if secured {
                if wep {
                    super::placement::open_editor();
                } else if let Some(entry) = h2.pw_entries.borrow().get(&ssid).cloned() {
                    entry.grab_focus();
                }
                return;
            }
            h2.sync_focus();
        },
    );
    a11y_label(&btn, &format!("Connect to {}", ap.ssid.as_str()));
    btn
}
fn forget_button(ap: &crate::state::Ap, h: &UiHandles) -> gtk4::Button {
    let ssid = ap.ssid.clone();
    let h2 = h.clone();
    let forget = gtk4::Button::with_label("Forget");
    forget.add_css_class("flat");
    forget.set_tooltip_text(Some("Forget network"));
    a11y_label(&forget, &format!("Forget {}", ap.ssid.as_str()));
    forget.connect_clicked(move |_| {
        if h2
            .cmd_tx
            .try_send(BackendCmd::Forget(ssid.clone()))
            .is_err()
        {
            tracing::warn!(ssid = %ssid.as_str(), "forget command dropped; backend channel full");
            h2.errors
                .borrow_mut()
                .insert(ssid.clone(), "Couldn't reach backend; try again".into());
            show_error_label(&h2, &ssid, Some("Couldn't reach backend; try again"));
        }
    });
    forget
}

pub(crate) fn ap_row(
    ap: &Ap,
    is_active: bool,
    active: ActiveInfo<'_>,
    expanded: bool,
    err: Option<String>,
    h: &UiHandles,
    set_expanded: Rc<dyn Fn(Option<Ssid>)>,
) -> gtk4::ListBoxRow {
    let ActiveInfo {
        iface,
        ipv4,
        ipv6,
        bssid,
        gateway,
        dns,
        freq_mhz,
    } = active;
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    vbox.set_valign(gtk4::Align::Center);
    let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    hbox.set_margin_start(8);
    hbox.set_margin_end(8);
    hbox.set_margin_top(if is_active { 8 } else { 4 });
    hbox.set_margin_bottom(if is_active { 8 } else { 4 });
    hbox.set_cursor_from_name(Some("pointer"));

    let vbox_g = vbox.downgrade();
    let ssid = ap.ssid.clone();
    let se = set_expanded.clone();
    let h2 = h.clone();
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.connect_pressed(move |_, _, x, y| {
        if h2.connecting.borrow().contains_key(&ssid) {
            return;
        }
        if let Some(vbox_g) = vbox_g.upgrade() {
            let target = vbox_g.pick(x, y, gtk4::PickFlags::DEFAULT);
            let Some(target) = target else { return };
            let mut w: Option<gtk4::Widget> = Some(target);
            while let Some(cur) = w {
                if cur.is::<gtk4::Button>() || cur.is::<gtk4::Entry>() || cur.is::<gtk4::DropDown>()
                {
                    return;
                }
                w = cur.parent();
            }
        }
        let is_exp = h2.expanded.borrow().as_ref() == Some(&ssid);
        se(if is_exp { None } else { Some(ssid.clone()) });
    });
    vbox.add_controller(click);

    let (sig, set_strength) = net_icon_live(ap.strength, ap.security.is_secured());
    hbox.append(&sig);
    h.strength_setters
        .borrow_mut()
        .insert(ap.ssid.clone(), set_strength);

    let name_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    if is_active && (ipv4.is_some() || h.model.borrow().no_internet) {
        name_inner.set_margin_top(6);
    }
    let name_box = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
    name_box.set_hexpand(true);
    name_box.append(&name_inner);
    let ssid = gtk4::Label::new(Some(ap.ssid.as_str()));
    ssid.set_valign(gtk4::Align::Center);
    ssid.set_halign(gtk4::Align::Start);
    ssid.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    ssid.set_max_width_chars(SSID_CHARS);
    h.ssid_labels
        .borrow_mut()
        .insert(ap.ssid.clone(), ssid.clone());
    name_inner.append(&ssid);

    let add_badge = |txt: &str| {
        let extra = gtk4::Label::new(Some(txt));
        extra.add_css_class("dim-label");
        name_inner.append(&extra);
    };
    let add_chip = |txt: &str| {
        let chip = gtk4::Label::new(Some(txt));
        chip.add_css_class("rnet-chip");
        chip.set_valign(gtk4::Align::Center);
        name_inner.append(&chip);
    };
    let bands = if is_active {
        ap.bands | aps_band(freq_mhz.or(ap.freq_mhz))
    } else {
        ap.bands
    };
    let band_label = bands.label();
    if !band_label.is_empty() {
        add_chip(&band_label);
    }
    if ap.saved && !is_active {
        let saved = gtk4::Label::new(Some("saved"));
        saved.add_css_class("rnet-chip-saved");
        saved.set_valign(gtk4::Align::Center);
        saved.set_tooltip_text(Some("Saved network"));
        name_inner.append(&saved);
    }
    if is_active {
        let mut parts: Vec<String> = Vec::new();
        if let Some(ip) = ipv4 {
            parts.push(format!("IPv4: {ip}"));
        }
        if h.model.borrow().no_internet {
            parts.push("No internet".to_string());
        }
        if !parts.is_empty() {
            let sub = gtk4::Label::new(Some(&parts.join(" \u{00b7} ")));
            sub.set_halign(gtk4::Align::Start);
            sub.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            sub.set_max_width_chars(SSID_CHARS);
            sub.add_css_class("dim-label");
            sub.add_css_class("rnet-subtitle");
            name_box.append(&sub);
        }
    }
    hbox.append(&name_box);

    let card_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    card_actions.set_halign(gtk4::Align::End);
    card_actions.set_margin_top(8);
    h.card_actions
        .borrow_mut()
        .insert(ap.ssid.clone(), card_actions.clone());

    if is_active {
        hbox.append(&action_button(
            "Disconnect",
            true,
            BackendCmd::DisconnectActive,
            h,
        ));
    } else {
        let action = connect_action_button(ap, h);
        let slot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        h.action_btns.borrow_mut().insert(
            ap.ssid.clone(),
            (action.clone(), hbox.clone(), slot.clone()),
        );
        hbox.append(&slot);
        if expanded && ap.security.is_secured() {
            card_actions.append(&action);
        } else {
            hbox.append(&action);
        }
    }
    if ap.security.is_enterprise() {
        add_chip("enterprise");
    } else if ap.security.is_wep() {
        add_badge("WEP");
        let cfg = gtk4::Button::with_label("Configure");
        cfg.add_css_class("flat");
        cfg.set_tooltip_text(Some("Open connection settings"));
        cfg.connect_clicked(move |_| super::placement::open_editor());
        hbox.append(&cfg);
    }

    {
        let ssid = ap.ssid.clone();
        let se = set_expanded.clone();
        let h2 = h.clone();
        let chev_img = gtk4::Image::from_icon_name(&themed_icon(&[if expanded {
            "pan-up-symbolic"
        } else {
            "pan-down-symbolic"
        }]));
        chev_img.set_pixel_size(16);
        let chev = gtk4::Button::new();
        chev.set_child(Some(&chev_img));
        chev.add_css_class("flat");
        chev.add_css_class("rnet-chev");
        chev.set_tooltip_text(Some("Details"));
        chev.set_focus_on_click(false);
        a11y_label(&chev, &format!("Details for {}", ap.ssid.as_str()));
        chev.connect_clicked(move |_| {
            if h2.connecting.borrow().contains_key(&ssid) {
                return;
            }
            let is_exp = h2.expanded.borrow().as_ref() == Some(&ssid);
            se(if is_exp { None } else { Some(ssid.clone()) });
        });
        h.chevrons.borrow_mut().insert(ap.ssid.clone(), chev_img);
        hbox.append(&chev);
    }
    {
        let mut child = hbox.first_child();
        while let Some(c) = child {
            c.set_valign(gtk4::Align::Center);
            child = c.next_sibling();
        }
    }
    vbox.append(&hbox);

    let details = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    details.set_margin_top(6);
    details.set_margin_start(40);
    details.set_margin_end(12);
    details.set_margin_bottom(10);

    if is_active {
        if h.model.borrow().no_internet {
            let warn = gtk4::Label::new(Some(
                "No internet connection — a sign-in page may be required",
            ));
            warn.set_halign(gtk4::Align::Start);
            warn.add_css_class("error");
            warn.set_wrap(true);
            details.append(&warn);
            let open = action_button_with("Open sign-in page", false, || {
                super::placement::open_url("http://connectivitycheck.gstatic.com/generate_204");
            });
            details.append(&open);
        }
        if let Some(dev) = iface {
            details.append(&copyable_line("Device", dev));
        }
        if let Some(ip) = ipv4 {
            details.append(&copyable_line("IPv4", ip));
        }
        if let Some(ip) = ipv6 {
            details.append(&copyable_line("IPv6", ip));
        }
        if let Some(mac) = bssid {
            details.append(&copyable_line("BSSID", mac));
        }
        if let Some(gw) = gateway {
            details.append(&copyable_line("Gateway", gw));
        }
        if let Some(dns) = dns {
            details.append(&copyable_line("DNS", dns));
        }
        if let Some(f) = freq_mhz.or(ap.freq_mhz) {
            let band = ActiveInfo::band_name(f);
            if !band.is_empty() {
                details.append(&detail_line(&format!("Band: {band}")));
            }
        }
        let (up, down) = *h.speeds.borrow();
        let speed_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
        let down_label = detail_line(&format!("↓ {}", crate::state::format_rate(down)));
        let up_label = detail_line(&format!("↑ {}", crate::state::format_rate(up)));
        speed_row.append(&down_label);
        speed_row.append(&up_label);
        details.append(&speed_row);
        *h.speed_labels.borrow_mut() = Some((down_label, up_label));
    } else if !ap.security.is_secured() {
        let l = gtk4::Label::new(Some("Open network"));
        l.set_halign(gtk4::Align::Start);
        l.add_css_class("dim-label");
        details.append(&l);
        if ap.saved {
            card_actions.append(&forget_button(ap, h));
        }
        details.append(&card_actions);
    } else if ap.security.is_enterprise() {
        let err_label = {
            let el = gtk4::Label::new(Some(err.as_deref().unwrap_or("")));
            el.set_halign(gtk4::Align::Start);
            el.add_css_class("error");
            el.set_wrap(true);
            el.set_visible(err.is_some());
            details.append(&el);
            h.error_labels
                .borrow_mut()
                .insert(ap.ssid.clone(), el.clone());
            el
        };
        let _ = err_label;
        let l = detail_line("Enterprise network");
        details.append(&l);
        let entry = super::enterprise::enterprise_fields(ap, h, &details);
        let needs_pw =
            !ap.saved || err.is_some() || h.pending_secret_paths.borrow().contains_key(&ap.ssid);
        entry.set_visible(needs_pw);
        if ap.saved {
            card_actions.append(&forget_button(ap, h));
        }
        details.append(&card_actions);
    } else if ap.security.is_wep() {
        let el = gtk4::Label::new(Some(err.as_deref().unwrap_or("")));
        el.set_halign(gtk4::Align::Start);
        el.add_css_class("error");
        el.set_wrap(true);
        el.set_visible(err.is_some());
        details.append(&el);
        h.error_labels
            .borrow_mut()
            .insert(ap.ssid.clone(), el.clone());
        let l = gtk4::Label::new(Some("WEP network — configure the key in Network settings"));
        l.set_halign(gtk4::Align::Start);
        l.add_css_class("dim-label");
        l.set_wrap(true);
        details.append(&l);
        if ap.saved {
            card_actions.append(&forget_button(ap, h));
        }
        details.append(&card_actions);
    } else {
        let err_label = {
            let el = gtk4::Label::new(Some(err.as_deref().unwrap_or("")));
            el.set_halign(gtk4::Align::Start);
            el.add_css_class("error");
            el.set_wrap(true);
            el.set_visible(err.is_some());
            details.append(&el);
            h.error_labels
                .borrow_mut()
                .insert(ap.ssid.clone(), el.clone());
            el
        };
        let show_pw = ap.security.is_secured();
        if show_pw {
            let entry = super::enterprise::password_fields(ap, h, &details, err_label, false);
            entry.set_visible(!ap.saved || err.is_some());
            super::enterprise::register_pw_fields(h, ap, entry);
        }
        if ap.saved {
            card_actions.append(&forget_button(ap, h));
        }
        details.append(&card_actions);
    }

    let revealer = gtk4::Revealer::new();
    revealer.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
    revealer.set_transition_duration(crate::ui::motion::reveal_ms());
    revealer.set_child(Some(&details));
    revealer.set_reveal_child(expanded);
    h.revealers
        .borrow_mut()
        .insert(ap.ssid.clone(), revealer.clone());
    vbox.append(&revealer);

    let row = gtk4::ListBoxRow::new();
    row.set_child(Some(&vbox));
    row.set_activatable(false);
    row.add_css_class("rnet-row");
    row
}

#[cfg(test)]
mod tests {
    use super::ActiveInfo;
    use super::scroll_span_ms;
    use crate::ui::enterprise::{enterprise_connect_ready, enterprise_problem};

    #[test]
    fn scroll_span_scales_and_caps() {
        assert_eq!(scroll_span_ms(180, 0.0), 180);
        assert_eq!(scroll_span_ms(180, 300.0), 180);
        assert_eq!(scroll_span_ms(180, 600.0), 360);
        assert_eq!(scroll_span_ms(180, 700.0), 420);
        assert_eq!(scroll_span_ms(180, 5000.0), 420);
        assert_eq!(scroll_span_ms(0, 600.0), 0);
    }

    #[test]
    fn band_name_uses_bands_ranges() {
        assert_eq!(ActiveInfo::band_name(0), "");
        assert_eq!(ActiveInfo::band_name(2399), "");
        assert_eq!(ActiveInfo::band_name(2400), "2.4 GHz");
        assert_eq!(ActiveInfo::band_name(4899), "2.4 GHz");
        assert_eq!(ActiveInfo::band_name(4900), "5 GHz");
        assert_eq!(ActiveInfo::band_name(5924), "5 GHz");
        assert_eq!(ActiveInfo::band_name(5925), "6 GHz");
    }

    #[test]
    fn password_problem_table() {
        assert_eq!(
            crate::ui::enterprise::password_problem("short"),
            Some(crate::ui::enterprise::MSG_PASSWORD_SHORT)
        );
        assert!(crate::ui::enterprise::password_problem(&"a".repeat(63)).is_none());
        assert_eq!(
            crate::ui::enterprise::password_problem(&"g".repeat(64)),
            Some(crate::ui::enterprise::MSG_PASSWORD_LONG)
        );
        assert!(crate::ui::enterprise::password_problem(&"ab".repeat(32)).is_none());
        assert!(crate::ui::enterprise::password_problem(" pass1234").is_some());
        assert!(crate::ui::enterprise::password_problem("pass1234 ").is_some());
        assert!(crate::ui::enterprise::password_problem("pass\n1234").is_some());
        assert!(crate::ui::enterprise::password_problem("pass 1234").is_none());
    }

    #[test]
    fn enterprise_ready_matrix() {
        let r = enterprise_connect_ready;
        assert!(r(true, false, true, false, false, false));
        assert!(!r(true, false, false, false, false, false));
        assert!(r(true, false, false, false, true, false));
        assert!(r(true, false, false, true, false, false));
        assert!(!r(false, false, true, false, false, false));
        assert!(r(false, true, false, false, false, true));
        assert!(!r(false, false, false, false, false, true));
        assert!(r(true, false, false, false, false, true));
    }

    #[test]
    fn enterprise_problem_table() {
        assert!(enterprise_problem("user", "pw", false).is_none());
        assert!(enterprise_problem(&"a".repeat(256), "pw", false).is_some());
        assert!(enterprise_problem("us\ner", "pw", false).is_some());
        assert!(enterprise_problem("user", &"a".repeat(256), false).is_some());
        assert!(enterprise_problem("user", &"a".repeat(256), true).is_none());
        assert!(enterprise_problem("", "", false).is_none());
    }
}
