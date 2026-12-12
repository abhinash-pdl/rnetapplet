use std::rc::Rc;

use gtk4::prelude::*;

use super::row::{
    a11y_label, animate_expansion, detail_line, flash_error, mark_connecting, set_row_connecting,
    show_error_label,
};
use super::state::UiHandles;
use crate::state::{BackendCmd, Secret, Ssid};

pub const MSG_PASSWORD_SHORT: &str = "Password must be at least 8 characters";
pub const MSG_PASSWORD_LONG: &str = "Password is too long";

pub(crate) fn password_problem(psk: &str) -> Option<&'static str> {
    if psk.len() < 8 {
        Some(MSG_PASSWORD_SHORT)
    } else if psk.len() > 63 && !(psk.len() == 64 && psk.bytes().all(|b| b.is_ascii_hexdigit())) {
        Some(MSG_PASSWORD_LONG)
    } else if psk.starts_with(' ') || psk.ends_with(' ') {
        Some("Password cannot start or end with a space")
    } else if psk.chars().any(|c| c.is_control()) {
        Some("Password contains control characters")
    } else {
        None
    }
}

pub(crate) fn enterprise_connect_ready(
    pw_typed: bool,
    tls_ready: bool,
    id_typed: bool,
    has_pending: bool,
    saved: bool,
    is_tls: bool,
) -> bool {
    (pw_typed || (is_tls && tls_ready)) && (id_typed || has_pending || saved || is_tls)
}

pub(crate) fn enterprise_problem(
    identity: &str,
    password: &str,
    is_tls: bool,
) -> Option<&'static str> {
    if identity.len() > 255 || identity.chars().any(|c| c.is_control()) {
        return Some("Identity is too long or contains control characters");
    }
    if !is_tls && (password.len() > 255 || password.chars().any(|c| c.is_control())) {
        return Some("Password is too long or contains control characters");
    }
    None
}

pub(crate) fn submit_password(h: &UiHandles, ssid: &Ssid, was_saved: bool) {
    if h.connecting.borrow().contains_key(ssid) {
        return;
    }
    let from_entry: Option<String> = h
        .pw_entries
        .borrow()
        .get(ssid)
        .map(|e| e.text().to_string())
        .filter(|t| !t.is_empty());
    let psk = from_entry
        .or_else(|| h.pw_drafts.borrow().get(ssid).cloned())
        .unwrap_or_default();
    if let Some(problem) = password_problem(&psk) {
        flash_error(h, ssid, problem);
        return;
    }
    h.errors.borrow_mut().remove(ssid);
    show_error_label(h, ssid, None);

    let stale_path = h.pending_secret_paths.borrow().get(ssid).cloned();
    let had_path = stale_path.is_some();
    let cmd = if was_saved {
        BackendCmd::RetrySaved {
            ssid: ssid.clone(),
            psk: Secret::from(psk),
            stale_path,
        }
    } else {
        match &stale_path {
            Some(path) => BackendCmd::ProvideSecret {
                ssid: ssid.clone(),
                path: path.clone(),
                psk: Secret::from(psk),
            },
            None => BackendCmd::ConnectSecure {
                ssid: ssid.clone(),
                psk: Secret::from(psk),
            },
        }
    };
    mark_connecting(h, ssid, true, !was_saved && !had_path);
    if h.cmd_tx.try_send(cmd).is_err() {
        h.connecting.borrow_mut().remove(ssid);
        h.pw_attempt.borrow_mut().remove(ssid);
        h.unsaved_attempt.borrow_mut().remove(ssid);
        if let Some(id) = h.refresh_intervals.borrow_mut().remove(ssid) {
            id.remove();
        }
        set_row_connecting(h, ssid, false);
        h.errors
            .borrow_mut()
            .insert(ssid.clone(), "Try again".into());
        show_error_label(h, ssid, Some("Try again"));
        tracing::warn!(ssid = %ssid.as_str(), "connect command dropped; backend channel full");
        h.sync_focus();
        return;
    }
    if had_path {
        h.pending_secret_paths.borrow_mut().remove(ssid);
    }
    *h.expanded.borrow_mut() = None;
    animate_expansion(h, &None);
    set_row_connecting(h, ssid, true);
    h.extra_heights.borrow_mut().remove(ssid);
    (h.grow)(0);
    let entry_focused = h.pw_entries.borrow().get(ssid).is_some_and(|entry| {
        let widget = entry.clone().upcast::<gtk4::Widget>();
        h.focus_widget().as_ref() == Some(&widget)
    });
    if entry_focused && let Some((btn, _, _)) = h.action_btns.borrow().get(ssid) {
        btn.grab_focus();
    }
    h.sync_focus();
}

