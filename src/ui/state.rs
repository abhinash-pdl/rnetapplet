use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use super::list::CachedApRow;
use super::theme::StrengthSetter;
use crate::nm_client::aps::Security;
use crate::state::{BackendCmd, Model, Ssid};
use crate::ui::list::refresh_list;

pub type ActionBtn = (gtk4::Button, gtk4::Box, gtk4::Box);

#[derive(Clone)]
pub struct EnterpriseDraft {
    pub method: String,
    pub phase2: String,
    pub anonymous: String,
    pub domain: String,
    pub ca_mode: u32,
    pub ca_name: String,
    pub ca_bytes: Option<Vec<u8>>,
    pub cert_name: String,
    pub cert_bytes: Option<Vec<u8>>,
    pub key_name: String,
    pub key_bytes: Option<Vec<u8>>,
    pub key_password: String,
    pub advanced_dirty: bool,
}

impl Default for EnterpriseDraft {
    fn default() -> Self {
        Self {
            method: "peap".to_string(),
            phase2: "mschapv2".to_string(),
            anonymous: String::new(),
            domain: String::new(),
            ca_mode: 0,
            ca_name: String::new(),
            ca_bytes: None,
            cert_name: String::new(),
            cert_bytes: None,
            key_name: String::new(),
            key_bytes: None,
            key_password: String::new(),
            advanced_dirty: false,
        }
    }
}

impl EnterpriseDraft {
    pub fn to_options(&self) -> crate::state::EnterpriseOptions {
        crate::state::EnterpriseOptions {
            method: self.method.clone(),
            phase2_auth: self.phase2.clone(),
            anonymous_identity: self.anonymous.clone(),
            domain_suffix: self.domain.clone(),
            ca_mode: self.ca_mode.min(2) as u8,
            ca_cert: self.ca_bytes.clone(),
            client_cert: self.cert_bytes.clone(),
            private_key: self.key_bytes.clone(),
            private_key_password: crate::state::Secret::from(self.key_password.clone()),
        }
    }
}

#[derive(Clone)]
pub(crate) struct UiHandles {
    pub fit: Rc<dyn Fn()>,

    pub grow: Rc<dyn Fn(i32)>,

    pub grow_by: Rc<dyn Fn(i32)>,

    pub anim_until: Rc<Cell<i64>>,

