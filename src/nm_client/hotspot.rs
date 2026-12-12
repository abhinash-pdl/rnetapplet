use std::collections::HashMap;

use anyhow::{Context, Result};
use zbus::zvariant::Value;

use super::NmClient;
use super::uncached_proxy;

pub const HOTSPOT_SSID: &str = "RnetHotspot";

pub const HOTSPOT_CONN_ID: &str = "rnet-hotspot";

pub fn validate_hotspot(ssid: &str, psk: &str) -> Result<(), String> {
    let ssid = ssid.trim();
    if ssid.is_empty() {
        return Err("Enter a hotspot name".into());
    }
    if ssid.len() > 32 {
        return Err("Hotspot name is too long (32-byte limit)".into());
    }
    if ssid.chars().any(|c| c.is_control()) {
        return Err("Hotspot name contains control characters".into());
    }
    if !psk.is_ascii() {
        return Err("Password must use ASCII characters".into());
    }
    if psk.chars().any(|c| c.is_control()) {
        return Err("Password contains control characters".into());
    }
    if psk.len() < 8 {
        return Err("Password needs at least 8 characters".into());
    }
    if psk.len() > 63 {
        return Err("Password must be 63 characters or fewer".into());
    }
    Ok(())
}

pub fn random_psk() -> std::io::Result<String> {
    const ALPH: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    const _: () = assert!(ALPH.len() <= 248);
    const DRAW: usize = 248 - 248 % ALPH.len();
    use std::io::Read;
    let mut source = std::fs::File::open("/dev/urandom")?;
    let mut out = String::with_capacity(12);
    let mut buf = [0u8; 64];
    while out.len() < 12 {
        source.read_exact(&mut buf)?;
        for b in buf {
            if (b as usize) < DRAW {
                out.push(ALPH[(b % ALPH.len() as u8) as usize] as char);
                if out.len() == 12 {
                    break;
                }
            }
        }
    }
    Ok(out)
}

fn hotspot_profile<'a>(
    ssid: &'a str,
    psk: &'a str,
) -> HashMap<&'a str, HashMap<&'a str, Value<'a>>> {
    let mut outer: HashMap<&str, HashMap<&str, Value>> = HashMap::new();

    let mut connection = HashMap::new();
    connection.insert("id", Value::new(HOTSPOT_CONN_ID));
    connection.insert("type", Value::new("802-11-wireless"));
    connection.insert("autoconnect", Value::new(false));
    outer.insert("connection", connection);

    let mut wireless = HashMap::new();
    wireless.insert("ssid", Value::new(ssid.as_bytes()));
    wireless.insert("mode", Value::new("ap"));
    wireless.insert("band", Value::new("bg"));
    outer.insert("802-11-wireless", wireless);

    let mut sec = HashMap::new();
    sec.insert("key-mgmt", Value::new("wpa-psk"));
    sec.insert("proto", Value::new(vec!["rsn"]));
    sec.insert("pairwise", Value::new(vec!["ccmp"]));
    sec.insert("group", Value::new(vec!["ccmp"]));
    sec.insert("psk", Value::new(psk));
    outer.insert("802-11-wireless-security", sec);

    let mut ipv4 = HashMap::new();
    ipv4.insert("method", Value::new("shared"));
    outer.insert("ipv4", ipv4);

    let mut ipv6 = HashMap::new();
    ipv6.insert("method", Value::new("ignore"));
    outer.insert("ipv6", ipv6);

    outer
}

#[derive(Clone)]
pub struct HotspotPrev {
    pub profile: zbus::zvariant::OwnedObjectPath,
    pub ssid: String,
}

#[derive(Clone)]
pub struct HotspotStart {
    pub ssid: String,
    pub psk: crate::state::Secret,
    pub shared_radio: bool,
    pub prev: Option<HotspotPrev>,
}

