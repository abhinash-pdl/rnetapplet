use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gtk4::prelude::*;

use super::hidden::ensure_hidden_card;
use super::hotspot::{effective_pending, ensure_hotspot_card, hotspot_shown};
use super::row::{ActiveInfo, ap_row, expander, section_label, wired_row};
use super::state::{ActionBtn, UiHandles, structural_change};
use super::theme::StrengthSetter;
use super::vpn::vpn_row;
use crate::nm_client::aps::{Bands, Security};
use crate::state::{Ap, Model, Ssid};

pub(crate) type ApRowCacheKey = (Security, bool, Bands, bool, Option<String>, bool, bool);

pub(crate) fn ap_row_cache_key(
    ap: &Ap,
    expanded: bool,
    err: Option<&str>,
    connecting: bool,
    pending_secret: bool,
) -> ApRowCacheKey {
    (
        ap.security,
        ap.saved,
        ap.bands,
        expanded,
        err.map(str::to_string),
        connecting,
        pending_secret,
    )
}

#[derive(Clone)]
pub(crate) struct CachedApRow {
    pub key: ApRowCacheKey,
    pub row: gtk4::ListBoxRow,
    pub revealer: gtk4::Revealer,
    pub chevron: Option<gtk4::Image>,
    pub ssid_label: gtk4::Label,
    pub pw_entry: Option<gtk4::PasswordEntry>,
    pub identity_entry: Option<gtk4::Entry>,
    pub action_btn: Option<ActionBtn>,
    pub card_actions: gtk4::Box,
    pub status: gtk4::Box,
    pub error_label: Option<gtk4::Label>,
    pub strength_setter: StrengthSetter,
}

pub(crate) fn merge_ap_sets(
    current: &[Ap],
    fresh: &[Ap],
    active: Option<&str>,
    known: &HashMap<Ssid, u8>,
) -> Vec<Ap> {
    if current.is_empty() {
        return fresh.to_vec();
    }
    let fresh_set: HashSet<&str> = fresh.iter().map(|a| a.ssid.as_str()).collect();
    let mut out: Vec<Ap> = fresh.to_vec();
    for ap in current {
        if fresh_set.contains(ap.ssid.as_str()) {
            continue;
        }
        if Some(ap.ssid.as_str()) == active {
            let mut kept = ap.clone();
            if let Some(s) = known.get(&ap.ssid) {
                kept.strength = *s;
            }
            out.push(kept);
        }
    }
    crate::state::sort_aps(&mut out);
    out
}

pub(crate) fn filter_aps<'a>(aps: &'a [Ap], query: &str) -> Vec<&'a Ap> {
    let q = query.trim();
    if q.is_empty() {
        return aps.iter().collect();
    }
    let q = q.to_lowercase();
    aps.iter()
        .filter(|ap| ap.ssid.to_lowercase().contains(&q))
        .collect()
}

fn wifi_off_row(h: &UiHandles, airplane: bool) -> gtk4::ListBoxRow {
    let holder = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    holder.set_margin_top(18);
    holder.set_margin_bottom(18);
    holder.set_margin_start(16);
    holder.set_margin_end(16);

    let msg = if airplane {
        "Wi-Fi is off (all networking off)"
    } else {
        "Wi-Fi is off"
    };
    let label = gtk4::Label::new(Some(msg));
    label.add_css_class("dim-label");
    holder.append(&label);

    if !airplane {
        let turn_on = gtk4::Button::with_label("Turn On");
        turn_on.set_halign(gtk4::Align::Center);
        let tx = h.cmd_tx.clone();
        turn_on.connect_clicked(move |_| {
            if tx
                .try_send(crate::state::BackendCmd::SetWifi(true))
                .is_err()
            {
                tracing::warn!("SetWifi command dropped; backend channel unavailable");
            }
        });
        holder.append(&turn_on);
    }

    let row = gtk4::ListBoxRow::new();
    row.set_activatable(false);
    row.set_selectable(false);
    row.set_child(Some(&holder));
    row
}

pub(crate) fn update_strengths(h: &UiHandles, m: &Model) {
    let setters = h.strength_setters.borrow().clone();
    for ap in m.aps.iter() {
        if let Some(set) = setters.get(&ap.ssid) {
            set(ap.strength);
        }
    }
}

pub(crate) fn animate_row_shift(
    h: &UiHandles,
    ssid: &Ssid,
    row: &gtk4::ListBoxRow,
    delta: i32,
    fade: bool,
) {
    let span = crate::ui::motion::reveal_ms();
    if span == 0 || delta == 0 {
        return;
    }
    if let Some((_, prev_id)) = h.shift_ticks.borrow_mut().remove(ssid) {
        prev_id.remove();
    }
    if fade {
        row.set_opacity(0.0);
    } else {
        row.set_opacity(1.0);
    }
    row.set_margin_top(delta);
    let t0 = crate::ui::motion::now_ms();
    let span_f = span as f64;
    let w = row.clone();
    let h2 = h.clone();
    let ssid_done = ssid.clone();
    let id = w.clone().add_tick_callback(move |_, _| {
        let p = ((crate::ui::motion::now_ms() - t0) as f64 / span_f).clamp(0.0, 1.0);
        let eased = crate::ui::motion::ease_out_cubic(p);
        if fade {
            w.set_opacity(eased);
        }
        if p >= 1.0 {
            if fade {
                w.set_opacity(1.0);
            }
            w.set_margin_top(0);
            h2.shift_ticks.borrow_mut().remove(&ssid_done);
            gtk4::glib::ControlFlow::Break
        } else {
            w.set_margin_top((delta as f64 * (1.0 - eased)).round() as i32);
            gtk4::glib::ControlFlow::Continue
        }
    });
    h.shift_ticks
        .borrow_mut()
        .insert(ssid.clone(), (row.clone(), id));
}