pub(crate) fn password_fields(
    ap: &crate::state::Ap,
    h: &UiHandles,
    details: &gtk4::Box,
    _err_label: gtk4::Label,
    enterprise: bool,
) -> gtk4::PasswordEntry {
    let entry = gtk4::PasswordEntry::new();
    entry.add_css_class("rnet-field");
    entry.set_width_chars(12);
    entry.set_show_peek_icon(true);
    entry.set_placeholder_text(Some("Password"));
    a11y_label(&entry, &format!("Password for {}", ap.ssid.as_str()));
    if let Some(draft) = h.pw_drafts.borrow().get(&ap.ssid) {
        entry.set_text(draft);
    }
    details.append(&entry);

    {
        let h = h.clone();
        let ssid = ap.ssid.clone();
        let was_saved = ap.saved;
        entry.connect_activate(move |_| {
            if enterprise {
                submit_enterprise(&h, &ssid, was_saved);
            } else {
                submit_password(&h, &ssid, was_saved);
            }
        });
    }
    {
        let h = h.clone();
        let ssid = ap.ssid.clone();
        entry.connect_changed(move |e| {
            let text = e.text();
            h.pw_drafts
                .borrow_mut()
                .insert(ssid.clone(), text.to_string());
            update_connect_sensitivity(&h, &ssid, true);
        });
    }
    entry
}

pub(crate) fn register_pw_fields(h: &UiHandles, ap: &crate::state::Ap, entry: gtk4::PasswordEntry) {
    h.pw_entries.borrow_mut().insert(ap.ssid.clone(), entry);
    update_connect_sensitivity(h, &ap.ssid, !ap.saved);
}

pub(crate) fn enterprise_fields(
    ap: &crate::state::Ap,
    h: &UiHandles,
    details: &gtk4::Box,
) -> gtk4::PasswordEntry {
    let identity = gtk4::Entry::new();
    identity.add_css_class("rnet-field");
    identity.set_icon_from_icon_name(
        gtk4::EntryIconPosition::Primary,
        Some("system-user-symbolic"),
    );
    identity.set_width_chars(12);
    identity.set_placeholder_text(Some("Identity (username)"));
    a11y_label(&identity, &format!("Identity for {}", ap.ssid.as_str()));
    if let Some(draft) = h.identity_drafts.borrow().get(&ap.ssid) {
        identity.set_text(draft);
    }
    details.append(&identity);
    h.identity_entries
        .borrow_mut()
        .insert(ap.ssid.clone(), identity.clone());

    {
        let h = h.clone();
        let ssid = ap.ssid.clone();
        identity.connect_changed(move |e| {
            h.identity_drafts
                .borrow_mut()
                .insert(ssid.clone(), e.text().to_string());
            update_connect_sensitivity(&h, &ssid, true);
        });
    }
    {
        let h = h.clone();
        let ssid = ap.ssid.clone();
        identity.connect_activate(move |_| {
            if let Some(entry) = h.pw_entries.borrow().get(&ssid).cloned() {
                entry.grab_focus();
            }
        });
    }
    let entry = gtk4::PasswordEntry::new();
    entry.add_css_class("rnet-field");
    entry.set_width_chars(12);
    entry.set_show_peek_icon(true);
    entry.set_placeholder_text(Some("Password"));
    a11y_label(&entry, &format!("Password for {}", ap.ssid.as_str()));
    if let Some(draft) = h.pw_drafts.borrow().get(&ap.ssid) {
        entry.set_text(draft);
    }
    details.append(&entry);
    {
        let h = h.clone();
        let ssid = ap.ssid.clone();
        let was_saved = ap.saved;
        entry.connect_activate(move |_| submit_enterprise(&h, &ssid, was_saved));
    }
    {
        let h = h.clone();
        let ssid = ap.ssid.clone();
        entry.connect_changed(move |e| {
            h.pw_drafts
                .borrow_mut()
                .insert(ssid.clone(), e.text().to_string());
            update_connect_sensitivity(&h, &ssid, true);
        });
    }
    h.pw_entries
        .borrow_mut()
        .insert(ap.ssid.clone(), entry.clone());
    advanced_enterprise_section(ap, h, details);
    update_connect_sensitivity(h, &ap.ssid, !ap.saved);
    entry
}

