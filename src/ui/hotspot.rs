use gtk4::prelude::*;

use super::list::refresh_list;
use super::placement::open_editor_checked;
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

    let el = gtk4::Label::new(h.hotspot_error.borrow().as_deref());
    el.set_halign(gtk4::Align::Start);
    el.add_css_class("error");
    el.set_wrap(true);
    el.set_visible(h.hotspot_error.borrow().is_some());
    *h.hotspot_error_label.borrow_mut() = Some(el.clone());
    vbox.append(&el);

    let pending = effective_pending(h);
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
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        name.set_tooltip_text(Some(&hs.ssid));
        hbox.append(&name);
        let edit = gtk4::Button::with_label("Edit");
        edit.add_css_class("flat");
        edit.set_tooltip_text(Some("Edit connections"));
        edit.set_sensitive(pending == 0);
        {
            let h = h.clone();
            edit.connect_clicked(move |_| {
                if !open_editor_checked() {
                    *h.hotspot_error.borrow_mut() =
                        Some("Couldn't open the connection editor".into());
                    flash_hotspot_error(&h);
                }
            });
        }
        hbox.append(&edit);
        let stop = action_button_with("Stop", true, {
            let h = h.clone();
            move || {
                if h.hotspot_pending.get() != 0 {
                    return;
                }
                set_hotspot_pending(&h, 2);
                try_send_hotspot(&h, BackendCmd::StopHotspot);
            }
        });
        stop.set_sensitive(pending == 0);
        hbox.append(&stop);
        vbox.append(&hbox);
        if hs.secured {
            let key_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            let caption = gtk4::Label::new(Some("Password:"));
            caption.set_halign(gtk4::Align::Start);
            caption.add_css_class("dim-label");
            key_row.append(&caption);
            let key = gtk4::PasswordEntry::new();
            key.add_css_class("rnet-field");
            key.set_text(hs.psk.as_deref().unwrap_or(""));
            if hs.psk.is_none() {
                key.set_placeholder_text(Some("Password unavailable"));
            }
            key.set_editable(false);
            key.set_show_peek_icon(true);
            key.set_hexpand(true);
            key.set_halign(gtk4::Align::Fill);
            key_row.append(&key);
            vbox.append(&key_row);
        }
    } else {
        if !h.hotspot_ssid_dirty.get() && h.hotspot_ssid.borrow().is_empty() {
            *h.hotspot_ssid.borrow_mut() = String::from("RnetHotspot");
        }
        let (radio_ready, wired_id, active_ssid) = {
            let m = h.model.borrow();
            (
                m.nm_online && m.wifi_enabled,
                m.wired.clone().map(|w| w.id),
                UiHandles::active_ssid(&m).map(|s| s.to_string()),
            )
        };
        let uplink = if !radio_ready {
            let m = h.model.borrow();
            if m.nm_online {
                "Wi-Fi is off".to_string()
            } else {
                "NetworkManager unavailable".to_string()
            }
        } else if let Some(wired) = wired_id {
            format!("Sharing via {wired}")
        } else if let Some(active) = active_ssid {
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
        ssid_entry.set_sensitive(pending == 0);
        UiHandles::track_entry(&h.hotspot_entries, &ssid_entry.clone().upcast());
        vbox.append(&ssid_entry);

        let pass_entry = gtk4::PasswordEntry::new();
        pass_entry.add_css_class("rnet-field");
        pass_entry.set_width_chars(12);
        pass_entry.set_show_peek_icon(true);
        pass_entry.set_placeholder_text(Some("Password"));
        pass_entry.set_text(h.hotspot_psk.borrow().as_str());
        pass_entry.set_sensitive(pending == 0);
        UiHandles::track_entry(&h.hotspot_entries, &pass_entry.clone().upcast());
        vbox.append(&pass_entry);

        let btn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        btn_row.set_halign(gtk4::Align::End);
        let cancel = gtk4::Button::with_label("Close");
        cancel.add_css_class("flat");
        let start = gtk4::Button::with_label("Start");
        start.set_sensitive(hotspot_form_ready(
            pending,
            &ssid_entry.text(),
            &pass_entry.text(),
            radio_ready,
        ));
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
            let h = h.clone();
            let start_w = start.downgrade();
            let pass_w = pass_entry.downgrade();
            ssid_entry.connect_changed(move |e| {
                h.hotspot_ssid_dirty.set(true);
                *h.hotspot_ssid.borrow_mut() = e.text().to_string();
                let Some(pass) = pass_w.upgrade() else {
                    return;
                };
                *h.hotspot_psk.borrow_mut() = crate::state::Secret::from(pass.text().to_string());
                let Some(start) = start_w.upgrade() else {
                    return;
                };
                let radio_ready = {
                    let m = h.model.borrow();
                    m.nm_online && m.wifi_enabled
                };
                start.set_sensitive(hotspot_form_ready(
                    h.hotspot_pending.get(),
                    &e.text(),
                    &pass.text(),
                    radio_ready,
                ));
            });
        }
        {
            let h = h.clone();
            let start_w = start.downgrade();
            let ssid_w = ssid_entry.downgrade();
            pass_entry.connect_changed(move |e| {
                h.hotspot_psk_dirty.set(true);
                *h.hotspot_psk.borrow_mut() = crate::state::Secret::from(e.text().to_string());
                let Some(ssid) = ssid_w.upgrade() else {
                    return;
                };
                let Some(start) = start_w.upgrade() else {
                    return;
                };
                let radio_ready = {
                    let m = h.model.borrow();
                    m.nm_online && m.wifi_enabled
                };
                start.set_sensitive(hotspot_form_ready(
                    h.hotspot_pending.get(),
                    &ssid.text(),
                    &e.text(),
                    radio_ready,
                ));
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
                if submit_hotspot(&h, &ssid_entry.text(), &pass_entry.text()) {
                    btn.grab_focus();
                    btn.set_sensitive(false);
                }
            });
        }
        {
            let h = h.clone();
            let ssid_w = ssid_entry.downgrade();
            let pass_w = pass_entry.downgrade();
            let launch = move || {
                if h.hotspot_pending.get() != 0 {
                    return;
                }
                let (Some(s), Some(p)) = (ssid_w.upgrade(), pass_w.upgrade()) else {
                    return;
                };
                submit_hotspot(&h, &s.text(), &p.text());
            };
            let launch2 = launch.clone();
            ssid_entry.connect_activate(move |_| launch());
            pass_entry.connect_activate(move |_| launch2());
        }
    }

    let row = gtk4::ListBoxRow::new();
    row.set_child(Some(&vbox));
    row.set_activatable(false);
    row
}