fn normalize_hotspot_settings(
    map: &mut super::profiles::SettingsMap,
    ssid: &str,
    psk: &str,
) -> Result<()> {
    fn enc(v: Value<'static>) -> Result<zbus::zvariant::OwnedValue> {
        zbus::zvariant::OwnedValue::try_from(v).context("could not encode hotspot profile value")
    }
    let connection = map.entry("connection".to_string()).or_default();
    connection.insert("id".to_string(), enc(Value::new(HOTSPOT_CONN_ID))?);
    connection.insert("autoconnect".to_string(), enc(Value::new(false))?);
    let wireless = map.entry("802-11-wireless".to_string()).or_default();
    wireless.remove("ap-interface-name");
    wireless.remove("channel");
    wireless.remove("bssid");
    wireless.insert(
        "ssid".to_string(),
        zbus::zvariant::OwnedValue::try_from(Value::new(ssid.as_bytes()))
            .context("could not encode the hotspot name")?,
    );
    wireless.insert("mode".to_string(), enc(Value::new("ap"))?);
    wireless.insert("band".to_string(), enc(Value::new("bg"))?);
    let sec = map
        .entry("802-11-wireless-security".to_string())
        .or_default();
    sec.clear();
    sec.insert("key-mgmt".to_string(), enc(Value::new("wpa-psk"))?);
    sec.insert("proto".to_string(), enc(Value::new(vec!["rsn"]))?);
    sec.insert("pairwise".to_string(), enc(Value::new(vec!["ccmp"]))?);
    sec.insert("group".to_string(), enc(Value::new(vec!["ccmp"]))?);
    sec.insert(
        "psk".to_string(),
        zbus::zvariant::OwnedValue::try_from(Value::new(psk))
            .context("could not encode the hotspot password")?,
    );
    let ipv4 = map.entry("ipv4".to_string()).or_default();
    ipv4.insert("method".to_string(), enc(Value::new("shared"))?);
    let ipv6 = map.entry("ipv6".to_string()).or_default();
    ipv6.insert("method".to_string(), enc(Value::new("ignore"))?);
    Ok(())
}

impl NmClient {
    pub async fn hotspot_profile_path(&self) -> Result<Option<zbus::zvariant::OwnedObjectPath>> {
        super::profiles::hotspot_profile_path(self.system_conn()).await
    }

    pub async fn saved_hotspot_config(&self) -> Result<Option<(String, Option<String>)>> {
        let Some(path) = self.hotspot_profile_path().await? else {
            return Ok(None);
        };
        let map = super::get_settings(self.system_conn(), &path)
            .await
            .ok_or_else(|| anyhow::anyhow!("could not read hotspot profile"))?;
        let ssid = super::profiles::wireless_ssid(&map);
        let psk = self.hotspot_secret(&path).await;
        Ok(ssid.map(|s| (s, psk)))
    }

    async fn hotspot_secret(&self, profile: &zbus::zvariant::OwnedObjectPath) -> Option<String> {
        use rusty_network_manager::SettingsConnectionProxy;
        let proxy =
            super::uncached_proxy!(SettingsConnectionProxy, self.system_conn(), profile.clone())?;
        let secrets = proxy.get_secrets("802-11-wireless-security").await.ok()?;
        secrets
            .get("802-11-wireless-security")
            .and_then(|sec| sec.get("psk"))
            .and_then(|v| match &**v {
                zbus::zvariant::Value::Str(s) => Some(s.to_string()),
                _ => None,
            })
    }