fn with_eap_draft(h: &UiHandles, ssid: &Ssid, f: impl FnOnce(&mut super::state::EnterpriseDraft)) {
    let mut draft = h.eap_draft(ssid);
    f(&mut draft);
    h.store_eap_draft(ssid.clone(), draft);
}

fn pick_cert_file(h: UiHandles, title: &str, ssid: Ssid, on_pick: Rc<dyn Fn(Vec<u8>, String)>) {
    if h.cert_pick_pending.replace(true) {
        return;
    }
    let window = h.root.clone();
    let dialog = gtk4::FileDialog::new();
    dialog.set_title(title);
    let done = h.clone();
    gtk4::glib::MainContext::default().spawn_local(async move {
        let file = match dialog.open_future(Some(&window)).await {
            Ok(file) => file,
            Err(_) => {
                done.cert_pick_pending.set(false);
                return;
            }
        };
        match file.load_bytes(gtk4::gio::Cancellable::NONE) {
            Ok((bytes, _)) if bytes.is_empty() => {
                done.cert_pick_pending.set(false);
                flash_error(&done, &ssid, "That file is empty");
            }
            Ok((bytes, _)) if bytes.len() > 1024 * 1024 => {
                done.cert_pick_pending.set(false);
                flash_error(&done, &ssid, "That file is too large");
            }
            Ok((bytes, _)) => {
                done.cert_pick_pending.set(false);
                let name = file
                    .basename()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "certificate".to_string());
                on_pick(bytes.to_vec(), name);
            }
            Err(_) => {
                done.cert_pick_pending.set(false);
                flash_error(&done, &ssid, "Couldn't read that file");
            }
        }
    });
}

fn cert_file_button(h: &UiHandles, kind: &str, initial: &str) -> gtk4::Button {
    let label = if initial.is_empty() {
        "Choose file…".to_string()
    } else {
        format!("{kind}: {initial}")
    };
    let btn = gtk4::Button::with_label(&label);
    btn.add_css_class("flat");
    a11y_label(&btn, &format!("{kind} file"));
    h.track_eap_widget(&btn.clone().upcast());
    btn
}

