use gtk4::prelude::*;

use super::list::refresh_list;
use super::placement::open_editor;
use super::row::{action_button_with, section_label};
use super::state::UiHandles;
use super::theme::themed_icon;
use crate::state::BackendCmd;

pub(crate) fn hotspot_section_row(h: &UiHandles) -> gtk4::ListBoxRow {
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    vbox.set_margin_start(8);
    vbox.set_margin_end(8);
    vbox.set_margin_top(8);
    vbox.set_margin_bottom(8);

    if let Some(e) = h.hotspot_error.borrow().clone() {
        let el = gtk4::Label::new(Some(&e));
        el.set_halign(gtk4::Align::Start);
        el.add_css_class("error");
        el.set_wrap(true);
        vbox.append(&el);
    }

    let pending = h.hotspot_pending.get();
    if pending != 0 {
        let status = gtk4::Label::new(Some(if pending == 1 {
            "Starting hotspot…"
        } else {
            "Stopping hotspot…"
        }));
        status.set_halign(gtk4::Align::Start);
        status.add_css_class("dim-label");
        vbox.append(&status);
    }

    let saved = h.model.borrow().hotspot.clone();
    if saved.as_ref().is_some_and(|x| x.active) {
        let Some(hs) = saved else {
            let row = gtk4::ListBoxRow::new();
            row.set_activatable(false);
            return row;
        };
        let hbox = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let icon = gtk4::Image::from_icon_name(&themed_icon(&[
            "network-wireless-hotspot-symbolic",
            "network-wireless-symbolic",
        ]));
        icon.set_pixel_size(24);
        hbox.append(&icon);
        let name = gtk4::Label::new(Some(&hs.ssid));
        name.set_halign(gtk4::Align::Start);
        name.set_hexpand(true);
        hbox.append(&name);
        let edit = gtk4::Button::with_label("Edit");
        edit.add_css_class("flat");
        edit.set_tooltip_text(Some("Edit"));
        edit.connect_clicked(move |_| open_editor());
        hbox.append(&edit);
        let stop = action_button_with("Stop", true, {
            let h = h.clone();
            move || {
                if h.hotspot_pending.get() != 0 {
                    return;
                }
                set_hotspot_pending(&h, 2);
                if h.cmd_tx.try_send(BackendCmd::StopHotspot).is_err() {
                    h.hotspot_pending.set(0);
                    h.hotspot_btn.set_sensitive(true);
                    *h.hotspot_error.borrow_mut() =
                        Some("Couldn't reach backend; try again".into());
                    refresh_list(&h);
                }
            }
        });
        stop.set_sensitive(pending == 0);
        hbox.append(&stop);
        vbox.append(&hbox);
        if let Some(psk) = hs.psk.as_deref() {
            let key_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            let caption = gtk4::Label::new(Some("Password:"));
            caption.set_halign(gtk4::Align::Start);
            caption.add_css_class("dim-label");
            key_row.append(&caption);
            let key = gtk4::PasswordEntry::new();
            key.add_css_class("rnet-field");
            key.set_text(psk);
            key.set_editable(false);
            key.set_show_peek_icon(true);
            key.set_hexpand(true);
            key.set_halign(gtk4::Align::Fill);
            key_row.append(&key);
            vbox.append(&key_row);
        }
    } else {
        if h.hotspot_ssid.borrow().is_empty() {
            *h.hotspot_ssid.borrow_mut() = String::from("RnetHotspot");
        }
        let uplink = if let Some(wired) = h.model.borrow().wired.clone() {
            format!("Sharing via {}", wired.id)
        } else if let Some(active) = UiHandles::active_ssid(&h.model.borrow()) {
            format!("Note: starting will disconnect {active}")
        } else {
            "No internet connection to share".to_string()
        };
        let uplink_label = gtk4::Label::new(Some(&uplink));
        uplink_label.set_halign(gtk4::Align::Start);
        uplink_label.add_css_class("dim-label");
        uplink_label.set_wrap(true);
        vbox.append(&uplink_label);

        let ssid_entry = gtk4::Entry::new();
        ssid_entry.add_css_class("rnet-field");
        ssid_entry.set_icon_from_icon_name(
            gtk4::EntryIconPosition::Primary,
            Some("network-wireless-symbolic"),
        );
        ssid_entry.set_placeholder_text(Some("Name"));
        ssid_entry.set_text(&h.hotspot_ssid.borrow().clone());
        UiHandles::track_entry(&h.hotspot_entries, &ssid_entry.clone().upcast());
        vbox.append(&ssid_entry);

        let pass_entry = gtk4::PasswordEntry::new();
        pass_entry.add_css_class("rnet-field");
        pass_entry.set_width_chars(12);
        pass_entry.set_show_peek_icon(true);
        pass_entry.set_placeholder_text(Some("Password"));
        pass_entry.set_text(&h.hotspot_psk.borrow().clone());
        UiHandles::track_entry(&h.hotspot_entries, &pass_entry.clone().upcast());
        vbox.append(&pass_entry);

        let btn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        btn_row.set_halign(gtk4::Align::End);
        let cancel = gtk4::Button::with_label("Close");
        cancel.add_css_class("flat");
        let start = gtk4::Button::with_label("Start");
        start.set_sensitive(
            pending == 0
                && !ssid_entry.text().trim().is_empty()
                && (8..=63).contains(&pass_entry.text().len()),
        );
        btn_row.append(&cancel);
        btn_row.append(&start);
        vbox.append(&btn_row);

        {
            let h = h.clone();
            cancel.connect_clicked(move |_| {
                h.hotspot_error.borrow_mut().take();
                collapse_hotspot(&h);
            });
        }
        {
            let start_w = start.downgrade();
            let pass_w = pass_entry.downgrade();
            let draft_ssid = h.hotspot_ssid.clone();
            let draft_psk = h.hotspot_psk.clone();
            ssid_entry.connect_changed(move |e| {
                *draft_ssid.borrow_mut() = e.text().to_string();
                let Some(pass) = pass_w.upgrade() else {
                    return;
                };
                *draft_psk.borrow_mut() = pass.text().to_string();
                let Some(start) = start_w.upgrade() else {
                    return;
                };
                start.set_sensitive(
                    !e.text().trim().is_empty() && (8..=63).contains(&pass.text().len()),
                );
            });
        }
        {
            let start_w = start.downgrade();
            let ssid_w = ssid_entry.downgrade();
            let draft_psk = h.hotspot_psk.clone();
            pass_entry.connect_changed(move |e| {
                *draft_psk.borrow_mut() = e.text().to_string();
                let Some(ssid) = ssid_w.upgrade() else {
                    return;
                };
                let Some(start) = start_w.upgrade() else {
                    return;
                };
                start.set_sensitive(
                    !ssid.text().trim().is_empty() && (8..=63).contains(&e.text().len()),
                );
            });
        }
        {
            let h = h.clone();
            let ssid_w = ssid_entry.downgrade();
            let pass_w = pass_entry.downgrade();
            start.connect_clicked(move |btn| {
                if h.hotspot_pending.get() != 0 {
                    return;
                }
                let Some(ssid_entry) = ssid_w.upgrade() else {
                    return;
                };
                let Some(pass_entry) = pass_w.upgrade() else {
                    return;
                };
                let ssid = ssid_entry.text().trim().to_string();
                let psk = pass_entry.text().to_string();
                if ssid.is_empty() {
                    *h.hotspot_error.borrow_mut() = Some("Enter a name".into());
                    refresh_list(&h);
                    return;
                }
                if ssid.len() > 32 {
                    *h.hotspot_error.borrow_mut() =
                        Some("Hotspot name is too long (32-byte limit)".into());
                    refresh_list(&h);
                    return;
                }
                if !(8..=63).contains(&psk.len()) {
                    *h.hotspot_error.borrow_mut() = Some("Password must be 8-63 characters".into());
                    refresh_list(&h);
                    return;
                }
                if !psk.is_ascii() {
                    *h.hotspot_error.borrow_mut() =
                        Some("Password must use ASCII characters".into());
                    refresh_list(&h);
                    return;
                }
                h.hotspot_error.borrow_mut().take();
                *h.hotspot_ssid.borrow_mut() = ssid.clone();
                *h.hotspot_psk.borrow_mut() = psk.clone();
                btn.grab_focus();
                btn.set_sensitive(false);
                set_hotspot_pending(&h, 1);
                if h.cmd_tx
                    .try_send(BackendCmd::CreateHotspot {
                        ssid: ssid.into(),
                        psk: psk.into(),
                    })
                    .is_err()
                {
                    h.hotspot_pending.set(0);
                    h.hotspot_btn.set_sensitive(true);
                    btn.set_sensitive(true);
                    *h.hotspot_error.borrow_mut() =
                        Some("Couldn't reach backend; try again".into());
                }
                refresh_list(&h);
            });
        }
    }

    let row = gtk4::ListBoxRow::new();
    row.set_child(Some(&vbox));
    row.set_activatable(false);
    row
}