pub(crate) fn reorder_rows(h: &UiHandles, wanted: &[Ssid]) -> bool {
    let rows = h.rows.borrow().clone();
    if rows.is_empty() {
        return false;
    }
    let owner = |w: &gtk4::Widget| -> Option<Ssid> {
        rows.iter()
            .find(|(_, r)| r.upcast_ref::<gtk4::Widget>() == w)
            .map(|(s, _)| s.clone())
    };
    let mut children: Vec<gtk4::Widget> = Vec::new();
    let mut child = h.list.first_child();
    while let Some(c) = child {
        child = c.next_sibling();
        children.push(c.upcast());
    }
    let slots: Vec<(usize, Ssid)> = children
        .iter()
        .enumerate()
        .filter_map(|(i, w)| owner(w).map(|s| (i, s)))
        .collect();
    if slots.len() != wanted.len() {
        return false;
    }
    if slots
        .iter()
        .map(|(_, s)| s.as_str())
        .eq(wanted.iter().map(Ssid::as_str))
    {
        return false;
    }
    let reordered: Vec<gtk4::ListBoxRow> =
        wanted.iter().filter_map(|s| rows.get(s)).cloned().collect();
    if reordered.len() != wanted.len() {
        return false;
    }
    let focus = rows
        .iter()
        .find(|(_, r)| r.is_focus())
        .map(|(_, r)| r.clone());
    let saved_scroll = h.scroll.vadjustment().value();
    let mut before: HashMap<Ssid, i32> = HashMap::new();
    for (_, ssid) in &slots {
        if let Some(row) = rows.get(ssid)
            && let Some(bounds) = row.compute_bounds(&h.list)
        {
            before.insert(ssid.clone(), bounds.y().round() as i32);
        }
    }
    for (i, _) in &slots {
        h.list.remove(&children[*i]);
    }
    for (n, (i, _)) in slots.iter().enumerate() {
        h.list.insert(&reordered[n], *i as i32);
    }
    {
        let width = h.scroll.width();
        if width > 0 {
            let adj = h.scroll.vadjustment();
            let page = adj.page_size();
            if page > 0.0 {
                let (_, natural, _, _) = h.list.measure(gtk4::Orientation::Vertical, width);
                let max = (natural as f64 - page).max(adj.lower());
                adj.set_value(saved_scroll.clamp(adj.lower(), max));
            }
        }
    }
    for ssid in wanted {
        if let (Some(row), Some(old_y)) = (rows.get(ssid), before.get(ssid))
            && let Some(bounds) = row.compute_bounds(&h.list)
        {
            let delta = *old_y - bounds.y().round() as i32;
            if delta != 0 {
                animate_row_shift(h, ssid, row, delta, false);
            }
        }
    }
    if let Some(row) = &focus
        && reordered.contains(row)
    {
        row.grab_focus();
        if let Some(pos) = wanted.iter().position(|s| rows.get(s) == Some(row)) {
            h.kb_focus_idx.set(pos as i32);
        }
    }
    tracing::debug!(moved = reordered.len(), "rows reordered in place");
    true
}

fn wanted_order(h: &UiHandles, m: &Model) -> Vec<Ssid> {
    let q = h.query.borrow().clone();
    let v = visible(m, &q);
    let mut out: Vec<Ssid> = Vec::new();
    if let Some(ssid) = v.active {
        out.push(ssid.into());
    } else if let Some(ap) = v.connected {
        out.push(ap.ssid.clone());
    }
    out.extend(v.available.iter().map(|ap| ap.ssid.clone()));
    out
}

fn ingest(h: &UiHandles, m: Arc<Model>) {
    h.pending_model.borrow_mut().take();
    h.prune_drafts();
    if let Some(active) = m.active_ssid.as_ref() {
        h.connecting.borrow_mut().remove(active);
        h.pw_attempt.borrow_mut().remove(active);
        h.unsaved_attempt.borrow_mut().remove(active);
        h.pw_drafts.borrow_mut().remove(active);
        if let Some(id) = h.refresh_intervals.borrow_mut().remove(active) {
            id.remove();
        }
        h.identity_drafts.borrow_mut().remove(active);
        h.eap_drafts.borrow_mut().remove(active);
        h.errors.borrow_mut().remove(active);
        h.pending_secret_paths.borrow_mut().remove(active);
    }
    for ap in m.aps.iter() {
        h.last_strengths
            .borrow_mut()
            .insert(ap.ssid.clone(), ap.strength);
    }
    let merged = {
        let cur = h.model.borrow().clone();
        let radio_changed = m.wifi_enabled != cur.wifi_enabled
            || m.networking_enabled != cur.networking_enabled
            || m.nm_online != cur.nm_online;
        if radio_changed {
            m.aps.to_vec()
        } else {
            merge_ap_sets(
                &cur.aps,
                &m.aps,
                m.active_ssid.as_deref().or(cur.active_ssid.as_deref()),
                &h.last_strengths.borrow(),
            )
        }
    };
    let live: HashSet<&str> = merged.iter().map(|a| a.ssid.as_str()).collect();
    tracing::info!(
        aps = merged.len(),
        active = ?m.active_ssid.as_deref(),
        "ui ingested model"
    );
    h.last_strengths
        .borrow_mut()
        .retain(|ssid, _| live.contains(ssid.as_str()));
    let mut stored = m.as_ref().clone();
    stored.aps = merged.into();
    *h.model.borrow_mut() = Arc::new(stored);
}