fn advanced_enterprise_section(ap: &crate::state::Ap, h: &UiHandles, details: &gtk4::Box) {
    let ssid = ap.ssid.clone();
    let draft = h.eap_draft(&ssid);
    let expander = gtk4::Expander::new(Some("Advanced"));
    expander.set_expanded(false);
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    vbox.set_margin_start(4);
    vbox.set_margin_end(4);
    vbox.set_margin_top(4);

    let method_items = ["PEAP", "TTLS", "EAP-TLS", "FAST"];
    let method_values = ["peap", "ttls", "tls", "fast"];
    let method_idx = method_values
        .iter()
        .position(|m| *m == draft.method.trim().to_lowercase())
        .unwrap_or(0) as u32;
    let method_dd = gtk4::DropDown::from_strings(method_items.as_slice());
    a11y_label(&method_dd, "EAP method");
    method_dd.set_selected(method_idx);
    h.track_eap_widget(&method_dd.clone().upcast());
    let method_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    method_row.append(&detail_line("EAP method:"));
    method_dd.set_hexpand(true);
    method_row.append(&method_dd);
    vbox.append(&method_row);

    let phase2_items = ["MSCHAPv2", "PAP", "CHAP", "MS-CHAP", "GTC"];
    let phase2_values = ["mschapv2", "pap", "chap", "mschap", "gtc"];
    let phase2_idx = phase2_values
        .iter()
        .position(|m| *m == draft.phase2.trim().to_lowercase())
        .unwrap_or(0) as u32;
    let phase2_dd = gtk4::DropDown::from_strings(phase2_items.as_slice());
    a11y_label(&phase2_dd, "Phase 2 authentication");
    phase2_dd.set_selected(phase2_idx);
    h.track_eap_widget(&phase2_dd.clone().upcast());
    let phase2_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    phase2_row.append(&detail_line("Phase 2:"));
    phase2_dd.set_hexpand(true);
    phase2_row.append(&phase2_dd);
    vbox.append(&phase2_row);

    let anon = gtk4::Entry::new();
    a11y_label(&anon, "Anonymous identity");
    anon.add_css_class("rnet-field");
    anon.set_icon_from_icon_name(
        gtk4::EntryIconPosition::Primary,
        Some("system-user-symbolic"),
    );
    anon.set_placeholder_text(Some("Anonymous identity (optional)"));
    anon.set_text(&draft.anonymous);
    h.track_eap_widget(&anon.clone().upcast());
    vbox.append(&anon);
    let domain = gtk4::Entry::new();
    a11y_label(&domain, "Domain suffix");
    domain.add_css_class("rnet-field");
    domain.set_icon_from_icon_name(
        gtk4::EntryIconPosition::Primary,
        Some("network-server-symbolic"),
    );
    domain.set_placeholder_text(Some("Domain suffix (optional)"));
    domain.set_text(&draft.domain);
    h.track_eap_widget(&domain.clone().upcast());
    vbox.append(&domain);

    let ca_dd = gtk4::DropDown::from_strings(&[
        "System CA certificates",
        "No CA validation",
        "Choose CA file…",
    ]);
    ca_dd.set_selected(draft.ca_mode.min(2));
    a11y_label(&ca_dd, "CA certificate");
    h.track_eap_widget(&ca_dd.clone().upcast());
    let ca_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    ca_row.append(&detail_line("CA certificate:"));
    ca_dd.set_hexpand(true);
    ca_row.append(&ca_dd);
    vbox.append(&ca_row);

    let ca_btn = cert_file_button(h, "CA", &draft.ca_name);
    let ca_btn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    ca_btn_row.set_visible(draft.ca_mode == 2);
    ca_btn_row.append(&ca_btn);
    vbox.append(&ca_btn_row);

    let cert_btn = cert_file_button(h, "Certificate", &draft.cert_name);
    let cert_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    cert_row.append(&detail_line("Client certificate:"));
    cert_btn.set_hexpand(true);
    cert_row.append(&cert_btn);
    vbox.append(&cert_row);
    let key_btn = cert_file_button(h, "Key", &draft.key_name);
    let key_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    key_row.append(&detail_line("Private key:"));
    key_btn.set_hexpand(true);
    key_row.append(&key_btn);
    vbox.append(&key_row);
    let keypw = gtk4::PasswordEntry::new();
    a11y_label(&keypw, "Private key password");
    keypw.add_css_class("rnet-field");
    keypw.set_width_chars(12);
    keypw.set_show_peek_icon(true);
    keypw.set_placeholder_text(Some("Private key password (optional)"));
    keypw.set_text(&draft.key_password);
    h.track_eap_widget(&keypw.clone().upcast());
    vbox.append(&keypw);

    let is_tls = draft.method.trim().eq_ignore_ascii_case("tls");
    phase2_row.set_visible(!is_tls);
    cert_row.set_visible(is_tls);
    key_row.set_visible(is_tls);
    keypw.set_visible(is_tls);

    {
        let h = h.clone();
        let ssid = ssid.clone();
        let phase2_row = phase2_row.clone();
        let cert_row = cert_row.clone();
        let key_row = key_row.clone();
        let keypw = keypw.clone();
        method_dd.connect_notify_local(Some("selected"), move |dd, _| {
            let Some(method) = method_values.get(dd.selected() as usize) else {
                return;
            };
            let method = method.to_string();
            let tls = method == "tls";
            phase2_row.set_visible(!tls);
            cert_row.set_visible(tls);
            key_row.set_visible(tls);
            keypw.set_visible(tls);
            with_eap_draft(&h, &ssid, |d| {
                d.method = method;
                d.advanced_dirty = true;
            });
            update_connect_sensitivity(&h, &ssid, true);
        });
    }
    {
        let h = h.clone();
        let ssid = ssid.clone();
        phase2_dd.connect_notify_local(Some("selected"), move |dd, _| {
            let Some(value) = phase2_values.get(dd.selected() as usize) else {
                return;
            };
            let value = value.to_string();
            with_eap_draft(&h, &ssid, |d| {
                d.phase2 = value;
                d.advanced_dirty = true;
            });
        });
    }
    {
        let h = h.clone();
        let ssid = ssid.clone();
        anon.connect_changed(move |e| {
            let text = e.text().to_string();
            with_eap_draft(&h, &ssid, |d| {
                d.anonymous = text;
                d.advanced_dirty = true;
            });
        });
    }
    {
        let h = h.clone();
        let ssid = ssid.clone();
        domain.connect_changed(move |e| {
            let text = e.text().to_string();
            with_eap_draft(&h, &ssid, |d| {
                d.domain = text;
                d.advanced_dirty = true;
            });
        });
    }
    {
        let h = h.clone();
        let ssid = ssid.clone();
        let ca_btn_row = ca_btn_row.clone();
        ca_dd.connect_notify_local(Some("selected"), move |dd, _| {
            let idx = dd.selected();
            if idx == gtk4::INVALID_LIST_POSITION {
                return;
            }
            ca_btn_row.set_visible(idx == 2);
            with_eap_draft(&h, &ssid, |d| {
                d.ca_mode = idx;
                d.advanced_dirty = true;
            });
            update_connect_sensitivity(&h, &ssid, true);
        });
    }
    {
        let h = h.clone();
        let ssid = ssid.clone();
        let btn = ca_btn.clone();
        ca_btn.connect_clicked(move |_| {
            let h = h.clone();
            let ssid = ssid.clone();
            let btn = btn.clone();
            pick_cert_file(
                h.clone(),
                "Choose CA certificate",
                ssid.clone(),
                Rc::new(move |bytes, name| {
                    btn.set_label(&format!("CA: {name}"));
                    with_eap_draft(&h, &ssid, |d| {
                        d.ca_bytes = Some(bytes);
                        d.ca_name = name;
                        d.advanced_dirty = true;
                    });
                    update_connect_sensitivity(&h, &ssid, true);
                }),
            );
        });
    }
    {
        let h = h.clone();
        let ssid = ssid.clone();
        let btn = cert_btn.clone();
        cert_btn.connect_clicked(move |_| {
            let h = h.clone();
            let ssid = ssid.clone();
            let btn = btn.clone();
            pick_cert_file(
                h.clone(),
                "Choose client certificate",
                ssid.clone(),
                Rc::new(move |bytes, name| {
                    btn.set_label(&format!("Certificate: {name}"));
                    with_eap_draft(&h, &ssid, |d| {
                        d.cert_bytes = Some(bytes);
                        d.cert_name = name;
                        d.advanced_dirty = true;
                    });
                    update_connect_sensitivity(&h, &ssid, true);
                }),
            );
        });
    }
    {
        let h = h.clone();
        let ssid = ssid.clone();
        let btn = key_btn.clone();
        key_btn.connect_clicked(move |_| {
            let h = h.clone();
            let ssid = ssid.clone();
            let btn = btn.clone();
            pick_cert_file(
                h.clone(),
                "Choose private key",
                ssid.clone(),
                Rc::new(move |bytes, name| {
                    btn.set_label(&format!("Key: {name}"));
                    with_eap_draft(&h, &ssid, |d| {
                        d.key_bytes = Some(bytes);
                        d.key_name = name;
                        d.advanced_dirty = true;
                    });
                    update_connect_sensitivity(&h, &ssid, true);
                }),
            );
        });
    }
    {
        let h = h.clone();
        let ssid = ssid.clone();
        keypw.connect_changed(move |e| {
            let text = e.text().to_string();
            with_eap_draft(&h, &ssid, |d| {
                d.key_password = text;
                d.advanced_dirty = true;
            });
        });
    }
    expander.set_child(Some(&vbox));
    details.append(&expander);
}

