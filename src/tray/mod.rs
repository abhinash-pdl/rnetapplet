pub use crate::state::BackendCmd as TrayEvent;
use crate::state::{BackendCmd, Model};
use ksni::TrayMethods as _;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
pub struct RnetTray {
    model: Arc<Model>,
    event_tx: async_channel::Sender<BackendCmd>,
    toggle_tx: async_channel::Sender<Option<(i32, i32)>>,
}
impl RnetTray {
    pub fn new(
        model: Arc<Model>,
        event_tx: async_channel::Sender<BackendCmd>,
        toggle_tx: async_channel::Sender<Option<(i32, i32)>>,
    ) -> Self {
        Self {
            model,
            event_tx,
            toggle_tx,
        }
    }
    fn emit(&self, ev: TrayEvent) {
        match self.event_tx.try_send(ev) {
            Ok(()) => {}
            Err(async_channel::TrySendError::Full(ev)) => {
                tracing::warn!(?ev, "tray command dropped; backend channel full");
            }
            Err(async_channel::TrySendError::Closed(ev)) => {
                tracing::error!(?ev, "tray command dropped; backend channel closed");
            }
        }
    }
    fn toggle(&self, pos: Option<(i32, i32)>) {
        match self.toggle_tx.try_send(pos) {
            Ok(()) => {}
            Err(async_channel::TrySendError::Full(pos)) => {
                tracing::warn!(?pos, "tray toggle dropped; popup channel full");
            }
            Err(async_channel::TrySendError::Closed(pos)) => {
                tracing::error!(?pos, "tray toggle dropped; popup channel closed");
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum TrayState {
    NmOffline,
    Airplane,
    HotspotStarting,
    HotspotStopping,
    HotspotActive,
    WifiOff,
    Disconnected,
    NoInternet { wifi: bool },
    Wired,
    WifiStrength(u8),
}

fn classify(model: &Model) -> TrayState {
    if !model.nm_online {
        return TrayState::NmOffline;
    }
    if !model.networking_enabled {
        return TrayState::Airplane;
    }
    if let Some(hs) = &model.hotspot {
        match hs.pending {
            1 => return TrayState::HotspotStarting,
            2 => return TrayState::HotspotStopping,
            _ => {}
        }
        if hs.active {
            return TrayState::HotspotActive;
        }
    }
    let wifi_up = model.active_ssid.is_some();
    let wired_up = model.primary_wired || model.wired.is_some();
    if !model.wifi_enabled && !wired_up {
        return TrayState::WifiOff;
    }
    if !wifi_up && !wired_up {
        return TrayState::Disconnected;
    }
    if model.no_internet && !model.vpn_connections.iter().any(|v| v.active) {
        return TrayState::NoInternet { wifi: wifi_up };
    }
    if model.primary_wired || !wifi_up {
        return TrayState::Wired;
    }
    TrayState::WifiStrength(model.active_strength().unwrap_or(0))
}

fn hotspot_ssid(model: &Model) -> String {
    model
        .hotspot
        .as_ref()
        .map(|h| h.ssid.to_string())
        .unwrap_or_else(|| "hotspot".to_string())
}

#[derive(Debug, PartialEq, Eq)]
enum HotspotMenu {
    Start { enabled: bool, ssid: Option<String> },
    Stop { enabled: bool, ssid: Option<String> },
    CancelStart,
    Stopping,
}

fn hotspot_menu_state(model: &Model) -> HotspotMenu {
    let Some(hs) = &model.hotspot else {
        return HotspotMenu::Start {
            enabled: false,
            ssid: None,
        };
    };
    let ssid = Some(hs.ssid.to_string());
    match hs.pending {
        1 => HotspotMenu::CancelStart,
        2 => HotspotMenu::Stopping,
        _ if hs.active => HotspotMenu::Stop {
            enabled: model.nm_online && model.networking_enabled,
            ssid,
        },
        _ => {
            let valid = hs.psk.as_ref().is_some_and(|psk| {
                crate::nm_client::hotspot::validate_hotspot(hs.ssid.as_str(), psk.as_str()).is_ok()
            });
            HotspotMenu::Start {
                enabled: valid && model.nm_online && model.networking_enabled && model.wifi_enabled,
                ssid,
            }
        }
    }
}
pub fn icon_for(model: &Model) -> String {
    match classify(model) {
        TrayState::NmOffline => "network-offline-symbolic".into(),
        TrayState::Airplane => "airplane-mode-symbolic".into(),
        TrayState::HotspotStarting | TrayState::HotspotStopping | TrayState::HotspotActive => {
            "network-wireless-hotspot-symbolic".into()
        }
        TrayState::WifiOff => "network-wireless-disabled-symbolic".into(),
        TrayState::Disconnected => "network-wireless-offline-symbolic".into(),
        TrayState::NoInternet { wifi: true } => "network-wireless-no-route-symbolic".into(),
        TrayState::NoInternet { wifi: false } => "network-wired-no-route-symbolic".into(),
        TrayState::Wired => "network-wired-symbolic".into(),
        TrayState::WifiStrength(strength) => match strength {
            0..=5 => "network-wireless-signal-none-symbolic",
            6..=30 => "network-wireless-signal-weak-symbolic",
            31..=55 => "network-wireless-signal-ok-symbolic",
            56..=80 => "network-wireless-signal-good-symbolic",
            _ => "network-wireless-signal-excellent-symbolic",
        }
        .into(),
    }
}
pub fn overlay_icon_for(model: &Model) -> String {
    if model.vpn_connections.iter().any(|v| v.active) {
        "network-vpn-symbolic".into()
    } else {
        String::new()
    }
}
fn tooltip_text(model: &Model) -> String {
    match classify(model) {
        TrayState::NmOffline => "NetworkManager unavailable".into(),
        TrayState::Airplane => "Networking off".into(),
        TrayState::HotspotStarting => format!("Hotspot starting ({})", hotspot_ssid(model)),
        TrayState::HotspotStopping => format!("Hotspot stopping ({})", hotspot_ssid(model)),
        TrayState::HotspotActive => {
            let mut text = format!("Hotspot active ({})", hotspot_ssid(model));
            if model.no_internet {
                text.push_str(" — no internet");
            }
            text
        }
        TrayState::WifiOff => "Wi-Fi disabled".into(),
        TrayState::Disconnected => "Disconnected".into(),
        TrayState::NoInternet { wifi: true } => {
            format!(
                "Connected to {} — no internet",
                model.active_ssid.as_deref().unwrap_or("")
            )
        }
        TrayState::NoInternet { wifi: false } => "Wired connection — no internet".into(),
        TrayState::Wired => "Wired connection".into(),
        TrayState::WifiStrength(_) => match model.active_ssid.as_deref() {
            Some(ssid) => {
                let extra = model
                    .active_strength()
                    .map(|s| format!(" ({s}%)"))
                    .unwrap_or_default();
                format!("Connected to {ssid}{extra}")
            }
            None => "Wired connection".into(),
        },
    }
}
impl ksni::Tray for RnetTray {
    fn id(&self) -> String {
        "rnetapplet".into()
    }
    fn title(&self) -> String {
        "rnetapplet — Network".into()
    }
    fn category(&self) -> ksni::Category {
        ksni::Category::Hardware
    }
    fn icon_name(&self) -> String {
        icon_for(&self.model)
    }
    fn overlay_icon_name(&self) -> String {
        overlay_icon_for(&self.model)
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            icon_name: self.icon_name(),
            title: "rnetapplet".into(),
            description: tooltip_text(&self.model),
            ..Default::default()
        }
    }
    fn activate(&mut self, x: i32, y: i32) {
        tracing::debug!(x, y, "tray icon activated");
        self.toggle(Some((x, y)));
    }
    fn menu(&self) -> Vec<ksni::menu::MenuItem<Self>> {
        use ksni::menu::*;
        let wifi_on = self.model.wifi_enabled;
        let hotspot_busy = self
            .model
            .hotspot
            .as_ref()
            .is_some_and(|h| h.active || h.pending != 0);
        let rescan_enabled = self.model.nm_online && self.model.wifi_enabled && !hotspot_busy;
        let mut items: Vec<MenuItem<Self>> = vec![
            StandardItem {
                label: "Open".into(),
                icon_name: "network-wireless".into(),
                activate: Box::new(|tray: &mut Self| tray.toggle(None)),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Enable Wi-Fi".into(),
                checked: wifi_on,
                activate: Box::new(move |tray: &mut Self| {
                    let next = !tray.model.wifi_enabled;
                    tray.emit(BackendCmd::SetWifi(next));
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Rescan".into(),
                icon_name: "view-refresh-symbolic".into(),
                enabled: rescan_enabled,
                activate: Box::new(|tray: &mut Self| tray.emit(BackendCmd::Rescan)),
                ..Default::default()
            }
            .into(),
        ];
        match hotspot_menu_state(&self.model) {
            HotspotMenu::CancelStart => items.push(
                StandardItem {
                    label: "Cancel hotspot start".into(),
                    icon_name: "network-wireless-hotspot-symbolic".into(),
                    activate: Box::new(|tray: &mut Self| tray.emit(BackendCmd::StopHotspot)),
                    ..Default::default()
                }
                .into(),
            ),
            HotspotMenu::Stopping => items.push(
                StandardItem {
                    label: "Stopping hotspot…".into(),
                    icon_name: "network-wireless-hotspot-symbolic".into(),
                    enabled: false,
                    activate: Box::new(|_| {}),
                    ..Default::default()
                }
                .into(),
            ),
            HotspotMenu::Stop { enabled, ssid } => items.push(
                StandardItem {
                    label: match &ssid {
                        Some(s) => format!("Stop hotspot {s}"),
                        None => "Stop Hotspot".into(),
                    },
                    icon_name: "network-wireless-hotspot-symbolic".into(),
                    enabled,
                    activate: Box::new(|tray: &mut Self| tray.emit(BackendCmd::StopHotspot)),
                    ..Default::default()
                }
                .into(),
            ),
            HotspotMenu::Start { enabled, ssid } => items.push(
                StandardItem {
                    label: match &ssid {
                        Some(s) => format!("Start hotspot {s}"),
                        None => "Start Hotspot".into(),
                    },
                    icon_name: "network-wireless-hotspot-symbolic".into(),
                    enabled,
                    activate: Box::new(|tray: &mut Self| {
                        let Some(hs) = tray.model.hotspot.clone() else {
                            return;
                        };
                        let Some(psk) = hs.psk.clone() else {
                            return;
                        };
                        if crate::nm_client::hotspot::validate_hotspot(
                            hs.ssid.as_str(),
                            psk.as_str(),
                        )
                        .is_err()
                        {
                            return;
                        }
                        tray.emit(BackendCmd::CreateHotspot {
                            ssid: hs.ssid.clone(),
                            psk,
                        });
                    }),
                    ..Default::default()
                }
                .into(),
            ),
        }
        items.push(MenuItem::Separator);
        items.extend(vec![
            StandardItem {
                label: "Restart applet".into(),
                icon_name: "system-restart-symbolic".into(),
                activate: Box::new(|tray: &mut Self| tray.emit(BackendCmd::RestartApplet)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|tray: &mut Self| tray.emit(BackendCmd::Quit)),
                ..Default::default()
            }
            .into(),
        ]);
        items
    }
}
const TRAY_RETRY_INITIAL: Duration = Duration::from_secs(2);
const TRAY_RETRY_MAX: Duration = Duration::from_secs(30);
const TRAY_UPDATE_TIMEOUT: Duration = Duration::from_secs(3);
const TRAY_SPAWN_TIMEOUT: Duration = Duration::from_secs(15);
const TRAY_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
const TRAY_RESTART_PAUSE: Duration = Duration::from_secs(2);

pub struct TrayService {
    tx: mpsc::Sender<Arc<Model>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl TrayService {
    pub fn start(
        initial: Arc<Model>,
        event_tx: async_channel::Sender<BackendCmd>,
        toggle_tx: async_channel::Sender<Option<(i32, i32)>>,
    ) -> Self {
        let (tx, mut rx) = mpsc::channel(1);
        let _ = tx.try_send(initial);
        let thread = std::thread::Builder::new()
            .name("rnetapplet-tray".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        tracing::error!("could not build tray runtime: {e:#}");
                        return;
                    }
                };
                loop {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        rt.block_on(run_tray(&mut rx, &event_tx, &toggle_tx))
                    }));
                    match outcome {
                        Ok(()) => return,
                        Err(_) => {
                            tracing::error!("tray task failed; restarting the tray integration");
                            std::thread::sleep(TRAY_RESTART_PAUSE);
                        }
                    }
                }
            })
            .map_err(|e| tracing::warn!("could not spawn tray thread: {e}"))
            .ok();
        Self { tx, thread }
    }
    pub fn clone_sender(&self) -> mpsc::Sender<Arc<Model>> {
        self.tx.clone()
    }
    pub fn stop(mut self) {
        drop(self.tx);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

async fn shutdown_handle(handle: ksni::Handle<RnetTray>) {
    if tokio::time::timeout(TRAY_SHUTDOWN_TIMEOUT, handle.shutdown())
        .await
        .is_err()
    {
        tracing::warn!("tray shutdown stalled; abandoning the stale registration");
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while !handle.is_closed() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn backoff_once(
    rx: &mut mpsc::Receiver<Arc<Model>>,
    latest: &mut Option<Arc<Model>>,
    backoff: &mut Duration,
) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(*backoff) => {}
        m = rx.recv() => match m {
            Some(m) => *latest = Some(m),
            None => return false,
        },
    }
    *backoff = (*backoff * 2).min(TRAY_RETRY_MAX);
    true
}

async fn run_tray(
    rx: &mut mpsc::Receiver<Arc<Model>>,
    event_tx: &async_channel::Sender<BackendCmd>,
    toggle_tx: &async_channel::Sender<Option<(i32, i32)>>,
) {
    let mut latest: Option<Arc<Model>> = None;
    let mut backoff = TRAY_RETRY_INITIAL;
    loop {
        if latest.is_none() {
            match rx.recv().await {
                Some(m) => latest = Some(m),
                None => return,
            }
            continue;
        }
        let spawned = tokio::time::timeout(
            TRAY_SPAWN_TIMEOUT,
            spawn(
                latest.as_ref().unwrap().clone(),
                event_tx.clone(),
                toggle_tx.clone(),
            ),
        )
        .await;
        let handle = match spawned {
            Ok(Ok(handle)) => handle,
            Ok(Err(e)) => {
                tracing::warn!("SNI tray host not available ({e:#}); retrying in {backoff:?}");
                if !backoff_once(rx, &mut latest, &mut backoff).await {
                    return;
                }
                continue;
            }
            Err(_) => {
                tracing::warn!(
                    "tray registration timed out after {TRAY_SPAWN_TIMEOUT:?}; retrying"
                );
                if !backoff_once(rx, &mut latest, &mut backoff).await {
                    return;
                }
                continue;
            }
        };
        tracing::info!("tray registered as org.kde.StatusNotifierItem (id=rnetapplet)");
        backoff = TRAY_RETRY_INITIAL;
        let mut healthy = true;
        while healthy {
            loop {
                match rx.recv().await {
                    None => {
                        shutdown_handle(handle).await;
                        return;
                    }
                    Some(m) => latest = Some(m),
                }
                if rx.try_recv().is_err() {
                    break;
                }
            }
            let model = latest.as_ref().unwrap().clone();
            match tokio::time::timeout(
                TRAY_UPDATE_TIMEOUT,
                handle.update(|tray| tray.model = model),
            )
            .await
            {
                Ok(Some(_)) => {}
                Ok(None) => {
                    tracing::warn!("tray item detached from host; re-registering");
                    healthy = false;
                }
                Err(_) => {
                    tracing::warn!("tray update timed out; re-registering item");
                    healthy = false;
                }
            }
        }
        shutdown_handle(handle).await;
    }
}

async fn spawn(
    initial: Arc<Model>,
    event_tx: async_channel::Sender<BackendCmd>,
    toggle_tx: async_channel::Sender<Option<(i32, i32)>>,
) -> anyhow::Result<ksni::Handle<RnetTray>> {
    let tray = RnetTray::new(initial, event_tx, toggle_tx);
    Ok(tray.spawn().await?)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::nm_client::aps::{Bands, Security};
    use crate::state::{Ap, Model, Ssid};
    fn model_with(strength: u8, active: Option<&str>) -> Model {
        Model {
            aps: Arc::from(vec![Ap {
                priority: 0,
                ssid: "Home".into(),
                strength,
                security: Security::Wpa,
                freq_mhz: None,
                bands: Bands::NONE,
                known: false,
                saved: true,
            }]),
            active_ssid: active.map(Ssid::from),
            ..Model::empty()
        }
    }
    #[test]
    fn icon_steps() {
        assert_eq!(
            icon_for(&model_with(0, Some("Home"))),
            "network-wireless-signal-none-symbolic"
        );
        assert_eq!(
            icon_for(&model_with(20, Some("Home"))),
            "network-wireless-signal-weak-symbolic"
        );
        assert_eq!(
            icon_for(&model_with(50, Some("Home"))),
            "network-wireless-signal-ok-symbolic"
        );
        assert_eq!(
            icon_for(&model_with(70, Some("Home"))),
            "network-wireless-signal-good-symbolic"
        );
        assert_eq!(
            icon_for(&model_with(95, Some("Home"))),
            "network-wireless-signal-excellent-symbolic"
        );
    }
    #[test]
    fn icon_special_states() {
        assert_eq!(
            icon_for(&model_with(80, None)),
            "network-wireless-offline-symbolic"
        );
        let mut m = model_with(80, Some("Home"));
        m.wifi_enabled = false;
        assert_eq!(icon_for(&m), "network-wireless-disabled-symbolic");
        m.networking_enabled = false;
        assert_eq!(icon_for(&m), "airplane-mode-symbolic");
    }
    #[test]
    fn icon_no_network_manager() {
        let mut m = model_with(80, Some("Home"));
        m.nm_online = false;
        assert_eq!(icon_for(&m), "network-offline-symbolic");
        assert_eq!(tooltip_text(&m), "NetworkManager unavailable");
    }
    #[test]
    fn icon_hotspot() {
        let mut m = model_with(80, None);
        m.hotspot = Some(crate::state::HotspotInfo {
            secured: true,
            ssid: "Phone".into(),
            psk: None,
            active: true,
            shared_radio: false,
            pending: 0,
        });
        assert_eq!(icon_for(&m), "network-wireless-hotspot-symbolic");
        assert_eq!(tooltip_text(&m), "Hotspot active (Phone)");
    }

    #[test]
    fn hotspot_pending_states() {
        let mut m = model_with(80, None);
        m.hotspot = Some(crate::state::HotspotInfo {
            secured: true,
            ssid: "Phone".into(),
            psk: None,
            active: false,
            shared_radio: false,
            pending: 1,
        });
        assert_eq!(classify(&m), TrayState::HotspotStarting);
        assert_eq!(tooltip_text(&m), "Hotspot starting (Phone)");
        assert_eq!(hotspot_menu_state(&m), HotspotMenu::CancelStart);
        m.hotspot.as_mut().unwrap().pending = 2;
        m.hotspot.as_mut().unwrap().active = true;
        assert_eq!(classify(&m), TrayState::HotspotStopping);
        assert_eq!(hotspot_menu_state(&m), HotspotMenu::Stopping);
    }

    #[test]
    fn hotspot_menu_gating() {
        let mut m = model_with(80, None);
        assert_eq!(
            hotspot_menu_state(&m),
            HotspotMenu::Start {
                enabled: false,
                ssid: None
            }
        );
        m.hotspot = Some(crate::state::HotspotInfo {
            secured: true,
            ssid: "Phone".into(),
            psk: Some(crate::state::Secret::from("password123")),
            active: false,
            shared_radio: false,
            pending: 0,
        });
        assert_eq!(
            hotspot_menu_state(&m),
            HotspotMenu::Start {
                enabled: true,
                ssid: Some("Phone".to_string())
            }
        );
        m.wifi_enabled = false;
        assert!(matches!(
            hotspot_menu_state(&m),
            HotspotMenu::Start { enabled: false, .. }
        ));
        m.wifi_enabled = true;
        m.hotspot.as_mut().unwrap().psk = Some(crate::state::Secret::from("short"));
        assert!(matches!(
            hotspot_menu_state(&m),
            HotspotMenu::Start { enabled: false, .. }
        ));
        m.hotspot.as_mut().unwrap().psk = Some(crate::state::Secret::from("password123"));
        m.hotspot.as_mut().unwrap().active = true;
        assert_eq!(
            hotspot_menu_state(&m),
            HotspotMenu::Stop {
                enabled: true,
                ssid: Some("Phone".to_string())
            }
        );
        m.nm_online = false;
        assert!(matches!(
            hotspot_menu_state(&m),
            HotspotMenu::Stop { enabled: false, .. }
        ));
    }

    #[test]
    fn wired_primary_without_wired_info_agrees() {
        let mut m = model_with(80, None);
        m.primary_wired = true;
        assert_eq!(icon_for(&m), "network-wired-symbolic");
        assert_eq!(tooltip_text(&m), "Wired connection");
        m.wifi_enabled = false;
        assert_eq!(icon_for(&m), "network-wired-symbolic");
        assert_eq!(tooltip_text(&m), "Wired connection");
    }
    #[test]
    fn icon_wired() {
        let mut m = model_with(80, None);
        m.primary_wired = true;
        m.wired = Some(crate::state::WiredInfo {
            id: "Wired connection 1".into(),
            iface: "enp3s0".into(),
            ipv4: Some("192.168.1.10".into()),
            speed_mbps: Some(1000),
        });
        assert_eq!(icon_for(&m), "network-wired-symbolic");
        assert_eq!(tooltip_text(&m), "Wired connection");
        assert_eq!(
            icon_for(&model_with(80, None)),
            "network-wireless-offline-symbolic"
        );
    }
    #[test]
    fn icon_wired_wins_over_wifi_when_primary() {
        let mut m = model_with(80, Some("Home"));
        m.primary_wired = true;
        m.wired = Some(crate::state::WiredInfo {
            id: "Wired connection 1".into(),
            iface: "enp3s0".into(),
            ipv4: None,
            speed_mbps: None,
        });
        assert_eq!(icon_for(&m), "network-wired-symbolic");
        m.primary_wired = false;
        assert_eq!(icon_for(&m), "network-wireless-signal-good-symbolic");
    }
    #[test]
    fn icon_no_internet() {
        let mut m = model_with(80, Some("Home"));
        m.no_internet = true;
        assert_eq!(icon_for(&m), "network-wireless-no-route-symbolic");
        assert_eq!(tooltip_text(&m), "Connected to Home — no internet");
        m.active_ssid = None;
        m.wired = Some(crate::state::WiredInfo {
            id: "Wired connection 1".into(),
            iface: "enp3s0".into(),
            ipv4: None,
            speed_mbps: None,
        });
        assert_eq!(icon_for(&m), "network-wired-no-route-symbolic");
        assert_eq!(tooltip_text(&m), "Wired connection — no internet");
    }
    #[test]
    fn icon_names_are_all_known() {
        const KNOWN: &[&str] = &[
            "network-offline-symbolic",
            "airplane-mode-symbolic",
            "network-wireless-hotspot-symbolic",
            "network-wireless-disabled-symbolic",
            "network-wireless-offline-symbolic",
            "network-wireless-no-route-symbolic",
            "network-wired-no-route-symbolic",
            "network-wired-symbolic",
            "network-wireless-signal-none-symbolic",
            "network-wireless-signal-weak-symbolic",
            "network-wireless-signal-ok-symbolic",
            "network-wireless-signal-good-symbolic",
            "network-wireless-signal-excellent-symbolic",
        ];
        let mut models = vec![
            model_with(0, Some("Home")),
            model_with(20, Some("Home")),
            model_with(50, Some("Home")),
            model_with(70, Some("Home")),
            model_with(95, Some("Home")),
            model_with(80, None),
        ];
        let mut off = model_with(80, Some("Home"));
        off.nm_online = false;
        models.push(off);
        let mut air = model_with(80, Some("Home"));
        air.networking_enabled = false;
        models.push(air);
        let mut hs = model_with(80, None);
        hs.hotspot = Some(crate::state::HotspotInfo {
            secured: true,
            ssid: "Phone".into(),
            psk: None,
            active: true,
            shared_radio: false,
            pending: 0,
        });
        models.push(hs);
        let mut noinet = model_with(80, Some("Home"));
        noinet.no_internet = true;
        models.push(noinet);
        for m in &models {
            let icon = icon_for(m);
            assert!(KNOWN.contains(&icon.as_str()), "unknown icon {icon}");
        }
    }
}
