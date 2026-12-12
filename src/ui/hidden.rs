use std::rc::Rc;

use gtk4::prelude::*;

use super::enterprise::{enterprise_problem, password_problem};
use super::list::refresh_list;
use super::row::{a11y_label, action_button_with, detail_line, mark_connecting, section_label};
use super::state::UiHandles;
use crate::state::{BackendCmd, Ssid};

pub(crate) fn hidden_form_row(h: &UiHandles) -> gtk4::ListBoxRow {
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    vbox.set_margin_top(10);
    vbox.set_margin_start(40);
    vbox.set_margin_end(40);
    vbox.set_margin_bottom(10);

    let el = gtk4::Label::new(h.hidden_error.borrow().as_deref());
    el.set_halign(gtk4::Align::Start);
    el.add_css_class("error");
    el.set_wrap(true);
    el.set_visible(h.hidden_error.borrow().is_some());
    *h.hidden_error_label.borrow_mut() = Some(el.clone());
    vbox.append(&el);

    let ssid_entry = gtk4::Entry::new();
    ssid_entry.add_css_class("rnet-field");
    ssid_entry.set_icon_from_icon_name(
        gtk4::EntryIconPosition::Primary,
        Some("network-wireless-symbolic"),
    );
    ssid_entry.set_placeholder_text(Some("Hidden SSID"));
    *h.hidden_ssid_entry.borrow_mut() = Some(ssid_entry.clone());
    UiHandles::track_entry(&h.hidden_entries, &ssid_entry.clone().upcast());
    let motion_ssid = gtk4::EventControllerMotion::new();
    motion_ssid.connect_enter({
        let h = h.clone();
        move |_, _, _| h.sync_hover(true)
    });
    motion_ssid.connect_leave({
        let h = h.clone();
        move |_| h.sync_hover(false)
    });
    ssid_entry.add_controller(motion_ssid);
    a11y_label(&ssid_entry, "Hidden network name");
    let ssid_label = detail_line("SSID");
    ssid_label.set_mnemonic_widget(Some(&ssid_entry));
    vbox.append(&ssid_label);
    vbox.append(&ssid_entry);

    let security_dd =
        gtk4::DropDown::from_strings(&["WPA/WPA2/WPA3", "Open network", "Enterprise (PEAP)"]);
    security_dd.set_selected(0);
    security_dd.add_css_class("rnet-field");
    a11y_label(&security_dd, "Security type");
    UiHandles::track_entry(&h.hidden_entries, &security_dd.clone().upcast());
    let security_label = detail_line("Security");
    security_label.set_mnemonic_widget(Some(&security_dd));
    vbox.append(&security_label);
    vbox.append(&security_dd);

    let identity_entry = gtk4::Entry::new();
    identity_entry.add_css_class("rnet-field");
    identity_entry.set_icon_from_icon_name(
        gtk4::EntryIconPosition::Primary,
        Some("system-user-symbolic"),
    );
    identity_entry.set_width_chars(12);
    identity_entry.set_placeholder_text(Some("Identity (username)"));
    a11y_label(&identity_entry, "Identity");
    UiHandles::track_entry(&h.hidden_entries, &identity_entry.clone().upcast());
    let identity_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let identity_label = detail_line("Identity");
    identity_label.set_mnemonic_widget(Some(&identity_entry));
    identity_box.append(&identity_label);
    identity_box.append(&identity_entry);
    identity_box.set_visible(false);
    vbox.append(&identity_box);

    let pass_entry = gtk4::PasswordEntry::new();
    pass_entry.add_css_class("rnet-field");
    pass_entry.set_width_chars(12);
    pass_entry.set_show_peek_icon(true);
    pass_entry.set_placeholder_text(Some("Password"));
    UiHandles::track_entry(&h.hidden_entries, &pass_entry.clone().upcast());
    let motion_pass = gtk4::EventControllerMotion::new();
    motion_pass.connect_enter({
        let h = h.clone();
        move |_, _, _| h.sync_hover(true)
    });
    motion_pass.connect_leave({
        let h = h.clone();
        move |_| h.sync_hover(false)
    });
    pass_entry.add_controller(motion_pass);
    a11y_label(&pass_entry, "Password");
    *h.hidden_pass_entry.borrow_mut() = Some(pass_entry.clone());
    let password_label = detail_line("Password");
    password_label.set_mnemonic_widget(Some(&pass_entry));
    vbox.append(&password_label);
    vbox.append(&pass_entry);

    {
        let identity_box = identity_box.clone();
        let identity_entry = identity_entry.clone();
        let pass_entry = pass_entry.clone();
        let password_label = password_label.clone();
        security_dd.connect_notify_local(Some("selected"), move |dd, _| {
            let idx = dd.selected();
            identity_box.set_visible(idx == 2);
            pass_entry.set_visible(idx != 1);
            password_label.set_visible(idx != 1);
            if idx == 2 {
                identity_entry.grab_focus();
            }
        });
    }

    let btn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    btn_row.set_halign(gtk4::Align::End);
    let submit = Rc::new({
        let h = h.clone();
        let ssid_w = ssid_entry.downgrade();
        let pass_w = pass_entry.downgrade();
        let identity_w = identity_entry.downgrade();
        let security_w = security_dd.downgrade();
        move || {
            if h.hidden_inflight.replace(true) {
                return;
            }
            let fail = |h: &UiHandles, msg: &str| {
                h.hidden_inflight.set(false);
                *h.hidden_error.borrow_mut() = Some(msg.into());
                flash_hidden_error(h);
            };
            let (Some(ssid_entry), Some(pass_entry), Some(identity_entry), Some(security_dd)) = (
                ssid_w.upgrade(),
                pass_w.upgrade(),
                identity_w.upgrade(),
                security_w.upgrade(),
            ) else {
                h.hidden_inflight.set(false);
                return;
            };
            let ssid_text = ssid_entry.text().to_string();
            if ssid_text.is_empty() {
                fail(&h, "Enter the network name");
                return;
            }
            if ssid_text.len() > 32 {
                fail(&h, "Network name is too long (32-byte limit)");
                return;
            }
            let ssid = Ssid::from(ssid_text);
            let mode = security_dd.selected();
            let enterprise = mode == 2;
            let open = mode == 1;
            let identity = if enterprise {
                identity_entry.text().trim().to_string()
            } else {
                String::new()
            };
            if enterprise && identity.is_empty() {
                fail(&h, "Enter identity");
                return;
            }
            let psk = if open {
                String::new()
            } else {
                pass_entry.text().to_string()
            };
            if enterprise && psk.is_empty() {
                fail(&h, "Enter password");
                return;
            }
            let problem = if enterprise {
                enterprise_problem(&identity, &psk, false)
            } else if open {
                None
            } else {
                password_problem(&psk)
            };
            if let Some(problem) = problem {
                fail(&h, problem);
                return;
            }
            h.hidden_error.borrow_mut().take();
            flash_hidden_error(&h);
            let with_password = !psk.is_empty();
            let sent = h.cmd_tx.try_send(BackendCmd::ConnectHidden {
                ssid: ssid.clone(),
                psk: psk.into(),
                identity,
                enterprise,
                options: crate::state::EnterpriseOptions::default(),
            });
            if sent.is_err() {
                tracing::warn!(ssid = %ssid.as_str(), "hidden connect command dropped; backend channel full");
                fail(&h, "Couldn't reach backend; try again");
                return;
            }
            mark_connecting(&h, &ssid, with_password, false);
            collapse_hidden(&h);
        }
    });

    let cancel = action_button_with("Cancel", false, {
        let h = h.clone();
        move || collapse_hidden(&h)
    });
    let connect = action_button_with("Connect", false, {
        let submit = submit.clone();
        move || submit()
    });
    btn_row.append(&cancel);
    btn_row.append(&connect);
    vbox.append(&btn_row);

    {
        let submit = submit.clone();
        pass_entry.connect_activate(move |_| submit());
    }
    {
        let pass_entry = pass_entry.clone();
        identity_entry.connect_activate(move |_| {
            pass_entry.grab_focus();
        });
    }
    {
        let security_w = security_dd.downgrade();
        let identity_entry = identity_entry.clone();
        let pass_entry = pass_entry.clone();
        ssid_entry.connect_activate(move |_| {
            let enterprise = security_w.upgrade().is_some_and(|dd| dd.selected() == 2);
            if enterprise {
                identity_entry.grab_focus();
            } else {
                pass_entry.grab_focus();
            }
        });
    }

    let row = gtk4::ListBoxRow::new();
    row.set_child(Some(&vbox));
    row.set_activatable(false);
    row
}