pub(crate) fn submit_enterprise(h: &UiHandles, ssid: &Ssid, was_saved: bool) {
    if h.connecting.borrow().contains_key(ssid) {
        return;
    }
    let identity = h
        .identity_entries
        .borrow()
        .get(ssid)
        .map(|e| e.text().to_string())
        .filter(|t| !t.trim().is_empty())
        .or_else(|| h.identity_drafts.borrow().get(ssid).cloned())
        .unwrap_or_default();
    let password = h
        .pw_entries
        .borrow()
        .get(ssid)
        .map(|e| e.text().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| h.pw_drafts.borrow().get(ssid).cloned())
        .unwrap_or_default();
    let has_pending = h.pending_secret_paths.borrow().contains_key(ssid);
    let draft = h.eap_draft(ssid);
    let options = if was_saved && !draft.advanced_dirty {
        None
    } else {
        Some(draft.to_options())
    };
    let is_tls = draft.method.trim().eq_ignore_ascii_case("tls");
    if password.is_empty() && !is_tls {
        flash_error(h, ssid, "Enter password");
        return;
    }
    if identity.trim().is_empty() && !was_saved && !has_pending && !is_tls {
        flash_error(h, ssid, "Enter identity");
        return;
    }
    if let Some(problem) = enterprise_problem(&identity, &password, is_tls) {
        flash_error(h, ssid, problem);
        return;
    }
    if let Some(opts) = &options
        && let Err(problem) = opts.validate()
    {
        flash_error(h, ssid, &problem);
        return;
    }
    h.errors.borrow_mut().remove(ssid);
    show_error_label(h, ssid, None);
    let stale_path = h.pending_secret_paths.borrow().get(ssid).cloned();
    let had_path = stale_path.is_some();
    let cmd = match &stale_path {
        Some(path) => BackendCmd::ProvideEnterpriseSecret {
            ssid: ssid.clone(),
            path: path.clone(),
            identity: identity.clone(),
            password: Secret::from(password),
            options,
        },
        None => BackendCmd::ConnectEnterprise {
            ssid: ssid.clone(),
            identity,
            password: Secret::from(password),
            options,
        },
    };
    mark_connecting(h, ssid, true, !was_saved && !had_path);
    if h.cmd_tx.try_send(cmd).is_err() {
        h.connecting.borrow_mut().remove(ssid);
        h.pw_attempt.borrow_mut().remove(ssid);
        h.unsaved_attempt.borrow_mut().remove(ssid);
        if let Some(id) = h.refresh_intervals.borrow_mut().remove(ssid) {
            id.remove();
        }
        set_row_connecting(h, ssid, false);
        h.errors
            .borrow_mut()
            .insert(ssid.clone(), "Try again".into());
        show_error_label(h, ssid, Some("Try again"));
        tracing::warn!(ssid = %ssid.as_str(), "enterprise connect command dropped; backend channel full");
        h.sync_focus();
        return;
    }
    if had_path {
        h.pending_secret_paths.borrow_mut().remove(ssid);
    }
    with_eap_draft(h, ssid, |d| d.key_password.clear());
    *h.expanded.borrow_mut() = None;
    animate_expansion(h, &None);
    set_row_connecting(h, ssid, true);
    h.extra_heights.borrow_mut().remove(ssid);
    (h.grow)(0);
    h.sync_focus();
}