pub(crate) fn set_hotspot_pending(h: &UiHandles, value: u8) {
    h.hotspot_pending.set(value);
    h.hotspot_btn.set_sensitive(value == 0);
    if value != 0 {
        let h2 = h.clone();
        gtk4::glib::timeout_add_local_once(std::time::Duration::from_secs(90), move || {
            if h2.hotspot_pending.get() == value {
                h2.hotspot_pending.set(0);
                h2.hotspot_btn.set_sensitive(true);
                refresh_list(&h2);
            }
        });
    }
}

pub(crate) fn hotspot_shown(h: &UiHandles) -> bool {
    h.hotspot_expanded.get()
        || UiHandles::hotspot_active(&h.model.borrow())
        || h.hotspot_error.borrow().is_some()
}

pub(crate) fn ensure_hotspot_card(h: &UiHandles) -> (gtk4::Revealer, gtk4::ListBoxRow) {
    let build = || {
        let holder = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        holder.append(&section_label("Hotspot"));
        holder.append(&hotspot_section_row(h));
        let row = gtk4::ListBoxRow::new();
        row.set_activatable(false);
        row.set_selectable(false);
        row.set_child(Some(&holder));
        row
    };
    if let Some((rev, wrap)) = h.hotspot_card.borrow().clone() {
        h.hotspot_entries.borrow_mut().clear();
        rev.set_child(Some(&build()));
        return (rev, wrap);
    }
    let rev = gtk4::Revealer::new();
    rev.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
    rev.set_transition_duration(crate::ui::motion::reveal_ms());
    rev.set_reveal_child(false);
    rev.set_child(Some(&build()));
    {
        let expanded = h.hotspot_expanded.clone();
        rev.connect_map(move |r| {
            if expanded.get() {
                r.set_reveal_child(true);
            }
        });
    }
    let wrap = gtk4::ListBoxRow::new();
    wrap.set_activatable(false);
    wrap.set_selectable(false);
    wrap.set_child(Some(&rev));
    let pair = (rev.clone(), wrap.clone());
    *h.hotspot_card.borrow_mut() = Some(pair.clone());
    pair
}