pub(crate) fn flash_hotspot_error(h: &UiHandles) {
    if let Some(label) = h.hotspot_error_label.borrow().clone() {
        match h.hotspot_error.borrow().as_deref() {
            Some(e) => {
                label.set_text(e);
                label.set_visible(true);
            }
            None => label.set_visible(false),
        }
    }
}

pub(crate) fn try_send_hotspot(h: &UiHandles, cmd: BackendCmd) -> bool {
    if h.cmd_tx.try_send(cmd).is_ok() {
        return true;
    }
    set_hotspot_pending(h, 0);
    *h.hotspot_error.borrow_mut() = Some("Couldn't reach backend; try again".into());
    flash_hotspot_error(h);
    refresh_list(h);
    false
}

fn hotspot_form_ready(pending: u8, ssid: &str, psk: &str, radio_ready: bool) -> bool {
    pending == 0 && radio_ready && !ssid.trim().is_empty() && (8..=63).contains(&psk.len())
}

fn validate_hotspot_form(ssid: &str, psk: &str) -> Option<&'static str> {
    if ssid.trim().is_empty() {
        return Some("Enter a name");
    }
    if ssid.len() > 32 {
        return Some("Hotspot name is too long (32-byte limit)");
    }
    if !(8..=63).contains(&psk.len()) {
        return Some("Password must be 8-63 characters");
    }
    if !psk.is_ascii() {
        return Some("Password must use ASCII characters");
    }
    None
}

fn submit_hotspot(h: &UiHandles, ssid: &str, psk: &str) -> bool {
    let ssid = ssid.trim().to_string();
    if let Some(msg) = validate_hotspot_form(&ssid, psk) {
        *h.hotspot_error.borrow_mut() = Some(msg.into());
        flash_hotspot_error(h);
        return false;
    }
    h.hotspot_error.borrow_mut().take();
    flash_hotspot_error(h);
    *h.hotspot_ssid.borrow_mut() = ssid.clone();
    *h.hotspot_psk.borrow_mut() = crate::state::Secret::from(psk);
    set_hotspot_pending(h, 1);
    try_send_hotspot(
        h,
        BackendCmd::CreateHotspot {
            ssid: ssid.into(),
            psk: psk.into(),
        },
    )
}