    pub extra_heights: Rc<RefCell<HashMap<Ssid, i32>>>,
    pub scroll: gtk4::ScrolledWindow,
    pub list: gtk4::ListBox,
    pub root: gtk4::Window,
    pub model: Rc<RefCell<Arc<Model>>>,
    pub query: Rc<RefCell<String>>,
    pub expanded: Rc<RefCell<Option<Ssid>>>,
    pub errors: Rc<RefCell<HashMap<Ssid, String>>>,
    pub vpn_errors: Rc<RefCell<HashMap<String, String>>>,
    pub focus_ssid: Rc<RefCell<Option<Ssid>>>,
    pub pw_drafts: Rc<RefCell<HashMap<Ssid, String>>>,
    pub identity_drafts: Rc<RefCell<HashMap<Ssid, String>>>,
    pub identity_entries: Rc<RefCell<HashMap<Ssid, gtk4::Entry>>>,
    pub eap_drafts: Rc<RefCell<HashMap<Ssid, EnterpriseDraft>>>,
    pub eap_widgets: Rc<RefCell<Vec<gtk4::Widget>>>,
    pub kb_focus_idx: Rc<Cell<i32>>,
    pub scroll_tick: Rc<RefCell<Option<gtk4::TickCallbackId>>>,
    pub fade_rows: Rc<RefCell<Vec<Ssid>>>,
    pub force_rebuild: Rc<Cell<bool>>,
    pub hidden_extra: Rc<Cell<i32>>,
    pub hotspot_extra: Rc<Cell<i32>>,
    pub row_cache: Rc<RefCell<HashMap<Ssid, CachedApRow>>>,
    pub connecting: Rc<RefCell<HashMap<Ssid, Instant>>>,
    pub pw_attempt: Rc<RefCell<HashSet<Ssid>>>,
    pub unsaved_attempt: Rc<RefCell<HashSet<Ssid>>>,
    pub pending_secret_paths: Rc<RefCell<HashMap<Ssid, String>>>,
    pub hidden_expanded: Rc<Cell<bool>>,
    pub hidden_closing: Rc<Cell<bool>>,
    pub hidden_card: Rc<RefCell<Option<(gtk4::Revealer, gtk4::ListBoxRow)>>>,
    pub hotspot_card: Rc<RefCell<Option<(gtk4::Revealer, gtk4::ListBoxRow)>>>,
    pub hotspot_closing: Rc<Cell<bool>>,
    pub hidden_error: Rc<RefCell<Option<String>>>,
    pub hidden_error_label: Rc<RefCell<Option<gtk4::Label>>>,
    pub hidden_pass_entry: Rc<RefCell<Option<gtk4::PasswordEntry>>>,
    pub hidden_ssid_entry: Rc<RefCell<Option<gtk4::Entry>>>,
    pub hidden_inflight: Rc<Cell<bool>>,
    pub hotspot_error: Rc<RefCell<Option<String>>>,
    pub hotspot_expanded: Rc<Cell<bool>>,
    pub hotspot_ssid: Rc<RefCell<String>>,
    pub hotspot_psk: Rc<RefCell<crate::state::Secret>>,
    pub hotspot_ssid_dirty: Rc<Cell<bool>>,
    pub hotspot_psk_dirty: Rc<Cell<bool>>,
    pub hotspot_error_label: Rc<RefCell<Option<gtk4::Label>>>,
    pub hotspot_btn: gtk4::Button,
    pub hotspot_pending: Rc<Cell<u8>>,
    pub hotspot_pending_gen: Rc<Cell<u64>>,
    pub shift_ticks: Rc<RefCell<HashMap<Ssid, (gtk4::ListBoxRow, gtk4::TickCallbackId)>>>,
    pub refresh_intervals: Rc<RefCell<HashMap<Ssid, gtk4::glib::SourceId>>>,
    pub flip_gens: Rc<RefCell<HashMap<Ssid, u64>>>,
    pub cert_pick_pending: Rc<Cell<bool>>,
    pub focus_map_pending: Rc<RefCell<HashSet<Ssid>>>,
    pub empty_drops: Rc<Cell<u32>>,
    pub blocked_timeout_pending: Rc<Cell<bool>>,
    pub speeds: Rc<RefCell<(Option<u64>, Option<u64>)>>,
    pub speed_labels: Rc<RefCell<Option<(gtk4::Label, gtk4::Label)>>>,
    pub revealers: Rc<RefCell<HashMap<Ssid, gtk4::Revealer>>>,
    pub chevrons: Rc<RefCell<HashMap<Ssid, gtk4::Image>>>,

    pub rows: Rc<RefCell<HashMap<Ssid, gtk4::ListBoxRow>>>,
    pub action_btns: Rc<RefCell<HashMap<Ssid, ActionBtn>>>,
    pub card_actions: Rc<RefCell<HashMap<Ssid, gtk4::Box>>>,
    pub status: Rc<RefCell<HashMap<Ssid, gtk4::Box>>>,
    pub error_labels: Rc<RefCell<HashMap<Ssid, gtk4::Label>>>,
    pub ssid_labels: Rc<RefCell<HashMap<Ssid, gtk4::Label>>>,
    pub pw_entries: Rc<RefCell<HashMap<Ssid, gtk4::PasswordEntry>>>,
    pub strength_setters: Rc<RefCell<HashMap<Ssid, StrengthSetter>>>,
    pub visible: Rc<Cell<bool>>,
    pub search_entry: Rc<RefCell<Option<gtk4::Widget>>>,
    pub hidden_entries: Rc<RefCell<Vec<gtk4::Widget>>>,
    pub hotspot_entries: Rc<RefCell<Vec<gtk4::Widget>>>,
    pub was_editing: Rc<Cell<bool>>,
    pub notify_gen: Rc<Cell<u64>>,
    pub in_refresh: Rc<Cell<bool>>,
    pub pw_hovered: Rc<Cell<bool>>,
    pub scan_frozen: Arc<AtomicBool>,
    pub pending_model: Rc<RefCell<Option<Arc<crate::state::Model>>>>,
    pub pending_rebuild: Rc<Cell<bool>>,

    pub rebuild_queued: Rc<Cell<bool>>,
    pub last_strengths: Rc<RefCell<HashMap<Ssid, u8>>>,
    pub cmd_tx: async_channel::Sender<BackendCmd>,
}

impl UiHandles {
    pub fn hotspot_active(m: &Model) -> bool {
        m.hotspot.as_ref().is_some_and(|h| h.active)
    }

    pub fn active_ssid(m: &Model) -> Option<&str> {
        if Self::hotspot_active(m) {
            None
        } else {
            m.active_ssid.as_deref()
        }
    }

    pub(crate) fn track_entry(slot: &Rc<RefCell<Vec<gtk4::Widget>>>, w: &gtk4::Widget) {
        if !slot.borrow().iter().any(|e| e == w) {
            slot.borrow_mut().push(w.clone());
        }
    }