pub(crate) fn ensure_hidden_card(h: &UiHandles) -> (gtk4::Revealer, gtk4::ListBoxRow) {
    if let Some(c) = h.hidden_card.borrow().as_ref() {
        return c.clone();
    }
    let holder = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    holder.append(&section_label("Hidden network"));
    holder.append(&hidden_form_row(h));
    let rev = gtk4::Revealer::new();
    rev.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
    rev.set_transition_duration(crate::ui::motion::reveal_ms());
    rev.set_reveal_child(false);
    rev.set_child(Some(&holder));
    {
        let expanded = h.hidden_expanded.clone();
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
    *h.hidden_card.borrow_mut() = Some(pair.clone());
    pair
}

pub(crate) fn flash_hidden_error(h: &UiHandles) {
    if let Some(label) = h.hidden_error_label.borrow().clone() {
        match h.hidden_error.borrow().as_deref() {
            Some(e) => {
                label.set_text(e);
                label.set_visible(true);
            }
            None => label.set_visible(false),
        }
    }
}

pub(crate) fn expand_hidden(h: &UiHandles) {
    if h.expanded.borrow().is_some() {
        super::row::set_expanded(h, None);
    }
    if h.hotspot_expanded.get() {
        super::hotspot::collapse_hotspot(h);
    }
    h.hidden_closing.set(false);
    h.hidden_expanded.set(true);
    h.hidden_inflight.set(false);
    h.hidden_error.borrow_mut().take();
    flash_hidden_error(h);
    let (rev, row) = ensure_hidden_card(h);
    h.anim_until
        .set(gtk4::glib::monotonic_time() / 1000 + crate::ui::motion::reveal_ms() as i64);
    if row.parent().is_none() {
        h.list.insert(&row, 0);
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
        h.hidden_extra.set(extra);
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

pub(crate) fn collapse_hidden(h: &UiHandles) {
    h.hidden_extra.set(0);
    h.hidden_expanded.set(false);
    h.hidden_error.borrow_mut().take();
    flash_hidden_error(h);
    if let Some(pass) = h.hidden_pass_entry.borrow().clone() {
        pass.set_text("");
    }
    let card = h.hidden_card.borrow().clone();
    let Some((rev, _)) = card else {
        refresh_list(h);
        return;
    };
    h.hidden_closing.set(true);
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
        "collapsing hidden card"
    );
    rev.set_reveal_child(false);
    let h2 = h.clone();
    let closing = h.hidden_closing.clone();
    gtk4::glib::timeout_add_local_once(
        std::time::Duration::from_millis(
            (crate::ui::motion::reveal_ms() + crate::ui::motion::CLOSE_DELAY_MS + 20) as u64,
        ),
        move || {
            closing.set(false);
            if h2.hidden_expanded.get() {
                return;
            }
            refresh_list(&h2);
            (h2.fit)();
        },
    );
}