pub(crate) fn set_hotspot_pending(h: &UiHandles, value: u8) {
    let generation = h.hotspot_pending_gen.get() + 1;
    h.hotspot_pending_gen.set(generation);
    h.hotspot_pending.set(value);
    h.hotspot_btn.set_sensitive(value == 0);
    if value != 0 {
        refresh_list(h);
        let h2 = h.clone();
        gtk4::glib::timeout_add_local_once(std::time::Duration::from_secs(90), move || {
            if h2.hotspot_pending_gen.get() == generation && h2.hotspot_pending.get() == value {
                h2.hotspot_pending.set(0);
                h2.hotspot_btn.set_sensitive(true);
                let active = UiHandles::hotspot_active(&h2.model.borrow());
                if (value == 1 && !active) || (value == 2 && active) {
                    *h2.hotspot_error.borrow_mut() =
                        Some("Hotspot operation timed out; check NetworkManager".into());
                }
                refresh_list(&h2);
            }
        });
    }
}

pub(crate) fn effective_pending(h: &UiHandles) -> u8 {
    let local = h.hotspot_pending.get();
    if local != 0 {
        local
    } else {
        h.model
            .borrow()
            .hotspot
            .as_ref()
            .map(|x| x.pending)
            .unwrap_or(0)
    }
}

pub(crate) fn hotspot_shown(h: &UiHandles) -> bool {
    h.hotspot_expanded.get()
        || effective_pending(h) != 0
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

fn section_text(row: &gtk4::ListBoxRow) -> Option<String> {
    let bx = row.child()?.downcast::<gtk4::Box>().ok()?;
    bx.first_child()?
        .downcast::<gtk4::Label>()
        .ok()
        .map(|l| l.text().to_string())
}

fn insert_hotspot_row(h: &UiHandles, row: &gtk4::ListBoxRow) {
    let mut idx = 0i32;
    let mut child = h.list.first_child();
    while let Some(c) = child {
        if let Ok(r) = c.clone().downcast::<gtk4::ListBoxRow>()
            && matches!(
                section_text(&r).as_deref(),
                Some("Connected") | Some("Available")
            )
        {
            h.list.insert(row, idx);
            return;
        }
        idx += 1;
        child = c.next_sibling();
    }
    h.list.append(row);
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
        .set(gtk4::glib::monotonic_time() / 1000 + crate::ui::motion::reveal_ms() as i64);
    if row.parent().is_none() {
        insert_hotspot_row(h, &row);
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
    (h.fit)();
    super::row::animate_scroll_to(h, 0.0);
    if rev.is_mapped() {
        rev.set_reveal_child(true);
    }
    let h2 = h.clone();
    gtk4::glib::timeout_add_local_once(
        std::time::Duration::from_millis(crate::ui::motion::reveal_ms() as u64 + 40),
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
        .set(gtk4::glib::monotonic_time() / 1000 + crate::ui::motion::reveal_ms() as i64);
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
            (crate::ui::motion::reveal_ms() + crate::ui::motion::CLOSE_DELAY_MS + 20) as u64,
        ),
        move || {
            closing.set(false);
            if h2.hotspot_expanded.get() {
                return;
            }
            refresh_list(&h2);
            (h2.fit)();
        },
    );
}

#[cfg(test)]
mod tests {
    use super::{hotspot_form_ready, validate_hotspot_form};

    #[test]
    fn form_ready_gates_pending_and_radio() {
        assert!(hotspot_form_ready(0, "Home", "12345678", true));
        assert!(!hotspot_form_ready(1, "Home", "12345678", true));
        assert!(!hotspot_form_ready(2, "Home", "12345678", true));
        assert!(!hotspot_form_ready(0, "Home", "12345678", false));
        assert!(!hotspot_form_ready(0, "  ", "12345678", true));
        assert!(!hotspot_form_ready(0, "Home", "short", true));
        assert!(!hotspot_form_ready(0, "Home", &"a".repeat(64), true));
        assert!(hotspot_form_ready(0, "Home", &"a".repeat(63), true));
    }

    #[test]
    fn validate_form_messages() {
        assert_eq!(validate_hotspot_form("", "12345678"), Some("Enter a name"));
        assert_eq!(
            validate_hotspot_form(&"a".repeat(33), "12345678"),
            Some("Hotspot name is too long (32-byte limit)")
        );
        assert_eq!(
            validate_hotspot_form("Home", "short"),
            Some("Password must be 8-63 characters")
        );
        assert_eq!(
            validate_hotspot_form("Home", "pässwörd123"),
            Some("Password must use ASCII characters")
        );
        assert_eq!(validate_hotspot_form("Home", "12345678"), None);
        assert_eq!(validate_hotspot_form("  Home  ", "12345678"), None);
    }
}