    async fn update_hotspot_profile(
        &self,
        path: &zbus::zvariant::OwnedObjectPath,
        ssid: &str,
        psk: &str,
    ) -> Result<()> {
        let Some(proxy) = super::uncached_proxy!(
            rusty_network_manager::SettingsConnectionProxy,
            self.system_conn(),
            path.clone()
        ) else {
            anyhow::bail!("could not open the hotspot profile");
        };
        let mut map = super::get_settings(self.system_conn(), path)
            .await
            .context("could not read the hotspot profile")?;
        if !map.contains_key("connection") {
            anyhow::bail!("hotspot profile has no connection group; refusing to rewrite it");
        }
        normalize_hotspot_settings(&mut map, ssid, psk)?;
        let mut full: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
        for (group, values) in &map {
            let mut row: HashMap<&str, Value> = HashMap::new();
            for (key, value) in values {
                row.insert(
                    key.as_str(),
                    Value::try_from(value).context("could not re-encode the hotspot profile")?,
                );
            }
            full.insert(group.as_str(), row);
        }
        proxy.update(full).await?;
        tracing::info!(%path, "hotspot profile updated in place");
        Ok(())
    }
    async fn launch_hotspot(
        &self,
        ssid: &str,
        psk: &str,
        wifi: &zbus::zvariant::OwnedObjectPath,
        root: &zbus::zvariant::OwnedObjectPath,
        window: std::time::Duration,
    ) -> Result<()> {
        match self.hotspot_profile_path().await {
            Ok(Some(path)) => {
                self.update_hotspot_profile(&path, ssid, psk).await?;
                let active = self.nm.activate_connection(&path, wifi, root).await?;
                tracing::info!(ssid, %path, %active, "hotspot profile reactivated");
                if self
                    .poll_active_state(&active, &crate::state::Ssid::from(ssid), window)
                    .await
                {
                    Ok(())
                } else {
                    if let Err(e) = self.nm.deactivate_connection(&active).await {
                        tracing::warn!(%active, error = %e, "could not deactivate failed hotspot activation");
                    }
                    anyhow::bail!(
                        "hotspot did not come up; check AP support and whether dnsmasq is installed"
                    );
                }
            }
            Err(e) => Err(e.context("could not look up the saved hotspot profile")),
            Ok(None) => {
                let profile = hotspot_profile(ssid, psk);
                let (conn, active) = self
                    .nm
                    .add_and_activate_connection(profile, wifi, root)
                    .await?;
                tracing::info!(ssid, %conn, %active, "hotspot activation started");
                if self
                    .poll_active_state(&active, &crate::state::Ssid::from(ssid), window)
                    .await
                {
                    super::profiles::delete_all_hotspot_profiles_except(self.system_conn(), &conn)
                        .await;
                    Ok(())
                } else {
                    if let Err(e) = self.delete_profile(&conn).await {
                        tracing::warn!(%conn, error = %e, "could not delete failed hotspot profile");
                    }
                    anyhow::bail!(
                        "hotspot did not come up; check AP support and whether dnsmasq is installed"
                    );
                }
            }
        }
    }

    fn pick_hotspot_device(
        devices: &[zbus::zvariant::OwnedObjectPath],
        station_devices: &[zbus::zvariant::OwnedObjectPath],
    ) -> Option<(zbus::zvariant::OwnedObjectPath, bool)> {
        if let Some(free) = devices.iter().find(|d| !station_devices.contains(d)) {
            return Some((free.clone(), false));
        }
        let sta = station_devices.iter().find(|d| devices.contains(d))?;
        Some((sta.clone(), true))
    }