pub(crate) fn apply_model(h: &UiHandles, m: Arc<Model>) {
    if m.aps.is_empty() {
        let cur = h.model.borrow();
        if !cur.aps.is_empty()
            && m.wifi_enabled == cur.wifi_enabled
            && m.networking_enabled == cur.networking_enabled
            && m.nm_online == cur.nm_online
            && h.empty_drops.get() < 3
        {
            h.empty_drops.set(h.empty_drops.get() + 1);
            tracing::debug!("dropping empty model over populated list");
            return;
        }
        h.empty_drops.set(0);
    } else {
        h.empty_drops.set(0);
    }
    if h.refresh_blocked() {
        *h.pending_model.borrow_mut() = Some(m);
        if !h.blocked_timeout_pending.replace(true) {
            let h2 = h.clone();
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
                h2.blocked_timeout_pending.set(false);
                if h2.pending_model.borrow().is_none() || !h2.visible.get() {
                    return;
                }
                if h2.refresh_blocked() && !h2.typing_in_password() {
                    h2.force_rebuild.set(true);
                }
                request_rebuild(&h2);
            });
        }
        return;
    }
    if !h.visible.get() {
        ingest(h, m);
        return;
    }
    let old = h.model.borrow().clone();
    ingest(h, m);
    let structural = structural_change(&old, &h.model.borrow());
    if structural {
        if old.active_ssid != h.model.borrow().active_ssid {
            let mut fades = h.fade_rows.borrow_mut();
            if let Some(was) = &old.active_ssid
                && !fades.contains(was)
            {
                fades.push(was.clone());
            }
            if let Some(now) = &h.model.borrow().active_ssid
                && Some(now) != old.active_ssid.as_ref()
                && !fades.contains(now)
            {
                fades.push(now.clone());
            }
        }
        request_rebuild(h);
        return;
    }
    let now = h.model.borrow().clone();
    update_strengths(h, &now);
    if crate::ui::motion::now_ms() >= h.anim_until.get() {
        if reorder_rows(h, &wanted_order(h, &now)) {
            h.prune_drafts();
        }
    } else {
        let wait = (h.anim_until.get() - crate::ui::motion::now_ms()).max(0) as u64;
        let h2 = h.clone();
        gtk4::glib::timeout_add_local_once(
            std::time::Duration::from_millis(wait + 30),
            move || {
                let now = h2.model.borrow().clone();
                if reorder_rows(&h2, &wanted_order(&h2, &now)) {
                    h2.prune_drafts();
                }
            },
        );
    }
}

pub(crate) fn request_rebuild(h: &UiHandles) {
    if h.refresh_blocked() || !h.visible.get() {
        h.pending_rebuild.set(true);
        return;
    }
    if h.rebuild_queued.replace(true) {
        return;
    }
    let h = h.clone();
    gtk4::glib::idle_add_local_once(move || {
        if h.refresh_blocked() || !h.visible.get() {
            h.rebuild_queued.set(false);
            h.pending_rebuild.set(true);
            return;
        }
        let wait = h.anim_until.get() - crate::ui::motion::now_ms();
        if wait > 0 {
            let h2 = h.clone();
            gtk4::glib::timeout_add_local_once(
                std::time::Duration::from_millis((wait + 30) as u64),
                move || {
                    h2.rebuild_queued.set(false);
                    if h2.refresh_blocked() || !h2.visible.get() {
                        h2.pending_rebuild.set(true);
                        return;
                    }
                    if crate::ui::motion::now_ms() < h2.anim_until.get() {
                        h2.pending_rebuild.set(true);
                        request_rebuild(&h2);
                        return;
                    }
                    refresh_list(&h2);
                },
            );
            return;
        }
        h.rebuild_queued.set(false);
        refresh_list(&h);
    });
}

pub(crate) fn request_rebuild_coalesced(h: &UiHandles) {
    request_rebuild(h);
}

pub(crate) fn reset_rows(h: &UiHandles) {
    h.kb_focus_idx.set(-1);
    h.eap_widgets.borrow_mut().clear();
    h.rows.borrow_mut().clear();
    h.revealers.borrow_mut().clear();
    h.chevrons.borrow_mut().clear();
    h.status.borrow_mut().clear();

    h.action_btns.borrow_mut().clear();
    h.card_actions.borrow_mut().clear();
    h.error_labels.borrow_mut().clear();
    h.ssid_labels.borrow_mut().clear();
    h.pw_entries.borrow_mut().clear();
    h.identity_entries.borrow_mut().clear();
    h.hotspot_entries.borrow_mut().clear();
    h.strength_setters.borrow_mut().clear();
    *h.speed_labels.borrow_mut() = None;
}