    pub fn focus_widget(&self) -> Option<gtk4::Widget> {
        gtk4::prelude::GtkWindowExt::focus(&self.root)
    }

    fn focused_within(&self, roots: &[gtk4::Widget]) -> bool {
        let Some(fw) = self.focus_widget() else {
            return false;
        };
        roots.iter().any(|r| &fw == r || fw.is_ancestor(r))
    }

    fn pw_widgets(&self) -> Vec<gtk4::Widget> {
        let mut out: Vec<gtk4::Widget> = self
            .pw_entries
            .borrow()
            .values()
            .map(|e| e.clone().upcast())
            .collect();
        out.extend(
            self.identity_entries
                .borrow()
                .values()
                .map(|e| e.clone().upcast()),
        );
        out
    }

    pub fn any_entry_focused(&self) -> bool {
        let mut roots = self.pw_widgets();
        roots.extend(self.eap_widgets.borrow().iter().cloned());
        roots.extend(self.hidden_entries.borrow().iter().cloned());
        roots.extend(self.hotspot_entries.borrow().iter().cloned());
        if let Some(s) = self.search_entry.borrow().clone() {
            roots.push(s);
        }
        self.focused_within(&roots)
    }

    pub fn search_is_focused(&self) -> bool {
        let Some(s) = self.search_entry.borrow().clone() else {
            return false;
        };
        self.focused_within(std::slice::from_ref(&s))
    }

    pub fn hidden_is_focused(&self) -> bool {
        let roots = self.hidden_entries.borrow().clone();
        self.focused_within(&roots)
    }

    pub fn hotspot_is_focused(&self) -> bool {
        let roots = self.hotspot_entries.borrow().clone();
        self.focused_within(&roots)
    }

    pub fn eap_draft(&self, ssid: &Ssid) -> EnterpriseDraft {
        self.eap_drafts
            .borrow()
            .get(ssid)
            .cloned()
            .unwrap_or_default()
    }

    pub fn store_eap_draft(&self, ssid: Ssid, draft: EnterpriseDraft) {
        self.eap_drafts.borrow_mut().insert(ssid, draft);
    }

    pub fn track_eap_widget(&self, w: &gtk4::Widget) {
        let mut slot = self.eap_widgets.borrow_mut();
        if !slot.iter().any(|e| e == w) {
            slot.push(w.clone());
        }
    }

    pub fn eap_is_focused(&self) -> bool {
        let roots = self.eap_widgets.borrow().clone();
        self.focused_within(&roots)
    }

    pub fn identity_is_focused(&self) -> bool {
        let roots: Vec<gtk4::Widget> = self
            .identity_entries
            .borrow()
            .values()
            .map(|e| e.clone().upcast())
            .collect();
        self.focused_within(&roots)
    }

    pub fn typing_in_password(&self) -> bool {
        let expanded = self.expanded.borrow();
        let Some(target) = expanded.as_ref() else {
            return false;
        };
        let mut widgets: Vec<gtk4::Widget> = Vec::new();
        if let Some(entry) = self.pw_entries.borrow().get(target).cloned() {
            widgets.push(entry.upcast());
        }
        if let Some(entry) = self.identity_entries.borrow().get(target).cloned() {
            widgets.push(entry.upcast());
        }
        !widgets.is_empty() && self.focused_within(&widgets)
    }

    pub fn should_grab_password_focus(&self, ssid: &Ssid) -> bool {
        if self.connecting.borrow().contains_key(ssid) {
            return true;
        }
        !self.errors.borrow().contains_key(ssid)
    }

    pub fn editing_protected(&self) -> bool {
        self.typing_in_password()
            || self.eap_is_focused()
            || self.identity_is_focused()
            || self.hidden_is_focused()
            || self.hotspot_is_focused()
            || self.pw_hovered.get()
    }

    pub fn refresh_blocked(&self) -> bool {
        !self.force_rebuild.get() && self.editing_protected()
    }

    pub fn sync_scan_lock(&self) {
        let frozen = !self.connecting.borrow().is_empty()
            || !self.pw_attempt.borrow().is_empty()
            || !self.unsaved_attempt.borrow().is_empty()
            || self.hidden_is_focused()
            || self.hotspot_is_focused()
            || self.identity_is_focused()
            || self.eap_is_focused()
            || self.pw_hovered.get();
        let was = self.scan_frozen.swap(frozen, Ordering::Relaxed);
        if was != frozen {
            let _ = self
                .cmd_tx
                .try_send(crate::state::BackendCmd::ScanFrozen(frozen));
        }
        tracing::debug!(frozen, expanded = ?self.expanded.borrow(), "scan lock sync");
        if was && !frozen {
            let _ = self.cmd_tx.try_send(crate::state::BackendCmd::Rescan);
        }
    }