    async fn hotspot_device_choice(&self) -> Result<(zbus::zvariant::OwnedObjectPath, bool)> {
        use rusty_network_manager::ActiveProxy;
        const WIFI_CAP_AP: u32 = 0x40;
        let device_paths = match self.nm.get_devices().await {
            Ok(paths) => paths,
            Err(e) => {
                tracing::warn!(error = %e, "could not list devices for hotspot");
                Vec::new()
            }
        };
        let mut devices = Vec::new();
        for path in device_paths {
            let Some(dev) = super::uncached_proxy!(
                rusty_network_manager::DeviceProxy,
                self.system_conn(),
                path.clone()
            ) else {
                continue;
            };
            if dev.device_type().await.unwrap_or(0) == super::NM_DEVICE_TYPE_WIFI {
                devices.push(path);
            }
        }
        if devices.is_empty() {
            anyhow::bail!("No Wi-Fi adapter found");
        }
        let mut station_devices: Vec<zbus::zvariant::OwnedObjectPath> = Vec::new();
        for path in self.nm.active_connections().await.unwrap_or_default() {
            let Some(active) = super::uncached_proxy!(ActiveProxy, self.system_conn(), path) else {
                continue;
            };
            if active.type_().await.as_deref() != Ok("802-11-wireless") {
                continue;
            }
            if active.state().await.unwrap_or(0) != 2 {
                continue;
            }
            let Ok(profile) = active.connection().await else {
                continue;
            };
            let Some(map) = super::get_settings(self.system_conn(), &profile).await else {
                continue;
            };
            if map
                .get("802-11-wireless")
                .and_then(|w| w.get("mode"))
                .map(|v| matches!(&**v, Value::Str(s) if s.as_str() == "ap"))
                .unwrap_or(false)
            {
                continue;
            }
            if let Ok(devs) = active.devices().await
                && let Some(dev) = devs.into_iter().find(|d| devices.contains(d))
                && !station_devices.contains(&dev)
            {
                station_devices.push(dev);
            }
        }
        let mut ap_capable: Vec<zbus::zvariant::OwnedObjectPath> = Vec::new();
        for dev_path in &devices {
            let Some(w) = super::uncached_proxy!(
                rusty_network_manager::WirelessProxy,
                self.system_conn(),
                dev_path.clone()
            ) else {
                continue;
            };
            match w.wireless_capabilities().await {
                Ok(caps) if caps & WIFI_CAP_AP != 0 => ap_capable.push(dev_path.clone()),
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(%dev_path, error = %e, "could not read wireless capabilities");
                }
            }
        }
        let pool = if ap_capable.is_empty() {
            &devices
        } else {
            &ap_capable
        };
        Self::pick_hotspot_device(pool, &station_devices).context("No Wi-Fi adapter found")
    }

    pub async fn create_hotspot_with(&self, ssid: &str, psk: &str) -> Result<HotspotStart> {
        const WIFI_CAP_AP: u32 = 0x40;
        const HOTSPOT_LAND_SECS: u64 = 20;
        let ssid = ssid.trim().to_string();
        validate_hotspot(&ssid, psk).map_err(|e| anyhow::anyhow!(e))?;
        match self.nm.wireless_enabled().await {
            Ok(true) => {}
            Ok(false) => anyhow::bail!("Wi-Fi is turned off"),
            Err(e) => {
                tracing::warn!(error = %e, "could not read Wi-Fi radio state");
                anyhow::bail!("could not read Wi-Fi state; try again");
            }
        }
        let (wifi, shared_radio) = self.hotspot_device_choice().await?;
        let mut ap_supported = false;
        if let Some(w) = super::uncached_proxy!(
            rusty_network_manager::WirelessProxy,
            self.system_conn(),
            wifi.clone()
        ) {
            match w.wireless_capabilities().await {
                Ok(caps) => ap_supported = caps & WIFI_CAP_AP != 0,
                Err(e) => {
                    tracing::warn!(%wifi, error = %e, "could not read wireless capabilities");
                }
            }
        }
        if !ap_supported {
            anyhow::bail!("this Wi-Fi adapter cannot host a hotspot");
        }
        let prev = if shared_radio {
            self.active_wifi_snapshot()
                .await
                .map(|(profile, ssid, _device)| HotspotPrev { profile, ssid })
        } else {
            None
        };
        let root = super::connect::root_path()?;
        let window = std::time::Duration::from_secs(HOTSPOT_LAND_SECS);
        self.launch_hotspot(&ssid, psk, &wifi, &root, window)
            .await?;
        Ok(HotspotStart {
            ssid,
            psk: crate::state::Secret::from(psk),
            shared_radio,
            prev,
        })
    }

    pub async fn hotspot_is_up(&self) -> bool {
        super::active_hotspot_profile(self.system_conn())
            .await
            .ok()
            .flatten()
            .is_some()
    }

    pub async fn describe_wifi_actives(&self) -> Vec<String> {
        match tokio::time::timeout(
            std::time::Duration::from_secs(2),
            self.describe_wifi_actives_inner(),
        )
        .await
        {
            Ok(v) => v,
            Err(_) => vec!["describe-timeout".to_string()],
        }
    }

    async fn describe_wifi_actives_inner(&self) -> Vec<String> {
        use zbus::fdo::PropertiesProxy;
        let mut out = Vec::new();
        let Ok(nm) = rusty_network_manager::NetworkManagerProxy::new(self.system_conn()).await
        else {
            return vec!["nm-proxy-failed".to_string()];
        };
        let actives = nm.active_connections().await.unwrap_or_default();
        out.push(format!("n_actives={}", actives.len()));
        let iface = match zbus::names::InterfaceName::try_from(
            "org.freedesktop.NetworkManager.Connection.Active",
        ) {
            Ok(iface) => iface,
            Err(_) => return vec!["bad-interface-name".to_string()],
        };
        for path in actives {
            let entry = async {
                let proxy = PropertiesProxy::builder(self.system_conn())
                    .destination("org.freedesktop.NetworkManager")
                    .ok()?
                    .path(path.clone())
                    .ok()?
                    .cache_properties(zbus::proxy::CacheProperties::No)
                    .build()
                    .await
                    .ok()?;
                let all = proxy.get_all(iface.clone()).await.ok()?;
                let str_of = |k: &str| -> String {
                    all.get(k)
                        .and_then(|v| match &**v {
                            zbus::zvariant::Value::Str(s) => Some(s.to_string()),
                            _ => None,
                        })
                        .unwrap_or_else(|| "?".to_string())
                };
                let state = all
                    .get("State")
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(999);
                Some(format!("{}:{}:{}", str_of("Id"), str_of("Type"), state))
            }
            .await
            .unwrap_or_else(|| "unreadable".to_string());
            out.push(entry);
        }
        out
    }

    pub async fn wait_for_wifi_device(
        &self,
        timeout: std::time::Duration,
    ) -> Result<zbus::zvariant::OwnedObjectPath> {
        let start = std::time::Instant::now();
        let mut logged = false;
        loop {
            match self.wifi_device_path().await {
                Ok(Some(path)) => return Ok(path),
                Ok(None) => {}
                Err(e) => {
                    if !logged {
                        tracing::warn!(error = %e, "waiting for Wi-Fi device");
                        logged = true;
                    }
                }
            }
            let elapsed = start.elapsed();
            if elapsed >= timeout {
                anyhow::bail!("Wi-Fi adapter not found");
            }
            let remaining = timeout - elapsed;
            tokio::time::sleep(remaining.min(std::time::Duration::from_secs(1))).await;
        }
    }

    pub async fn reactivate_hotspot_prev(&self, prev: &HotspotPrev) -> Result<()> {
        let device = match self.wifi_device_path().await.ok().flatten() {
            Some(device) => device,
            None => {
                tracing::info!(
                    "wifi device gone; waiting for it to return before restoring station"
                );
                self.wait_for_wifi_device(std::time::Duration::from_secs(20))
                    .await?
            }
        };
        let Some(map) = super::get_settings(self.system_conn(), &prev.profile).await else {
            anyhow::bail!("previous station profile no longer exists");
        };
        if super::profiles::wireless_ssid(&map).as_deref() != Some(prev.ssid.as_str()) {
            anyhow::bail!("previous station profile changed; not reactivating it");
        }
        let root = super::connect::root_path()?;
        self.nm
            .activate_connection(&prev.profile, &device, &root)
            .await?;
        tracing::info!(ssid = %prev.ssid, "station connection reactivated after hotspot");
        Ok(())
    }

    pub async fn create_hotspot(&self) -> Result<HotspotStart> {
        let saved = self
            .saved_hotspot_config()
            .await
            .context("could not read the saved hotspot profile")?;
        match saved {
            Some((ssid, Some(psk))) => {
                if let Err(e) = validate_hotspot(&ssid, &psk) {
                    tracing::warn!(ssid, error = %e, "saved hotspot credentials invalid; starting fresh");
                    let psk = random_psk()?;
                    return self.create_hotspot_with(HOTSPOT_SSID, &psk).await;
                }
                self.create_hotspot_with(&ssid, &psk).await
            }
            Some((ssid, None)) => {
                tracing::warn!(
                    ssid,
                    "saved hotspot password unreadable; refusing to overwrite it"
                );
                anyhow::bail!(
                    "saved hotspot password is unreadable; open the hotspot editor to set a new one"
                )
            }
            None => {
                let psk = random_psk()?;
                self.create_hotspot_with(HOTSPOT_SSID, &psk).await
            }
        }
    }

    fn stop_matches(is_ap_mode: bool, id: &str, is_our_profile: bool) -> bool {
        is_ap_mode || (id == HOTSPOT_CONN_ID && is_our_profile)
    }

    pub async fn stop_hotspot(&self) -> Result<()> {
        use rusty_network_manager::ActiveProxy;
        let our_path = self.hotspot_profile_path().await.ok().flatten();
        let mut stopped = 0u32;
        let mut matched = 0u32;
        for path in self.nm.active_connections().await.unwrap_or_default() {
            let Some(active) = uncached_proxy!(ActiveProxy, self.system_conn(), path.clone())
            else {
                continue;
            };
            if active.type_().await.as_deref() != Ok("802-11-wireless") {
                continue;
            }
            let id = active.id().await.unwrap_or_default();
            let conn_path = active.connection().await.ok();
            let is_ours = our_path.is_some() && conn_path.as_ref() == our_path.as_ref();
            let is_ap = super::active_conn_is_hotspot(self.system_conn(), &path).await;
            if !Self::stop_matches(is_ap, &id, is_ours) {
                continue;
            }
            matched += 1;
            match self.nm.deactivate_connection(&path).await {
                Ok(()) => {
                    tracing::info!(%path, "hotspot deactivated");
                    stopped += 1;
                }
                Err(e) => {
                    tracing::warn!(%path, error = %e, "could not deactivate hotspot");
                }
            }
        }
        if stopped > 0 {
            Ok(())
        } else if matched > 0 {
            anyhow::bail!("hotspot is active but could not be stopped")
        } else {
            anyhow::bail!("no active hotspot to stop")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psk_charset_and_len() {
        let p = random_psk().unwrap();
        assert_eq!(p.len(), 12);
        assert!(
            p.bytes()
                .all(|b| b"abcdefghjkmnpqrstuvwxyz23456789".contains(&b))
        );
    }

    #[test]
    fn hotspot_validation() {
        assert!(validate_hotspot("MyHotspot", "12345678").is_ok());
        assert!(validate_hotspot("", "12345678").is_err());
        assert!(validate_hotspot("   ", "12345678").is_err());
        assert!(validate_hotspot("H", "short").is_err());
        assert!(validate_hotspot("H", "longenough123").is_ok());
    }

    #[test]
    fn hotspot_validation_boundaries() {
        let ok32 = "é".repeat(16);
        let long34 = "é".repeat(17);
        assert!(validate_hotspot(&ok32, "12345678").is_ok());
        assert!(validate_hotspot(&long34, "12345678").is_err());
        assert!(validate_hotspot("H", &"a".repeat(7)).is_err());
        assert!(validate_hotspot("H", &"a".repeat(8)).is_ok());
        assert!(validate_hotspot("H", &"a".repeat(63)).is_ok());
        assert!(validate_hotspot("H", &"a".repeat(64)).is_err());
        assert!(validate_hotspot("H", "pässwörd123").is_err());
    }

    #[test]
    fn hotspot_validation_rejects_control_chars() {
        assert!(validate_hotspot("a\0b", "12345678").is_err());
        assert!(validate_hotspot("a\nb", "12345678").is_err());
        assert!(validate_hotspot("a\tb", "12345678").is_err());
        assert!(validate_hotspot("Home", "\tpass1234").is_err());
        assert!(validate_hotspot("Home", "pass\n1234").is_err());
    }

    #[test]
    fn random_psk_passes_validation() {
        for _ in 0..16 {
            let p = random_psk().unwrap();
            assert!(validate_hotspot("RnetHotspot", &p).is_ok());
        }
    }

    fn dev(n: u32) -> zbus::zvariant::OwnedObjectPath {
        zbus::zvariant::OwnedObjectPath::try_from(format!(
            "/org/freedesktop/NetworkManager/Devices/{n}"
        ))
        .unwrap()
    }

    #[test]
    fn pick_device_prefers_free_over_second_station() {
        let devices = vec![dev(1), dev(2), dev(3)];
        assert_eq!(
            NmClient::pick_hotspot_device(&devices, &[dev(1), dev(2)]),
            Some((dev(3), false))
        );
        assert_eq!(
            NmClient::pick_hotspot_device(&devices, &[dev(1)]),
            Some((dev(2), false))
        );
        assert_eq!(
            NmClient::pick_hotspot_device(&devices, &[dev(1), dev(2), dev(3)]),
            Some((dev(1), true))
        );
        assert_eq!(
            NmClient::pick_hotspot_device(&devices, &[]),
            Some((dev(1), false))
        );
        assert_eq!(NmClient::pick_hotspot_device(&[], &[]), None);
    }

    #[test]
    fn stop_matches_requires_ap_mode_or_our_profile() {
        assert!(NmClient::stop_matches(true, "anything", false));
        assert!(NmClient::stop_matches(false, HOTSPOT_CONN_ID, true));
        assert!(!NmClient::stop_matches(false, HOTSPOT_CONN_ID, false));
        assert!(!NmClient::stop_matches(false, HOTSPOT_SSID, true));
        assert!(!NmClient::stop_matches(false, "HomeNet", false));
    }

    #[test]
    fn normalize_rewrites_foreign_shaped_profile() {
        use zbus::zvariant::{OwnedValue, Value as ZValue};
        fn v<T: Into<ZValue<'static>>>(t: T) -> OwnedValue {
            OwnedValue::try_from(t.into()).unwrap()
        }
        let mut map: super::super::profiles::SettingsMap = HashMap::from([
            (
                "connection".to_string(),
                HashMap::from([
                    ("id".to_string(), v("Other")),
                    ("autoconnect".to_string(), v(true)),
                    ("uuid".to_string(), v("keep-me")),
                ]),
            ),
            (
                "802-11-wireless".to_string(),
                HashMap::from([
                    ("ssid".to_string(), v(b"Old".to_vec())),
                    ("mode".to_string(), v("ap")),
                    ("band".to_string(), v("a")),
                    ("channel".to_string(), v(36u32)),
                    ("bssid".to_string(), v("AA:BB:CC:DD:EE:FF")),
                ]),
            ),
            (
                "802-11-wireless-security".to_string(),
                HashMap::from([
                    ("key-mgmt".to_string(), v("wpa-psk")),
                    ("wep-key0".to_string(), v("stale")),
                ]),
            ),
            (
                "ipv4".to_string(),
                HashMap::from([("method".to_string(), v("manual"))]),
            ),
        ]);
        normalize_hotspot_settings(&mut map, "RnetHotspot", "secret12345").unwrap();
        assert!(super::super::profiles::is_our_hotspot_profile(&map));
        assert_eq!(
            super::super::profiles::wireless_ssid(&map).as_deref(),
            Some("RnetHotspot")
        );
        let wireless = &map["802-11-wireless"];
        assert!(matches!(&*wireless["band"], ZValue::Str(s) if s.as_str() == "bg"));
        assert!(!wireless.contains_key("channel"));
        assert!(!wireless.contains_key("bssid"));
        let sec = &map["802-11-wireless-security"];
        assert!(!sec.contains_key("wep-key0"));
        assert!(matches!(&*sec["psk"], ZValue::Str(s) if s.as_str() == "secret12345"));
        assert!(matches!(&*map["ipv4"]["method"], ZValue::Str(s) if s.as_str() == "shared"));
        assert!(matches!(&*map["ipv6"]["method"], ZValue::Str(s) if s.as_str() == "ignore"));
        assert!(matches!(&*map["connection"]["uuid"], ZValue::Str(s) if s.as_str() == "keep-me"));
        assert!(matches!(
            &*map["connection"]["autoconnect"],
            ZValue::Bool(false)
        ));
    }

    #[test]
    fn hotspot_profile_shape() {
        let p = hotspot_profile("RnetHotspot", "secret12345");
        assert!(p.contains_key("802-11-wireless-security"));
        assert!(matches!(&p["802-11-wireless"]["mode"], Value::Str(s) if s.as_str() == "ap"));
        assert!(matches!(&p["802-11-wireless"]["band"], Value::Str(s) if s.as_str() == "bg"));
        assert!(matches!(&p["ipv4"]["method"], Value::Str(s) if s.as_str() == "shared"));
        assert!(matches!(&p["ipv6"]["method"], Value::Str(s) if s.as_str() == "ignore"));
        assert!(matches!(
            &p["802-11-wireless-security"]["key-mgmt"],
            Value::Str(s) if s.as_str() == "wpa-psk"
        ));
        assert!(matches!(
            &p["connection"]["autoconnect"],
            Value::Bool(false)
        ));
    }
}