pub(crate) fn teardown(h: &UiHandles) {
    for (_, (_, id)) in h.shift_ticks.borrow_mut().drain() {
        id.remove();
    }
    h.focus_map_pending.borrow_mut().clear();
    h.pending_model.borrow_mut().take();
    h.fade_rows.borrow_mut().clear();
    h.pending_secret_paths.borrow_mut().clear();
    *h.hidden_pass_entry.borrow_mut() = None;
    *h.hidden_ssid_entry.borrow_mut() = None;
    *h.hidden_error_label.borrow_mut() = None;
    h.hidden_inflight.set(false);
    h.kb_focus_idx.set(-1);
    h.row_cache.borrow_mut().clear();
    reset_rows(h);
    while let Some(child) = h.list.first_child() {
        h.list.remove(&child);
    }
    *h.hidden_card.borrow_mut() = None;
    h.hidden_expanded.set(false);
    h.hidden_closing.set(false);
    *h.hotspot_card.borrow_mut() = None;
    h.hotspot_expanded.set(false);
    h.hotspot_closing.set(false);
    *h.hotspot_ssid.borrow_mut() = String::new();
    *h.hotspot_psk.borrow_mut() = crate::state::Secret::from("");
    h.hotspot_ssid_dirty.set(false);
    h.hotspot_psk_dirty.set(false);
    h.hidden_entries.borrow_mut().clear();
    h.pw_hovered.set(false);
    h.was_editing.set(false);
    h.focus_ssid.borrow_mut().take();
    h.sync_scan_lock();
}

pub(crate) fn schedule_teardown(h: &UiHandles) {
    let h = h.clone();
    gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
        if !h.visible.get() {
            teardown(&h);
        }
    });
}

pub(crate) fn restore_focus(h: &UiHandles) {
    let target = h.focus_ssid.borrow().clone();
    let (Some(ssid), Some(entry)) = (
        target.as_ref(),
        target
            .as_ref()
            .and_then(|s| h.pw_entries.borrow().get(s).cloned()),
    ) else {
        return;
    };
    if !h.should_grab_password_focus(ssid) {
        return;
    }

    if entry.is_mapped() {
        super::row::grab_focus_keep_scroll(h, entry.upcast_ref());
        super::row::ensure_expanded_visible(h, ssid);
        return;
    }
    if !h.focus_map_pending.borrow_mut().insert(ssid.clone()) {
        return;
    }
    let done = std::cell::Cell::new(false);
    let h2 = h.clone();
    let ssid_owned = ssid.clone();
    entry.connect_map(move |w| {
        if done.get() || !w.is_mapped() {
            return;
        }
        done.set(true);
        h2.focus_map_pending.borrow_mut().remove(&ssid_owned);
        super::row::grab_focus_keep_scroll(&h2, w.upcast_ref());
        super::row::ensure_expanded_visible(&h2, &ssid_owned);
    });
}

pub(crate) struct Visible<'a> {
    pub active: Option<&'a str>,
    pub connected: Option<&'a Ap>,
    pub available: Vec<&'a Ap>,
    pub nm_online: bool,
}

pub(crate) fn visible<'a>(m: &'a Model, query: &str) -> Visible<'a> {
    let active = UiHandles::active_ssid(m);
    let matched = filter_aps(&m.aps, query);
    let connected = active.and_then(|ssid| matched.iter().copied().find(|ap| ap.ssid == ssid));
    let available = matched
        .into_iter()
        .filter(|ap| Some(ap.ssid.as_str()) != active)
        .collect();
    Visible {
        active,
        connected,
        available,
        nm_online: m.nm_online,
    }
}