    pub fn sync_focus(&self) {
        self.sync_scan_lock();
        let editing = self.editing_protected();
        let was = self.was_editing.replace(editing);
        if was && !editing && self.visible.get() {
            if self.pending_rebuild.replace(false) {
                refresh_list(self);
            } else {
                self.maybe_restore_pw();
            }
        }
    }

    fn maybe_restore_pw(&self) {
        let Some(ssid) = self.focus_ssid.borrow().clone() else {
            return;
        };
        if !self.should_grab_password_focus(&ssid) {
            return;
        }
        if self.expanded.borrow().as_ref() != Some(&ssid) {
            return;
        }
        if self.any_entry_focused() {
            return;
        }
        if let Some(fw) = self.focus_widget()
            && fw.downcast_ref::<gtk4::Button>().is_some()
        {
            return;
        }
        let h2 = self.clone();
        gtk4::glib::idle_add_local_once(move || {
            if !h2.visible.get() {
                return;
            }
            if h2.any_entry_focused() {
                return;
            }
            if let Some(fw) = h2.focus_widget()
                && fw.downcast_ref::<gtk4::Button>().is_some()
            {
                return;
            }
            let Some(entry) = h2.pw_entries.borrow().get(&ssid).cloned() else {
                return;
            };
            if entry.is_mapped() {
                entry.grab_focus();
            } else {
                let done = std::cell::Cell::new(false);
                entry.connect_map(move |w| {
                    if done.get() || !w.is_mapped() {
                        return;
                    }
                    done.set(true);
                    w.grab_focus();
                });
            }
        });
    }

    pub fn sync_hover(&self, active: bool) {
        self.pw_hovered.set(active);
        self.sync_scan_lock();
        if !active && self.pending_rebuild.replace(false) {
            refresh_list(self);
        }
    }

    pub fn prune_drafts(&self) {
        let mut live: HashSet<Ssid> = self
            .model
            .borrow()
            .aps
            .iter()
            .map(|a| a.ssid.clone())
            .collect();
        if let Some(ssid) = &self.model.borrow().active_ssid {
            live.insert(ssid.clone());
        }
        if let Some(ssid) = &self.model.borrow().activating_ssid {
            live.insert(ssid.clone());
        }
        live.extend(self.connecting.borrow().keys().cloned());
        live.extend(self.pw_attempt.borrow().iter().cloned());
        live.extend(self.unsaved_attempt.borrow().iter().cloned());
        self.pw_drafts.borrow_mut().retain(|k, _| live.contains(k));
        self.identity_drafts
            .borrow_mut()
            .retain(|k, _| live.contains(k));
        self.eap_drafts.borrow_mut().retain(|k, _| live.contains(k));
        self.connecting.borrow_mut().retain(|k, _| live.contains(k));
        self.pending_secret_paths
            .borrow_mut()
            .retain(|k, _| live.contains(k));
        for set in [&self.pw_attempt, &self.unsaved_attempt] {
            set.borrow_mut().retain(|k| live.contains(k));
        }
    }
}

pub(crate) fn shell_equivalent(a: &Model, b: &Model) -> bool {
    a.active_ssid == b.active_ssid
        && a.activating_ssid == b.activating_ssid
        && a.active_iface == b.active_iface
        && a.active_ipv4 == b.active_ipv4
        && a.active_ipv6 == b.active_ipv6
        && a.active_bssid == b.active_bssid
        && a.active_gateway == b.active_gateway
        && a.active_dns == b.active_dns
        && a.active_freq_mhz == b.active_freq_mhz
        && a.active_bitrate_kbps == b.active_bitrate_kbps
        && a.primary_wired == b.primary_wired
        && a.vpn_connections == b.vpn_connections
        && a.nm_online == b.nm_online
        && a.no_internet == b.no_internet
        && a.wifi_enabled == b.wifi_enabled
        && a.networking_enabled == b.networking_enabled
        && a.wired == b.wired
        && UiHandles::hotspot_active(a) == UiHandles::hotspot_active(b)
        && a.hotspot
            .as_ref()
            .map(|h| (&h.ssid, &h.psk, h.shared_radio))
            == b.hotspot
                .as_ref()
                .map(|h| (&h.ssid, &h.psk, h.shared_radio))
        && (a.scanning == b.scanning || (!a.aps.is_empty() && !b.aps.is_empty()))
}