fn update_connect_sensitivity(h: &UiHandles, ssid: &Ssid, needs_password: bool) {
    let (is_enterprise, saved) = {
        let model = h.model.borrow();
        (
            model
                .aps
                .iter()
                .any(|ap| &ap.ssid == ssid && ap.security.is_enterprise()),
            model.aps.iter().any(|ap| &ap.ssid == ssid && ap.saved),
        )
    };
    let ready = if is_enterprise && needs_password {
        let draft = h.eap_draft(ssid);
        let tls_ready = draft.cert_bytes.as_ref().is_some_and(|b| !b.is_empty())
            && draft.key_bytes.as_ref().is_some_and(|b| !b.is_empty());
        let pw_typed = h
            .pw_drafts
            .borrow()
            .get(ssid)
            .is_some_and(|p| !p.is_empty());
        let id_typed = h
            .identity_drafts
            .borrow()
            .get(ssid)
            .is_some_and(|i| !i.trim().is_empty());
        let has_pending = h.pending_secret_paths.borrow().contains_key(ssid);
        let is_tls = draft.method.trim().eq_ignore_ascii_case("tls");
        enterprise_connect_ready(pw_typed, tls_ready, id_typed, has_pending, saved, is_tls)
    } else {
        !needs_password
            || h.pw_drafts
                .borrow()
                .get(ssid)
                .map(|p| password_problem(p).is_none())
                .unwrap_or(false)
    };
    if let Some((btn, _, _)) = h.action_btns.borrow().get(ssid) {
        if h.connecting.borrow().contains_key(ssid) {
            return;
        }
        btn.set_sensitive(ready);
    }
}