pub(crate) fn refresh_list(h: &UiHandles) {
    let forced = h.force_rebuild.get();
    tracing::debug!(
        blocked = h.refresh_blocked(),
        forced,
        "refresh_list invoked"
    );
    if h.refresh_blocked() {
        h.pending_rebuild.set(true);
        return;
    }
    if h.in_refresh.get() {
        h.pending_rebuild.set(true);
        return;
    }
    h.force_rebuild.set(false);
    h.in_refresh.set(true);
    h.pending_rebuild.set(false);
    let pending = h.pending_model.borrow_mut().take();
    if let Some(m) = pending {
        ingest(h, m);
    }
    let focus_target = h.focus_ssid.borrow().clone();
    let adj = h.scroll.vadjustment();
    let saved_pos = adj.value();

    reset_rows(h);
    while let Some(child) = h.list.first_child() {
        h.list.remove(&child);
    }

    let m = h.model.borrow().clone();
    let q = h.query.borrow().clone();
    let mut exp = h.expanded.borrow().clone();
    let errs = h.errors.borrow().clone();
    let v = visible(&m, &q);
    if let Some(exp_ssid) = exp.clone() {
        let still_visible = v.connected.map(|a| &a.ssid) == Some(&exp_ssid)
            || v.available.iter().any(|a| a.ssid == exp_ssid);
        if !still_visible {
            exp = None;
            *h.expanded.borrow_mut() = None;
            if h.focus_ssid.borrow().as_ref() == Some(&exp_ssid) {
                h.focus_ssid.borrow_mut().take();
            }
            h.extra_heights.borrow_mut().remove(&exp_ssid);
        }
    }
    {
        let mut live: HashSet<&str> = v.available.iter().map(|a| a.ssid.as_str()).collect();
        if let Some(c) = v.connected {
            live.insert(c.ssid.as_str());
        }
        h.extra_heights
            .borrow_mut()
            .retain(|ssid, _| live.contains(ssid.as_str()));
    }
    let se = expander(h);

    if h.hidden_expanded.get() || h.hidden_closing.get() {
        let (rev, row) = ensure_hidden_card(h);
        if h.hidden_closing.get() && !h.hidden_expanded.get() {
            rev.set_reveal_child(false);
        }
        h.list.append(&row);
    }

    if !v.nm_online {
        let banner = gtk4::Label::new(Some("NetworkManager unavailable"));
        banner.set_halign(gtk4::Align::Start);
        banner.add_css_class("error");
        banner.set_wrap(true);
        banner.set_margin_start(8);
        banner.set_margin_end(8);
        banner.set_margin_top(8);
        h.list.append(&banner);
    }

    if !m.vpn_connections.is_empty() {
        h.list.append(&section_label("VPN"));
        for vpn in m.vpn_connections.iter() {
            h.list.append(&vpn_row(vpn, h));
        }
    }

    if let Some(wired) = m.wired.as_ref() {
        h.list.append(&section_label("Wired"));
        h.list.append(&wired_row(wired, h));
    }
    if hotspot_shown(h) {
        let (rev, row) = ensure_hotspot_card(h);
        h.list.append(&row);
        let rev = rev.clone();
        let h2 = h.clone();
        gtk4::glib::idle_add_local_once(move || {
            let show = h2.hotspot_expanded.get()
                || effective_pending(&h2) != 0
                || UiHandles::hotspot_active(&h2.model.borrow())
                || h2.hotspot_error.borrow().is_some();
            rev.set_reveal_child(show);
        });
    }

    if let Some(ssid) = v.active {
        let strength = v
            .connected
            .map(|ap| ap.strength)
            .or_else(|| h.last_strengths.borrow().get(ssid).copied())
            .unwrap_or(0);
        let synthetic = Ap {
            ssid: ssid.into(),
            strength,
            security: m
                .aps
                .iter()
                .find(|a| a.ssid.as_str() == ssid)
                .map(|a| a.security)
                .unwrap_or(crate::nm_client::aps::Security::Open),
            freq_mhz: None,
            bands: v
                .connected
                .map(|ap| ap.bands)
                .unwrap_or(crate::nm_client::aps::Bands::NONE),
            saved: true,
            known: true,
            priority: 0,
        };
        let ap = v.connected.unwrap_or(&synthetic);
        h.list.append(&section_label("Connected"));
        let is_exp = exp.as_deref() == Some(ssid);
        let dns = m.active_dns.join(", ");
        let connected_row = ap_row(
            ap,
            true,
            ActiveInfo {
                iface: m.active_iface.as_deref(),
                ipv4: m.active_ipv4.as_deref(),
                ipv6: m.active_ipv6.as_deref(),
                bssid: m.active_bssid.as_deref(),
                gateway: m.active_gateway.as_deref(),
                dns: (!dns.is_empty()).then_some(dns.as_str()),
                freq_mhz: m.active_freq_mhz,
            },
            is_exp,
            None,
            h,
            se.clone(),
        );
        h.rows
            .borrow_mut()
            .insert(ssid.into(), connected_row.clone());
        h.list.append(&connected_row);
    }

    let wifi_off = !m.wifi_enabled;
    let n_available = v.available.len();
    let sharing = m
        .hotspot
        .as_ref()
        .is_some_and(|hs| hs.active && hs.shared_radio);
    if wifi_off {
        h.list.append(&wifi_off_row(h, m.airplane_mode()));
    } else {
        if n_available > 0 || v.active.is_none() || sharing {
            h.list.append(&section_label("Available"));
        }
        if sharing {
            let l = gtk4::Label::new(Some("Hotspot is on — networks unavailable while sharing"));
            l.add_css_class("dim-label");
            l.set_margin_top(16);
            h.list.append(&l);
        } else if n_available == 0 {
            let l = gtk4::Label::new(Some(if m.scanning {
                "Scanning for networks…"
            } else if m.activating_ssid.is_some() {
                "Connecting…"
            } else {
                "No networks found"
            }));
            l.add_css_class("dim-label");
            l.set_margin_top(16);
            h.list.append(&l);
        }
    }
    if !wifi_off && !sharing {
        for ap in &v.available {
            let is_exp = exp.as_deref() == Some(ap.ssid.as_str());
            let err = errs.get(&ap.ssid).cloned();
            let connecting = h.connecting.borrow().contains_key(&ap.ssid);
            let key = ap_row_cache_key(
                ap,
                is_exp,
                err.as_deref(),
                connecting,
                h.pending_secret_paths.borrow().contains_key(&ap.ssid),
            );
            let cached = h
                .row_cache
                .borrow()
                .get(&ap.ssid)
                .filter(|c| c.key == key)
                .cloned();
            if let Some(c) = cached {
                h.rows.borrow_mut().insert(ap.ssid.clone(), c.row.clone());
                h.revealers
                    .borrow_mut()
                    .insert(ap.ssid.clone(), c.revealer.clone());
                if let Some(img) = &c.chevron {
                    h.chevrons.borrow_mut().insert(ap.ssid.clone(), img.clone());
                }
                h.ssid_labels
                    .borrow_mut()
                    .insert(ap.ssid.clone(), c.ssid_label.clone());
                if let Some(entry) = &c.pw_entry {
                    h.pw_entries
                        .borrow_mut()
                        .insert(ap.ssid.clone(), entry.clone());
                }
                if let Some(entry) = &c.identity_entry {
                    h.identity_entries
                        .borrow_mut()
                        .insert(ap.ssid.clone(), entry.clone());
                }
                if let Some(btn) = &c.action_btn {
                    h.action_btns
                        .borrow_mut()
                        .insert(ap.ssid.clone(), btn.clone());
                }
                h.card_actions
                    .borrow_mut()
                    .insert(ap.ssid.clone(), c.card_actions.clone());
                h.status
                    .borrow_mut()
                    .insert(ap.ssid.clone(), c.status.clone());
                if let Some(label) = &c.error_label {
                    h.error_labels
                        .borrow_mut()
                        .insert(ap.ssid.clone(), label.clone());
                }
                h.strength_setters
                    .borrow_mut()
                    .insert(ap.ssid.clone(), c.strength_setter.clone());
                (c.strength_setter)(ap.strength);
                h.list.append(&c.row);
            } else {
                let row = ap_row(ap, false, ActiveInfo::none(), is_exp, err, h, se.clone());
                h.rows.borrow_mut().insert(ap.ssid.clone(), row.clone());
                let entry = CachedApRow {
                    key,
                    row: row.clone(),
                    revealer: h
                        .revealers
                        .borrow()
                        .get(&ap.ssid)
                        .cloned()
                        .unwrap_or_else(gtk4::Revealer::new),
                    chevron: h.chevrons.borrow().get(&ap.ssid).cloned(),
                    ssid_label: h
                        .ssid_labels
                        .borrow()
                        .get(&ap.ssid)
                        .cloned()
                        .unwrap_or_else(|| gtk4::Label::new(None)),
                    pw_entry: h.pw_entries.borrow().get(&ap.ssid).cloned(),
                    identity_entry: h.identity_entries.borrow().get(&ap.ssid).cloned(),
                    action_btn: h.action_btns.borrow().get(&ap.ssid).cloned(),
                    card_actions: h
                        .card_actions
                        .borrow()
                        .get(&ap.ssid)
                        .cloned()
                        .unwrap_or_else(|| gtk4::Box::new(gtk4::Orientation::Horizontal, 0)),
                    status: h
                        .status
                        .borrow()
                        .get(&ap.ssid)
                        .cloned()
                        .unwrap_or_else(|| gtk4::Box::new(gtk4::Orientation::Horizontal, 0)),
                    error_label: h.error_labels.borrow().get(&ap.ssid).cloned(),
                    strength_setter: h
                        .strength_setters
                        .borrow()
                        .get(&ap.ssid)
                        .cloned()
                        .unwrap_or_else(|| std::rc::Rc::new(|_| {})),
                };
                h.row_cache.borrow_mut().insert(ap.ssid.clone(), entry);
                h.list.append(&row);
            }
        }
        let live: HashSet<&str> = m.aps.iter().map(|a| a.ssid.as_str()).collect();
        h.row_cache
            .borrow_mut()
            .retain(|ssid, _| live.contains(ssid.as_str()));
    }

    let adj2 = adj.clone();
    gtk4::glib::idle_add_local_once(move || {
        let max = (adj2.upper() - adj2.page_size()).max(adj2.lower());
        adj2.set_value(saved_pos.clamp(adj2.lower(), max));
    });

    if let Some(ssid) = focus_target {
        let fw = h.focus_widget();
        let within = |w: &gtk4::Widget| fw.as_ref().is_some_and(|f| f == w || f.is_ancestor(w));
        let other_entry_focused = h
            .pw_entries
            .borrow()
            .iter()
            .any(|(s, e)| s != &ssid && within(&e.clone().upcast()));
        let on_button = fw
            .as_ref()
            .and_then(|w| w.downcast_ref::<gtk4::Button>())
            .is_some();
        if h.visible.get()
            && h.expanded.borrow().as_deref() == Some(ssid.as_str())
            && !h.search_is_focused()
            && !h.hidden_is_focused()
            && !h.hotspot_is_focused()
            && !other_entry_focused
            && !on_button
        {
            *h.focus_ssid.borrow_mut() = Some(ssid);
            restore_focus(h);
        }
    }
    h.in_refresh.set(false);
    let mut rows = 0u32;
    let mut child = h.list.first_child();
    while let Some(c) = child {
        rows += 1;
        child = c.next_sibling();
    }
    tracing::debug!(rows, active = ?h.model.borrow().active_ssid, "list rebuilt");
    if crate::ui::motion::trace_enabled() {
        tracing::info!(
            rows,
            cached = h.row_cache.borrow().len(),
            "trace list rebuilt"
        );
    }
    if h.visible.get() {
        if let Some(k) = exp {
            let child = h.revealers.borrow().get(&k).and_then(|r| r.child());
            let extra = match child {
                Some(c) if h.scroll.width() > 0 => c
                    .measure(gtk4::Orientation::Vertical, h.scroll.width())
                    .1
                    .max(0),
                _ => h.extra_heights.borrow().get(&k).copied().unwrap_or(0),
            };
            (h.grow)(extra);
        } else if h.hidden_expanded.get() {
            let child = h
                .hidden_card
                .borrow()
                .as_ref()
                .and_then(|(r, _)| r.child())
                .filter(|_| h.scroll.width() > 0);
            if let Some(c) = child {
                let extra = c
                    .measure(gtk4::Orientation::Vertical, h.scroll.width())
                    .1
                    .max(0);
                h.hidden_extra.set(extra);
                (h.grow)(extra);
            }
        } else if h.hotspot_expanded.get() {
            let child = h
                .hotspot_card
                .borrow()
                .as_ref()
                .and_then(|(r, _)| r.child())
                .filter(|_| h.scroll.width() > 0);
            if let Some(c) = child {
                let extra = c
                    .measure(gtk4::Orientation::Vertical, h.scroll.width())
                    .1
                    .max(0);
                h.hotspot_extra.set(extra);
                (h.grow)(extra);
            }
        }
    }
    let fades = std::mem::take(&mut *h.fade_rows.borrow_mut());
    if crate::ui::motion::reveal_ms() > 0 {
        for ssid in &fades {
            if let Some(row) = h.rows.borrow().get(ssid).cloned() {
                animate_row_shift(h, ssid, &row, -28, true);
            }
        }
    }
    (h.fit)();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nm_client::aps::{Bands, Security};

    fn ap(ssid: &str, strength: u8) -> Ap {
        Ap {
            ssid: ssid.into(),
            strength,
            security: Security::Wpa,
            freq_mhz: None,
            bands: Bands::NONE,
            saved: false,
            known: false,
            priority: 0,
        }
    }

    #[test]
    fn cache_key_ignores_strength_only_changes() {
        let a = ap("Home", 40);
        let b = ap("Home", 90);
        assert_eq!(
            ap_row_cache_key(&a, false, None, false, false),
            ap_row_cache_key(&b, false, None, false, false)
        );
    }

    #[test]
    fn cache_key_changes_with_layout_relevant_fields() {
        let a = ap("Home", 40);
        let mut banded = a.clone();
        banded.bands = Bands::B5G;
        let mut secured = a.clone();
        secured.security = Security::Enterprise;
        assert_ne!(
            ap_row_cache_key(&a, false, None, false, false),
            ap_row_cache_key(&banded, false, None, false, false)
        );
        assert_ne!(
            ap_row_cache_key(&a, false, None, false, false),
            ap_row_cache_key(&secured, false, None, false, false)
        );
        assert_ne!(
            ap_row_cache_key(&a, false, None, false, false),
            ap_row_cache_key(&a, true, None, false, false)
        );
        assert_ne!(
            ap_row_cache_key(&a, false, None, false, false),
            ap_row_cache_key(&a, false, Some("bad"), false, false)
        );
        assert_ne!(
            ap_row_cache_key(&a, false, None, false, false),
            ap_row_cache_key(&a, false, None, true, false)
        );
    }

    #[test]
    fn filter_empty_returns_all() {
        let aps = vec![ap("Home", 80), ap("Cafe", 40)];
        assert_eq!(filter_aps(&aps, "").len(), 2);
    }

    #[test]
    fn filter_substring_case_insensitive() {
        let aps = vec![ap("HomeNet", 80), ap("Cafe", 40)];
        let out = filter_aps(&aps, "home");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].ssid, "HomeNet");
    }

    #[test]
    fn filter_trims_and_ignores_case() {
        let aps = vec![ap("Alpha", 10), ap("Beta", 20)];
        assert_eq!(filter_aps(&aps, "  BE  ").len(), 1);
    }

    #[test]
    fn filter_borrows_instead_of_cloning() {
        let aps = vec![ap("Home", 80)];
        let out = filter_aps(&aps, "home");
        assert!(std::ptr::eq(out[0], &aps[0]));
    }

    fn known() -> HashMap<Ssid, u8> {
        HashMap::new()
    }

    fn ssids(aps: &[Ap]) -> Vec<&str> {
        aps.iter().map(|a| a.ssid.as_str()).collect()
    }

    #[test]
    fn merge_puts_the_stronger_network_first() {
        let current = vec![ap("Home", 60), ap("Cafe", 40)];
        let loud = vec![ap("Home", 30), ap("Cafe", 90)];
        assert_eq!(
            ssids(&merge_ap_sets(&current, &loud, None, &known())),
            ["Cafe", "Home"]
        );
    }

    #[test]
    fn merge_updates_strengths_and_adds_new_immediately() {
        let current = vec![ap("Home", 60), ap("Cafe", 40)];
        let fresh = vec![ap("Home", 80), ap("Work", 50)];
        let mut known = known();
        known.insert("Home".into(), 80);
        let out = merge_ap_sets(&current, &fresh, None, &known);

        assert_eq!(ssids(&out), vec!["Home", "Work"]);
        let home = out.iter().find(|a| a.ssid == "Home").expect("Home kept");
        assert_eq!(home.strength, 80);
    }

    #[test]
    fn merge_drops_absent_immediately() {
        let current = vec![ap("Home", 60), ap("Cafe", 40)];
        let fresh = vec![ap("Home", 60)];
        let out = merge_ap_sets(&current, &fresh, None, &known());
        assert!(!ssids(&out).contains(&"Cafe"));
    }

    #[test]
    fn merge_drops_absent_immediately_but_keeps_active() {
        let current = vec![ap("Home", 60), ap("Cafe", 40), ap("Gone", 30)];
        let fresh = vec![ap("Home", 60), ap("Cafe", 40)];
        let out = merge_ap_sets(&current, &fresh, Some("Cafe"), &known());
        assert_eq!(ssids(&out), vec!["Home", "Cafe"]);
    }

    #[test]
    fn merge_never_forgets_the_connected_network() {
        let current = vec![ap("Home", 60), ap("Cafe", 40)];
        let fresh = vec![ap("Home", 60)];
        for _ in 0..10 {
            let out = merge_ap_sets(&current, &fresh, Some("Cafe"), &known());
            assert!(ssids(&out).contains(&"Cafe"));
        }
    }

    #[test]
    fn merge_readmits_a_returning_ap() {
        let current = vec![ap("Home", 60)];
        let full = vec![ap("Home", 60), ap("Cafe", 40)];
        let out = merge_ap_sets(&current, &full, None, &known());
        assert_eq!(ssids(&out), vec!["Home", "Cafe"]);
    }

    fn model_with_active(names: &[&str], active: Option<&str>) -> Model {
        Model {
            aps: Arc::from(
                names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| Ap {
                        strength: 80u8.saturating_sub(i as u8),
                        ..ap(n, 0)
                    })
                    .collect::<Vec<_>>(),
            ),
            active_ssid: active.map(Ssid::from),
            ..Model::empty()
        }
    }

    #[test]
    fn every_ap_except_the_active_one_is_available() {
        let names = ["Home", "Cafe", "Work", "Guest"];
        let m = model_with_active(&names, Some("Home"));
        let v = visible(&m, "");
        assert_eq!(v.active, Some("Home"));
        assert_eq!(v.connected.map(|a| a.ssid.as_str()), Some("Home"));
        let got: Vec<&str> = v.available.iter().map(|a| a.ssid.as_str()).collect();
        assert_eq!(got, vec!["Cafe", "Work", "Guest"]);
    }

    #[test]
    fn a_fourteen_network_scan_shows_thirteen_available() {
        let names = [
            "netis",
            "dishhome",
            "sudha",
            "subash",
            "subhasinik",
            "pashupati",
            "supernet",
            "tplink",
            "ntfiber",
            "reshma",
            "worknet",
            "samrat",
            "rita",
            "aarush",
        ];
        let m = model_with_active(&names, Some("dishhome"));
        let v = visible(&m, "");
        assert_eq!(v.available.len(), 13);
        assert!(!v.available.iter().any(|a| a.ssid == "dishhome"));
    }

    #[test]
    fn an_active_ssid_absent_from_the_scan_still_lists_the_rest() {
        let m = model_with_active(&["Cafe", "Work"], Some("Ghost"));
        let v = visible(&m, "");
        assert_eq!(v.active, Some("Ghost"));
        assert!(v.connected.is_none());
        assert_eq!(v.available.len(), 2);
    }

    #[test]
    fn no_active_network_makes_every_ap_available() {
        let m = model_with_active(&["Cafe", "Work"], None);
        let v = visible(&m, "");
        assert!(v.active.is_none());
        assert_eq!(v.available.len(), 2);
    }

    #[test]
    fn an_active_hotspot_hides_the_connected_section() {
        let mut m = model_with_active(&["Cafe", "Work"], Some("Cafe"));
        m.hotspot = Some(crate::state::HotspotInfo {
            secured: true,
            ssid: "Cafe".into(),
            psk: None,
            active: true,
            shared_radio: false,
            pending: 0,
        });
        let v = visible(&m, "");
        assert!(v.active.is_none());
        assert_eq!(v.available.len(), 2);
    }

    #[test]
    fn the_search_query_narrows_both_sections() {
        let m = model_with_active(&["HomeNet", "Cafe", "Work"], Some("Cafe"));
        let v = visible(&m, "wor");
        assert_eq!(v.connected, None);
        assert_eq!(v.available.len(), 1);
        assert_eq!(v.available[0].ssid, "Work");
    }

    #[test]
    fn cache_key_ignores_priority_and_freq_only_changes() {
        let a = ap("Home", 40);
        let mut prioritized = a.clone();
        prioritized.priority = 90;
        prioritized.freq_mhz = Some(5180);
        assert_eq!(
            ap_row_cache_key(&a, false, None, false, false),
            ap_row_cache_key(&prioritized, false, None, false, false)
        );
    }

    #[test]
    fn cache_key_changes_when_pending_secret_appears() {
        let a = ap("Home", 40);
        assert_ne!(
            ap_row_cache_key(&a, false, None, false, false),
            ap_row_cache_key(&a, false, None, false, true)
        );
    }

    #[test]
    fn merge_keeps_active_with_empty_fresh_set() {
        let current = vec![ap("Home", 60), ap("Cafe", 40)];
        let out = merge_ap_sets(&current, &[], Some("Cafe"), &known());
        assert_eq!(ssids(&out), vec!["Cafe"]);
    }

    #[test]
    fn merge_keeps_newly_active_ap_absent_from_fresh() {
        let current = vec![ap("Home", 60), ap("Cafe", 40)];
        let fresh = vec![ap("Home", 70)];
        let out = merge_ap_sets(&current, &fresh, Some("Cafe"), &known());
        assert!(ssids(&out).contains(&"Cafe"));
    }

    #[test]
    fn band_change_is_structural() {
        let names = ["Home", "Cafe"];
        let old = model_with_active(&names, Some("Home"));
        let mut new_aps: Vec<Ap> = old.aps.to_vec();
        new_aps[1].bands = Bands::B5G;
        let new = Model {
            aps: Arc::from(new_aps),
            ..model_with_active(&names, Some("Home"))
        };
        assert!(structural_change(&old, &new));
    }

    #[test]
    fn dns_change_is_structural() {
        let names = ["Home", "Cafe"];
        let old = model_with_active(&names, Some("Home"));
        let mut new = model_with_active(&names, Some("Home"));
        new.active_dns = vec!["1.1.1.1".to_string()];
        assert!(structural_change(&old, &new));
    }

    #[test]
    fn vpn_change_is_structural() {
        let names = ["Home", "Cafe"];
        let old = model_with_active(&names, Some("Home"));
        let mut new = model_with_active(&names, Some("Home"));
        new.vpn_connections = Arc::from(vec![crate::state::VpnConnection {
            id: "wg0".to_string(),
            active: true,
            path: "/org/freedesktop/NetworkManager/ActiveConnection/1".to_string(),
        }]);
        assert!(structural_change(&old, &new));
    }
}