pub(crate) fn ap_layout_key(
    ap: &crate::state::Ap,
) -> (Security, bool, i32, crate::nm_client::aps::Bands) {
    (ap.security, ap.saved, ap.priority, ap.bands)
}

pub(crate) fn list_equivalent(a: &Model, b: &Model) -> bool {
    if !shell_equivalent(a, b) {
        return false;
    }
    if a.aps.len() != b.aps.len() {
        return false;
    }

    fn key_of(m: &Model) -> HashMap<&str, (Security, bool, i32, crate::nm_client::aps::Bands)> {
        m.aps
            .iter()
            .map(|ap| (ap.ssid.as_str(), ap_layout_key(ap)))
            .collect()
    }
    let (left, right) = (key_of(a), key_of(b));
    left.len() == right.len()
        && left
            .iter()
            .all(|(ssid, key)| right.get(ssid).is_some_and(|other| *other == *key))
}

pub(crate) fn structural_change(old: &Model, new: &Model) -> bool {
    !list_equivalent(old, new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nm_client::aps::{Bands, Security};
    use crate::state::Ap;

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

    fn model(aps: Vec<Ap>) -> Model {
        Model {
            aps: Arc::from(aps),
            ..Model::empty()
        }
    }

    #[test]
    fn strength_jitter_alone_is_not_structural() {
        let a = model(vec![ap("A", 30), ap("B", 70)]);
        let b = model(vec![ap("A", 55), ap("B", 71)]);
        assert!(!structural_change(&a, &b));
    }

    #[test]
    fn reordering_aps_is_not_structural() {
        let a = model(vec![ap("A", 30), ap("B", 70)]);
        let b = model(vec![ap("B", 70), ap("A", 30)]);
        assert!(!structural_change(&a, &b));
    }

    #[test]
    fn a_new_network_is_structural() {
        let a = model(vec![ap("A", 30)]);
        let b = model(vec![ap("A", 30), ap("B", 40)]);
        assert!(structural_change(&a, &b));
    }

    #[test]
    fn a_lost_network_is_structural() {
        let a = model(vec![ap("A", 30), ap("B", 40)]);
        let b = model(vec![ap("A", 30)]);
        assert!(structural_change(&a, &b));
    }

    #[test]
    fn becoming_secured_is_structural() {
        let a = model(vec![Ap {
            security: Security::Open,
            freq_mhz: None,
            ..ap("A", 30)
        }]);
        let b = model(vec![Ap {
            security: Security::Wpa,
            freq_mhz: None,
            ..ap("A", 30)
        }]);
        assert!(structural_change(&a, &b));
    }

    #[test]
    fn becoming_saved_is_structural() {
        let a = model(vec![ap("A", 30)]);
        let b = model(vec![Ap {
            saved: true,
            ..ap("A", 30)
        }]);
        assert!(structural_change(&a, &b));
    }

    #[test]
    fn priority_change_is_structural() {
        let a = model(vec![ap("A", 30)]);
        let b = model(vec![Ap {
            priority: 7,
            ..ap("A", 30)
        }]);
        assert!(structural_change(&a, &b));
    }

    #[test]
    fn losing_active_is_structural() {
        let mut a = model(vec![ap("A", 30)]);
        a.active_ssid = Some("A".into());
        let b = model(vec![ap("A", 30)]);
        assert!(structural_change(&a, &b));
    }

    #[test]
    fn nm_offline_is_structural() {
        let a = model(vec![ap("A", 30)]);
        let b = Model {
            nm_online: false,
            ..model(vec![ap("A", 30)])
        };
        assert!(structural_change(&a, &b));
    }

    #[test]
    fn identical_models_are_equivalent() {
        let a = model(vec![ap("A", 30), ap("B", 40)]);
        let b = model(vec![ap("A", 30), ap("B", 40)]);
        assert!(!structural_change(&a, &b));
    }

    #[test]
    fn a_hotspot_psk_change_is_structural() {
        use crate::state::HotspotInfo;
        let a = Model {
            hotspot: Some(HotspotInfo {
                secured: true,
                ssid: "H".into(),
                psk: Some("oldpass".into()),
                active: true,
                shared_radio: false,
                pending: 0,
            }),
            ..model(vec![])
        };
        let b = Model {
            hotspot: Some(HotspotInfo {
                secured: true,
                ssid: "H".into(),
                psk: Some("newpass".into()),
                active: true,
                shared_radio: false,
                pending: 0,
            }),
            ..model(vec![])
        };
        assert!(structural_change(&a, &b));
    }
}