pub(crate) fn expand_hotspot(h: &UiHandles) {
    if h.expanded.borrow().is_some() {
        super::row::set_expanded(h, None);
    }
    if h.hidden_expanded.get() {
        super::hidden::collapse_hidden(h);
    }
    h.hotspot_closing.set(false);
    h.hotspot_expanded.set(true);
    h.hotspot_error.borrow_mut().take();
    let (rev, row) = ensure_hotspot_card(h);
    h.anim_until
        .set(gtk4::glib::monotonic_time() / 1000 + crate::ui::motion::REVEAL_MS as i64);
    if row.parent().is_none() {
        refresh_list(h);
    }
    let extra = rev
        .child()
        .filter(|_| h.scroll.width() > 0)
        .map(|c| {
            c.measure(gtk4::Orientation::Vertical, h.scroll.width())
                .1
                .max(0)
        })
        .unwrap_or(0);
    if extra > 0 {
        h.hotspot_extra.set(extra);
        (h.grow)(extra);
    }
    if rev.is_mapped() {
        rev.set_reveal_child(true);
    }
    let h2 = h.clone();
    gtk4::glib::timeout_add_local_once(
        std::time::Duration::from_millis(crate::ui::motion::REVEAL_MS as u64 + 40),
        move || {
            (h2.fit)();
        },
    );
}

pub(crate) fn collapse_hotspot(h: &UiHandles) {
    h.hotspot_extra.set(0);
    h.hotspot_expanded.set(false);
    h.hotspot_error.borrow_mut().take();
    let card = h.hotspot_card.borrow().clone();
    let Some((rev, _)) = card else {
        refresh_list(h);
        return;
    };
    h.hotspot_closing.set(true);
    let card_h = rev
        .child()
        .filter(|_| h.scroll.width() > 0)
        .map(|c| {
            c.measure(gtk4::Orientation::Vertical, h.scroll.width())
                .1
                .max(0)
        })
        .unwrap_or(0);
    h.anim_until
        .set(gtk4::glib::monotonic_time() / 1000 + crate::ui::motion::REVEAL_MS as i64);
    (h.grow)(0);
    tracing::debug!(
        reveals = rev.reveals_child(),
        shown = rev.is_child_revealed(),
        mapped = rev.is_mapped(),
        card_h,
        "collapsing hotspot card"
    );
    rev.set_reveal_child(false);
    let h2 = h.clone();
    let closing = h.hotspot_closing.clone();
    gtk4::glib::timeout_add_local_once(
        std::time::Duration::from_millis(
            (crate::ui::motion::REVEAL_MS + crate::ui::motion::CLOSE_DELAY_MS + 20) as u64,
        ),
        move || {
            closing.set(false);
            refresh_list(&h2);
            (h2.fit)();
        },
    );
}
