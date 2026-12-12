use super::NmClient;
pub use super::profile_shape::validate_eap_password;
use super::uncached_proxy;
use crate::secret_agent::{SETTING_802_1X, SETTING_WIRELESS_SECURITY, SecretStore};
use crate::state::{
    MSG_FAILED, MSG_WRONG_ENTERPRISE, MSG_WRONG_PASSWORD, ModelRx, Secret, Ssid, UiEvent,
};
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use zbus::zvariant::{OwnedObjectPath, Value};
pub(crate) fn root_path() -> Result<OwnedObjectPath> {
    OwnedObjectPath::try_from("/").context("static root object path")
}
pub fn validate_psk(psk: &str) -> Result<()> {
    let hex64 = psk.len() == 64 && psk.bytes().all(|b| b.is_ascii_hexdigit());
    if !hex64 && !(8..=63).contains(&psk.len()) {
        anyhow::bail!("password must be 8-63 characters");
    }
    if psk.chars().any(|c| c.is_control()) || psk.trim_start() != psk || psk.trim_end() != psk {
        anyhow::bail!("password cannot contain control characters or leading/trailing spaces");
    }
    Ok(())
}
pub struct ConnectOutcome {
    pub active: OwnedObjectPath,
    pub created: Option<OwnedObjectPath>,
    pub commit: Option<OwnedObjectPath>,
    pub commit_eap: bool,
    pub persist_on_success: bool,
    pub rollback: Option<(OwnedObjectPath, super::profiles::SettingsMap)>,
}
pub struct PrevWifi {
    pub profile: zbus::zvariant::OwnedObjectPath,
    pub ssid: String,
}

async fn active_reason(conn: &zbus::Connection, path: &OwnedObjectPath) -> Option<u32> {
    use zbus::fdo::PropertiesProxy;
    let iface =
        zbus::names::InterfaceName::try_from("org.freedesktop.NetworkManager.Connection.Active")
            .ok()?;
    let proxy = PropertiesProxy::builder(conn)
        .destination("org.freedesktop.NetworkManager")
        .ok()?
        .path(path.clone())
        .ok()?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .ok()?;
    let all = proxy.get_all(iface).await.ok()?;
    all.get("Reason").and_then(|v| u32::try_from(v).ok())
}

fn reason_message(reason: Option<u32>, wrong_password: bool, enterprise: bool) -> Option<String> {
    let wrong = if enterprise {
        MSG_WRONG_ENTERPRISE
    } else {
        MSG_WRONG_PASSWORD
    };
    if wrong_password {
        return Some(wrong.into());
    }
    match reason {
        Some(10) => Some(wrong.into()),
        Some(9) => Some("Password required".into()),
        Some(6) | Some(7) => Some("Connection timed out".into()),
        Some(5) => Some("Couldn't get an IP address".into()),
        Some(8) => Some("Couldn't start network service".into()),
        Some(11) => Some("Connection disappeared; try again".into()),
        Some(12) => Some("A required service or dependency failed".into()),
        Some(2) => None,
        _ => Some(MSG_FAILED.into()),
    }
}

fn rollback_target(prev: Option<PrevWifi>, target: &Ssid) -> Option<PrevWifi> {
    prev.filter(|p| p.ssid.as_str() != target.as_str())
}

const WATCH_POLL: Duration = Duration::from_millis(400);
const WATCH_WINDOW: Duration = Duration::from_secs(20);
const QUIET_BEFORE_RETRY: Duration = Duration::from_secs(8);
const REACTIVATE_TRIES: u32 = 3;
const REACTIVATE_LAND_WINDOW: Duration = Duration::from_secs(8);

impl NmClient {
    async fn ap_path_for_ssid(
        &self,
        wifi_path: &OwnedObjectPath,
        ssid: &str,
    ) -> Result<OwnedObjectPath> {
        use rusty_network_manager::WirelessProxy;
        let Some(wifi) = uncached_proxy!(WirelessProxy, self.system_conn(), wifi_path.clone())
        else {
            return root_path();
        };
        let aps = wifi.get_all_access_points().await.unwrap_or_default();
        let want = ssid.as_bytes().to_vec();
        let conn = self.system.clone();
        let rows = super::map_bounded(aps, move |path| {
            let conn = conn.clone();
            async move {
                use rusty_network_manager::AccessPointProxy;
                let proxy = uncached_proxy!(AccessPointProxy, &conn, path.clone())?;
                let (Ok(bytes), Ok(strength)) = (proxy.ssid().await, proxy.strength().await) else {
                    return None;
                };
                Some((path, bytes, strength))
            }
        })
        .await;
        match rows
            .into_iter()
            .flatten()
            .filter(|(_, bytes, _)| bytes == &want)
            .max_by_key(|(_, _, s)| *s)
        {
            Some((p, _, _)) => Ok(p),
            None => root_path(),
        }
    }
    async fn activate_profile(
        &self,
        wifi: &OwnedObjectPath,
        profile: &OwnedObjectPath,
        ap: &OwnedObjectPath,
    ) -> Result<OwnedObjectPath> {
        let active = self
            .nm
            .activate_connection(profile, wifi, ap)
            .await
            .with_context(|| format!("ActivateConnection failed for {profile}"))?;
        tracing::info!(%profile, %active, "ActivateConnection issued");
        self.drop_profile_cache().await;
        Ok(active)
    }
    async fn activate_new_profile(
        &self,
        ssid: &str,
        profile: HashMap<&str, HashMap<&str, Value<'_>>>,
        ap: &OwnedObjectPath,
        psk: Option<&str>,
        secrets: &SecretStore,
    ) -> Result<ConnectOutcome> {
        let wifi = self
            .wifi_device_path()
            .await?
            .context("no Wi-Fi device found")?;
        let settings = rusty_network_manager::SettingsProxy::new(self.system_conn()).await?;
        let conn = settings
            .add_connection_unsaved(profile)
            .await
            .inspect_err(|e| tracing::warn!(ssid, "AddConnectionUnsaved failed: {e:#}"))?;
        if let Some(psk) = psk {
            secrets
                .provide(
                    &conn.to_string(),
                    SETTING_WIRELESS_SECURITY,
                    Secret::from(psk),
                )
                .await;
        }
        match self.activate_profile(&wifi, &conn, ap).await {
            Ok(active) => {
                tracing::info!(ssid, %conn, %active, "unsaved profile activated");
                Ok(ConnectOutcome {
                    active,
                    created: Some(conn),
                    commit: None,
                    persist_on_success: true,
                    commit_eap: false,
                    rollback: None,
                })
            }
            Err(e) => {
                if psk.is_some() {
                    secrets.forget_path(&conn.to_string()).await;
                }
                if let Err(de) = self.delete_profile(&conn).await {
                    tracing::warn!(ssid, %conn, "could not remove failed unsaved profile: {de:#}");
                }
                Err(e)
            }
        }
    }
    pub async fn connect_open(&self, ssid: &str) -> Result<ConnectOutcome> {
        let wifi = self
            .wifi_device_path()
            .await?
            .context("no Wi-Fi device found")?;
        if let Some(profile) = super::saved_profile_path(self.system_conn(), ssid).await? {
            let Some(map) = super::get_settings(self.system_conn(), &profile).await else {
                anyhow::bail!("could not read the saved profile");
            };
            if map.contains_key("802-11-wireless-security") {
                anyhow::bail!("saved network is secured; enter its password");
            }
            let ap = self.ap_path_for_ssid(&wifi, ssid).await?;
            let active = self.activate_profile(&wifi, &profile, &ap).await?;
            return Ok(ConnectOutcome {
                active,
                created: None,
                commit: None,
                commit_eap: false,
                persist_on_success: false,
                rollback: None,
            });
        }
        let mut profile = super::profile_shape::open_profile(ssid);
        if let Some(conn) = profile.get_mut("connection") {
            conn.insert("autoconnect", Value::new(false));
        }
        self.activate_new_profile_open(ssid, &wifi, profile).await
    }
    async fn activate_new_profile_open(
        &self,
        ssid: &str,
        wifi: &OwnedObjectPath,
        profile: HashMap<&str, HashMap<&str, Value<'_>>>,
    ) -> Result<ConnectOutcome> {
        let ap = self.ap_path_for_ssid(wifi, ssid).await?;
        let settings = rusty_network_manager::SettingsProxy::new(self.system_conn()).await?;
        let conn = settings
            .add_connection_unsaved(profile)
            .await
            .inspect_err(|e| tracing::warn!(ssid, "AddConnectionUnsaved failed: {e:#}"))?;
        match self.activate_profile(wifi, &conn, &ap).await {
            Ok(active) => {
                tracing::info!(ssid, %conn, %active, "unsaved open profile activated");
                Ok(ConnectOutcome {
                    active,
                    created: Some(conn),
                    commit: None,
                    persist_on_success: false,
                    commit_eap: false,
                    rollback: None,
                })
            }
            Err(e) => {
                if let Err(de) = self.delete_profile(&conn).await {
                    tracing::warn!(ssid, %conn, "could not remove failed unsaved profile: {de:#}");
                }
                Err(e)
            }
        }
    }
    pub async fn connect_secure(
        &self,
        ssid: &str,
        psk: Secret,
        secrets: &SecretStore,
    ) -> Result<ConnectOutcome> {
        validate_psk(psk.as_str())?;
        let wifi = self
            .wifi_device_path()
            .await?
            .context("no Wi-Fi device found")?;
        if let Some(profile) = super::saved_profile_path(self.system_conn(), ssid).await? {
            secrets.clear_served(&profile.to_string()).await;
            secrets
                .provide(&profile.to_string(), SETTING_WIRELESS_SECURITY, psk.clone())
                .await;
            let ap = self.ap_path_for_ssid(&wifi, ssid).await?;
            self.dispose_stuck_for_profile(&profile).await;
            let active = match self.activate_profile(&wifi, &profile, &ap).await {
                Ok(active) => active,
                Err(e) => {
                    secrets.forget_path(&profile.to_string()).await;
                    return Err(e);
                }
            };
            return Ok(ConnectOutcome {
                active,
                created: None,
                commit: Some(profile),
                persist_on_success: false,
                commit_eap: false,
                rollback: None,
            });
        }
        let ap = self.ap_path_for_ssid(&wifi, ssid).await?;
        let profile = super::profile_shape::secure_profile(ssid, psk.as_str());
        self.activate_new_profile(ssid, profile, &ap, Some(psk.as_str()), secrets)
            .await
    }
    pub async fn connect_hidden(
        &self,
        ssid: &str,
        psk: Secret,
        identity: &str,
        enterprise: bool,
        options: &crate::state::EnterpriseOptions,
        secrets: &SecretStore,
    ) -> Result<ConnectOutcome> {
        if enterprise {
            return self
                .connect_enterprise_inner(ssid, identity, psk, Some(options), secrets, true)
                .await;
        }
        if !psk.is_empty() {
            validate_psk(psk.as_str())?;
        }
        let wifi = self
            .wifi_device_path()
            .await?
            .context("no Wi-Fi device found")?;
        let root = root_path()?;
        if let Some(profile) = super::saved_profile_path(self.system_conn(), ssid).await? {
            let commit = if psk.is_empty() {
                None
            } else {
                secrets.clear_served(&profile.to_string()).await;
                secrets
                    .provide(&profile.to_string(), SETTING_WIRELESS_SECURITY, psk.clone())
                    .await;
                Some(profile.clone())
            };
            self.dispose_stuck_for_profile(&profile).await;
            let active = match self.activate_profile(&wifi, &profile, &root).await {
                Ok(active) => active,
                Err(e) => {
                    secrets.forget_path(&profile.to_string()).await;
                    return Err(e);
                }
            };
            return Ok(ConnectOutcome {
                active,
                created: None,
                commit,
                persist_on_success: false,
                commit_eap: false,
                rollback: None,
            });
        }
        let mut profile = super::profile_shape::hidden_profile(ssid, psk.as_str());
        if psk.is_empty()
            && let Some(conn) = profile.get_mut("connection")
        {
            conn.insert("autoconnect", Value::new(false));
        }
        let settings = rusty_network_manager::SettingsProxy::new(self.system_conn()).await?;
        let conn = settings
            .add_connection_unsaved(profile)
            .await
            .inspect_err(|e| tracing::warn!(ssid, "AddConnectionUnsaved failed: {e:#}"))?;
        if !psk.is_empty() {
            secrets
                .provide(&conn.to_string(), SETTING_WIRELESS_SECURITY, psk.clone())
                .await;
        }
        match self.activate_profile(&wifi, &conn, &root).await {
            Ok(active) => {
                tracing::info!(ssid, %conn, %active, "unsaved hidden profile activated");
                Ok(ConnectOutcome {
                    active,
                    created: Some(conn),
                    commit: None,
                    persist_on_success: !psk.is_empty(),
                    commit_eap: false,
                    rollback: None,
                })
            }
            Err(e) => {
                if let Err(de) = self.delete_profile(&conn).await {
                    tracing::warn!(ssid, %conn, "could not remove failed unsaved profile: {de:#}");
                }
                Err(e)
            }
        }
    }
    async fn push_profile_settings(
        &self,
        profile: &OwnedObjectPath,
        map: &super::profiles::SettingsMap,
    ) -> Result<()> {
        let Some(proxy) = uncached_proxy!(
            rusty_network_manager::SettingsConnectionProxy,
            self.system_conn(),
            profile.clone()
        ) else {
            anyhow::bail!("could not open the saved profile");
        };
        let mut full: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
        for (group, values) in map {
            let mut row: HashMap<&str, Value> = HashMap::new();
            for (key, value) in values {
                row.insert(
                    key.as_str(),
                    Value::try_from(value).context("could not re-encode the saved profile")?,
                );
            }
            full.insert(group.as_str(), row);
        }
        proxy.update(full).await?;
        self.drop_profile_cache().await;
        Ok(())
    }

    pub async fn restore_profile_settings(
        &self,
        profile: &OwnedObjectPath,
        map: &super::profiles::SettingsMap,
    ) -> Result<()> {
        self.push_profile_settings(profile, map).await?;
        tracing::info!(%profile, "saved profile settings restored after failed activation");
        Ok(())
    }

    pub async fn update_eap_profile(
        &self,
        profile: &OwnedObjectPath,
        identity: &str,
        options: &crate::state::EnterpriseOptions,
        hidden: bool,
    ) -> Result<super::profiles::SettingsMap> {
        if !identity.trim().is_empty() {
            super::profile_shape::validate_identity(identity)?;
        }
        let mut map = super::get_settings(self.system_conn(), profile)
            .await
            .context("could not read the saved profile")?;
        if !map.contains_key("connection") {
            anyhow::bail!("saved profile has no connection group; refusing to rewrite it");
        }
        let previous = map.clone();
        super::profile_shape::apply_eap_settings(&mut map, identity.trim(), None, options, hidden)?;
        self.push_profile_settings(profile, &map).await?;
        tracing::info!(%profile, "saved profile set to enterprise");
        Ok(previous)
    }

    pub async fn update_eap_password(
        &self,
        profile: &OwnedObjectPath,
        password: &str,
    ) -> Result<()> {
        let mut map = super::get_settings(self.system_conn(), profile)
            .await
            .context("could not read the saved profile")?;
        if !map.contains_key("connection") {
            anyhow::bail!("saved profile has no connection group; refusing to rewrite it");
        }
        let new_secret = zbus::zvariant::OwnedValue::try_from(Value::new(password))
            .context("could not encode the new password")?;
        map.entry("802-1x".to_string())
            .or_default()
            .insert("password".to_string(), new_secret);
        self.push_profile_settings(profile, &map).await?;
        tracing::info!(%profile, "saved profile enterprise password updated");
        Ok(())
    }

    pub async fn connect_enterprise(
        &self,
        ssid: &str,
        identity: &str,
        password: Secret,
        options: Option<&crate::state::EnterpriseOptions>,
        secrets: &SecretStore,
    ) -> Result<ConnectOutcome> {
        self.connect_enterprise_inner(ssid, identity, password, options, secrets, false)
            .await
    }

    async fn connect_enterprise_inner(
        &self,
        ssid: &str,
        identity: &str,
        password: Secret,
        options: Option<&crate::state::EnterpriseOptions>,
        secrets: &SecretStore,
        hidden: bool,
    ) -> Result<ConnectOutcome> {
        if let Some(options) = options {
            options.validate().map_err(|e| anyhow::anyhow!(e))?;
            if !options.is_tls() {
                super::profile_shape::validate_eap_password(password.as_str())?;
            } else if !options.private_key_password.as_str().is_empty() {
                super::profile_shape::validate_eap_password(options.private_key_password.as_str())?;
            }
        } else if !password.as_str().is_empty() {
            super::profile_shape::validate_eap_password(password.as_str())?;
        }
        let wifi = self
            .wifi_device_path()
            .await?
            .context("no Wi-Fi device found")?;
        if let Some(profile) = super::saved_profile_path(self.system_conn(), ssid).await? {
            let mut rollback = None;
            if let Some(options) = options {
                let previous = self
                    .update_eap_profile(&profile, identity, options, hidden)
                    .await?;
                rollback = Some((profile.clone(), previous));
            }
            if !password.as_str().is_empty() {
                secrets.clear_served(&profile.to_string()).await;
                secrets
                    .provide(&profile.to_string(), SETTING_802_1X, password.clone())
                    .await;
            }
            let ap = if hidden {
                root_path()?
            } else {
                self.ap_path_for_ssid(&wifi, ssid).await?
            };
            let staged = !password.as_str().is_empty();
            let active = match self.activate_profile(&wifi, &profile, &ap).await {
                Ok(active) => active,
                Err(e) => {
                    secrets.forget_path(&profile.to_string()).await;
                    return Err(e);
                }
            };
            return Ok(ConnectOutcome {
                active,
                created: None,
                commit: staged.then(|| profile.clone()),
                commit_eap: staged,
                persist_on_success: false,
                rollback,
            });
        }
        let options = options.context("enterprise options are required for a new profile")?;
        if !options.is_tls() || (identity.trim().is_empty() && options.client_cert.is_none()) {
            super::profile_shape::validate_identity(identity)?;
        }
        let ap = if hidden {
            root_path()?
        } else {
            self.ap_path_for_ssid(&wifi, ssid).await?
        };
        let mut profile =
            super::profile_shape::enterprise_profile(ssid, identity, password.as_str(), options);
        if hidden && let Some(wireless) = profile.get_mut("802-11-wireless") {
            wireless.insert("hidden", Value::new(true));
        }
        let staged = if password.as_str().is_empty() {
            None
        } else {
            Some(password.as_str())
        };
        self.activate_new_profile(ssid, profile, &ap, staged, secrets)
            .await
    }

    pub async fn update_psk(&self, profile: &OwnedObjectPath, psk: &str) -> Result<()> {
        let mut map = super::get_settings(self.system_conn(), profile)
            .await
            .context("could not read the saved profile")?;
        if !map.contains_key("connection") {
            anyhow::bail!("saved profile has no connection group; refusing to rewrite it");
        }
        let new_secret = zbus::zvariant::OwnedValue::try_from(Value::new(psk))
            .context("could not encode the new password")?;
        let key_mgmt = zbus::zvariant::OwnedValue::try_from(Value::new("wpa-psk"))
            .context("could not encode key management")?;
        let sec = map
            .entry("802-11-wireless-security".to_string())
            .or_default();
        sec.insert("psk".to_string(), new_secret);
        sec.insert("key-mgmt".to_string(), key_mgmt);
        map.remove("802-1x");
        self.push_profile_settings(profile, &map).await?;
        tracing::info!(%profile, "saved profile password updated");
        Ok(())
    }

    pub async fn persist_profile(&self, path: &OwnedObjectPath) -> Result<()> {
        let Some(proxy) = uncached_proxy!(
            rusty_network_manager::SettingsConnectionProxy,
            self.system_conn(),
            path.clone()
        ) else {
            anyhow::bail!("could not open the new profile");
        };
        proxy.save().await?;
        tracing::info!(%path, "verified connection persisted");
        self.drop_profile_cache().await;
        Ok(())
    }
    pub async fn delete_profile(&self, path: &OwnedObjectPath) -> Result<()> {
        let Some(proxy) = uncached_proxy!(
            rusty_network_manager::SettingsConnectionProxy,
            self.system_conn(),
            path.clone()
        ) else {
            anyhow::bail!("could not open the stale profile");
        };
        proxy.delete().await?;
        tracing::info!(%path, "connection profile removed");
        self.drop_profile_cache().await;
        Ok(())
    }
    pub async fn delete_unsaved_for_ssid(&self, ssid: &str) -> bool {
        let mut removed = false;
        let Ok(paths) = super::profiles::wireless_profile_paths(self.system_conn()).await else {
            tracing::warn!(ssid, "could not list profiles to remove unsaved leftovers");
            return removed;
        };
        for path in paths {
            let Some(map) = super::get_settings(self.system_conn(), &path).await else {
                continue;
            };
            if super::profiles::wireless_ssid(&map).as_deref() != Some(ssid) {
                continue;
            }
            if super::profile_unsaved(self.system_conn(), &path).await != Some(true) {
                continue;
            }
            match self.delete_profile(&path).await {
                Ok(()) => {
                    tracing::info!(ssid, %path, "leftover unsaved profile removed");
                    removed = true;
                }
                Err(e) => {
                    tracing::warn!(ssid, %path, "could not remove unsaved profile: {e:#}")
                }
            }
        }
        removed
    }
    pub async fn forget_all_saved(&self, ssid: &str) -> Result<usize> {
        let mut removed = 0;
        loop {
            let Some(path) = super::saved_profile_path(self.system_conn(), ssid).await? else {
                break;
            };
            self.delete_profile(&path).await?;
            removed += 1;
            if removed >= 64
                && super::saved_profile_path(self.system_conn(), ssid)
                    .await?
                    .is_some()
            {
                anyhow::bail!("too many saved profiles for {ssid}; refusing to continue");
            }
        }
        if removed == 0 {
            anyhow::bail!("no saved profile for {ssid}");
        }
        tracing::info!(ssid, removed, "saved profiles deleted");
        Ok(removed)
    }
    pub async fn connect_saved(&self, ssid: &str) -> Result<ConnectOutcome> {
        let profile = super::saved_profile_path(self.system_conn(), ssid)
            .await?
            .with_context(|| format!("no saved profile for {ssid}"))?;
        let wifi = self
            .wifi_device_path()
            .await?
            .context("no Wi-Fi device found")?;
        let ap = self.ap_path_for_ssid(&wifi, ssid).await?;
        tracing::info!(ssid, %profile, %wifi, %ap, "activating saved profile");
        let active = self.activate_profile(&wifi, &profile, &ap).await?;
        tracing::info!(ssid, %active, "ActivateConnection issued (saved)");
        Ok(ConnectOutcome {
            active,
            created: None,
            commit: None,
            persist_on_success: false,
            commit_eap: false,
            rollback: None,
        })
    }

    pub async fn retry_saved_with_psk(
        &self,
        ssid: &str,
        psk: Secret,
        secrets: &SecretStore,
    ) -> Result<ConnectOutcome> {
        validate_psk(psk.as_str())?;
        let profile = super::saved_profile_path(self.system_conn(), ssid)
            .await?
            .with_context(|| format!("no saved profile for {ssid}"))?;
        secrets.clear_served(&profile.to_string()).await;
        secrets
            .provide(&profile.to_string(), SETTING_WIRELESS_SECURITY, psk.clone())
            .await;
        self.dispose_stuck_for_profile(&profile).await;
        tracing::info!(
            ssid,
            %profile,
            "saved profile selected; the new password is staged, not written"
        );
        let wifi = self
            .wifi_device_path()
            .await?
            .context("no Wi-Fi device found")?;
        let ap = self.ap_path_for_ssid(&wifi, ssid).await?;
        let active = match self.activate_profile(&wifi, &profile, &ap).await {
            Ok(active) => active,
            Err(e) => {
                secrets.forget_path(&profile.to_string()).await;
                return Err(e);
            }
        };
        Ok(ConnectOutcome {
            active,
            created: None,
            commit: Some(profile),
            persist_on_success: false,
            commit_eap: false,
            rollback: None,
        })
    }

    pub async fn dispose_stuck_for_profile(&self, profile: &OwnedObjectPath) -> bool {
        use rusty_network_manager::ActiveProxy;
        let mut disposed = false;
        for path in self.nm.active_connections().await.unwrap_or_default() {
            let Some(proxy) = uncached_proxy!(ActiveProxy, self.system_conn(), path.clone()) else {
                continue;
            };
            if proxy.type_().await.as_deref() != Ok("802-11-wireless") {
                continue;
            }
            if proxy.connection().await.as_ref() != Ok(profile) {
                continue;
            }
            if proxy.state().await.unwrap_or(0) != 1 {
                continue;
            }
            match self.nm.deactivate_connection(&path).await {
                Ok(()) => {
                    tracing::info!(%path, %profile, "DeactivateConnection issued (dispose stuck activation)");
                    disposed = true;
                }
                Err(e) => {
                    tracing::warn!(%path, "could not dispose stuck activation: {e:#}");
                }
            }
        }
        disposed
    }

    pub async fn dispose_stuck_activation(&self, ssid: &str) -> bool {
        use rusty_network_manager::ActiveProxy;
        for path in self.nm.active_connections().await.unwrap_or_default() {
            let Some(proxy) = uncached_proxy!(ActiveProxy, self.system_conn(), path.clone()) else {
                continue;
            };
            if proxy.type_().await.as_deref() != Ok("802-11-wireless") {
                continue;
            }
            if proxy.state().await.unwrap_or(0) != 1 {
                continue;
            }
            let Ok(profile) = proxy.connection().await else {
                continue;
            };
            let Some(map) = super::get_settings(self.system_conn(), &profile).await else {
                continue;
            };
            if super::profiles::wireless_ssid(&map).as_deref() == Some(ssid) {
                match self.nm.deactivate_connection(&path).await {
                    Ok(()) => {
                        tracing::info!(ssid, %path, "DeactivateConnection issued (cancel stuck activation)");
                        return true;
                    }
                    Err(e) => tracing::warn!(%path, "could not cancel stuck activation: {e:#}"),
                }
            }
        }
        false
    }
    pub async fn active_paths_for_ssid(&self, ssid: &str) -> Vec<OwnedObjectPath> {
        use rusty_network_manager::ActiveProxy;
        let mut out = Vec::new();
        for path in self.nm.active_connections().await.unwrap_or_default() {
            let Some(proxy) = uncached_proxy!(ActiveProxy, self.system_conn(), path.clone()) else {
                continue;
            };
            if proxy.type_().await.as_deref() != Ok("802-11-wireless") {
                continue;
            }
            let Ok(profile) = proxy.connection().await else {
                continue;
            };
            let Some(map) = super::get_settings(self.system_conn(), &profile).await else {
                continue;
            };
            if super::profiles::wireless_ssid(&map).as_deref() == Some(ssid) {
                out.push(path);
            }
        }
        out
    }
    pub async fn disconnect_active(&self) -> Result<()> {
        use rusty_network_manager::ActiveProxy;
        let mut ethernet_fallback: Option<OwnedObjectPath> = None;
        for path in self.nm.active_connections().await.unwrap_or_default() {
            let Some(proxy) = uncached_proxy!(ActiveProxy, self.system_conn(), path.clone()) else {
                continue;
            };
            let ty = proxy.type_().await.unwrap_or_default();
            if ty != "802-11-wireless" && ty != "802-3-ethernet" {
                continue;
            }
            if super::active_conn_is_hotspot(self.system_conn(), &path).await {
                continue;
            }
            if ty == "802-11-wireless" {
                self.nm.deactivate_connection(&path).await?;
                tracing::info!(%path, "DeactivateConnection issued");
                return Ok(());
            }
            if ethernet_fallback.is_none() {
                ethernet_fallback = Some(path);
            }
        }
        if let Some(path) = ethernet_fallback {
            self.nm.deactivate_connection(&path).await?;
            tracing::info!(%path, "DeactivateConnection issued");
            return Ok(());
        }
        anyhow::bail!("no active Wi-Fi connection to disconnect");
    }

    pub async fn activate_vpn(&self, id: &str) -> Result<()> {
        let profile = self
            .vpn_connections()
            .await?
            .into_iter()
            .find(|v| v.id == id)
            .map(|v| OwnedObjectPath::try_from(v.path.as_str()))
            .transpose()?
            .with_context(|| format!("no saved VPN profile for {id}"))?;
        let root = OwnedObjectPath::try_from("/").context("invalid root object path")?;
        let active = self.nm.activate_connection(&profile, &root, &root).await?;
        tracing::info!(id, %active, "ActivateConnection issued (vpn)");
        self.drop_profile_cache().await;
        Ok(())
    }
    pub async fn deactivate_vpn(&self, id: &str) -> Result<()> {
        use rusty_network_manager::ActiveProxy;
        for path in self.nm.active_connections().await.unwrap_or_default() {
            let Some(proxy) = uncached_proxy!(ActiveProxy, self.system_conn(), path.clone()) else {
                continue;
            };
            if !matches!(proxy.type_().await.as_deref(), Ok("vpn") | Ok("wireguard")) {
                continue;
            }
            let name = proxy.id().await.unwrap_or_default();
            if name != id {
                continue;
            }
            self.nm.deactivate_connection(&path).await?;
            tracing::info!(id, %path, "DeactivateConnection issued (vpn)");
            self.drop_profile_cache().await;
            return Ok(());
        }
        anyhow::bail!("vpn {id} is not active");
    }
    pub async fn active_wifi_snapshot(
        &self,
    ) -> Option<(
        zbus::zvariant::OwnedObjectPath,
        String,
        zbus::zvariant::OwnedObjectPath,
    )> {
        use rusty_network_manager::ActiveProxy;
        for path in self.nm.active_connections().await.unwrap_or_default() {
            let Some(proxy) = uncached_proxy!(ActiveProxy, self.system_conn(), path.clone()) else {
                continue;
            };
            if proxy.type_().await.as_deref() != Ok("802-11-wireless") {
                continue;
            }
            if proxy.state().await.unwrap_or(0) != 2 {
                continue;
            }
            let Ok(profile) = proxy.connection().await else {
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
            let ssid = map
                .get("802-11-wireless")
                .and_then(|w| w.get("ssid"))
                .and_then(super::bytes_to_ssid);
            let device = proxy
                .devices()
                .await
                .ok()
                .and_then(|d| d.into_iter().next());
            if let (Some(ssid), Some(device)) = (ssid, device) {
                return Some((profile, ssid, device));
            }
        }
        None
    }
    pub async fn reactivate_previous(
        &self,
        ssid: &str,
        profile: &zbus::zvariant::OwnedObjectPath,
    ) -> Result<()> {
        let wifi = self
            .wifi_device_path()
            .await?
            .context("no Wi-Fi device found")?;
        let ap = self.ap_path_for_ssid(&wifi, ssid).await?;
        self.nm.activate_connection(profile, &wifi, &ap).await?;
        tracing::info!(ssid, %profile, "previous connection reactivated after failed activation");
        Ok(())
    }
    async fn current_active_state(&self, path: &OwnedObjectPath) -> Result<u32> {
        let Some(proxy) = uncached_proxy!(
            rusty_network_manager::ActiveProxy,
            self.system_conn(),
            path.clone()
        ) else {
            anyhow::bail!("could not open the active connection")
        };
        proxy
            .state()
            .await
            .context("could not read active connection state")
    }
    async fn dispose_path(&self, active: &OwnedObjectPath) {
        if self
            .current_active_state(active)
            .await
            .is_ok_and(|s| s == 1)
        {
            match self.nm.deactivate_connection(active).await {
                Ok(()) => {
                    tracing::info!(path = %active, "DeactivateConnection issued (dispose stuck activation)");
                }
                Err(e) => {
                    tracing::warn!(path = %active, "could not dispose stuck activation: {e:#}");
                }
            }
        }
    }

    pub(crate) async fn poll_active_state(
        &self,
        path: &OwnedObjectPath,
        ssid: &Ssid,
        window: Duration,
    ) -> bool {
        self.poll_active_state_full(path, ssid, window).await.0
    }

    pub(crate) async fn poll_active_state_full(
        &self,
        path: &OwnedObjectPath,
        ssid: &Ssid,
        window: Duration,
    ) -> (bool, Option<u32>) {
        let mut deadline = tokio::time::Instant::now() + window;
        let mut errors = 0u32;
        let mut extended = false;
        loop {
            match self.current_active_state(path).await {
                Ok(2) => return (true, None),
                Ok(4) | Ok(5) => {
                    let reason = active_reason(self.system_conn(), path).await;
                    return (false, reason);
                }
                Ok(state) => {
                    errors = 0;
                    if tokio::time::Instant::now() >= deadline {
                        if state == 1 && !extended {
                            extended = true;
                            deadline =
                                tokio::time::Instant::now() + std::time::Duration::from_secs(15);
                            tracing::info!(
                                ssid = %ssid.as_str(), %path,
                                "activation still progressing; extending window once"
                            );
                            continue;
                        }
                        tracing::warn!(ssid = %ssid.as_str(), %path, "activation window elapsed; cancelling stale attempt");
                        let reason = active_reason(self.system_conn(), path).await;
                        self.dispose_path(path).await;
                        return (false, reason);
                    }
                }
                Err(_) => {
                    errors += 1;
                    if errors >= 3 {
                        tracing::warn!(ssid = %ssid.as_str(), %path, "activation state unreadable; failing the attempt");
                        let reason = active_reason(self.system_conn(), path).await;
                        self.dispose_path(path).await;
                        return (false, reason);
                    }
                    if tokio::time::Instant::now() >= deadline {
                        tracing::warn!(ssid = %ssid.as_str(), %path, "activation window elapsed; cancelling stale attempt");
                        let reason = active_reason(self.system_conn(), path).await;
                        self.dispose_path(path).await;
                        return (false, reason);
                    }
                }
            }
            tokio::time::sleep(WATCH_POLL).await;
        }
    }
}

impl NmClient {
    #[allow(clippy::too_many_arguments)]
    pub async fn watch_attempt(
        &self,
        target: &Ssid,
        active: &OwnedObjectPath,
        prev: Option<PrevWifi>,
        created: Option<OwnedObjectPath>,
        commit: Option<OwnedObjectPath>,
        commit_eap: bool,
        persist_on_success: bool,
        rollback: Option<(OwnedObjectPath, super::profiles::SettingsMap)>,
        enterprise: bool,
        secrets: &SecretStore,
        feed: &async_channel::Sender<UiEvent>,
        watch_rx: &ModelRx,
        refresh: &Arc<dyn Fn() + Send + Sync>,
        epoch: &Arc<AtomicU64>,
        mine: u64,
    ) {
        let current = || epoch.load(Ordering::Relaxed) == mine;
        tracing::info!(ssid = %target.as_str(), %active, "watching activation state");
        let watch_path = commit
            .clone()
            .or_else(|| created.clone())
            .map(|p| p.to_string());
        let mut wrong_password = false;
        let (landed, poll_reason) = tokio::select! {
            r = self.poll_active_state_full(active, target, WATCH_WINDOW) => r,
            _ = async {
                loop {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    if let Some(path) = watch_path.as_deref()
                        && secrets.rejected(path).await
                    {
                        break;
                    }
                }
            } => {
                wrong_password = true;
                self.dispose_path(active).await;
                (false, None)
            }
        };
        if landed {
            if !current() {
                tracing::info!(ssid = %target.as_str(), "superseded by newer attempt; standing down");
                refresh();
                return;
            }
            if let Some(path) = &commit
                && let Some(secret) = secrets.take_served_psk(&path.to_string()).await
            {
                match if commit_eap {
                    self.update_eap_password(path, secret.as_str()).await
                } else {
                    self.update_psk(path, secret.as_str()).await
                } {
                    Ok(()) => tracing::info!(
                        ssid = %target.as_str(),
                        "verified password saved to the stored profile"
                    ),
                    Err(e) => tracing::warn!("could not save the verified password: {e:#}"),
                }
            }
            if persist_on_success
                && let Some(path) = &created
                && let Err(e) = self.persist_profile(path).await
            {
                tracing::warn!(
                    ssid = %target.as_str(),
                    "could not persist verified connection: {e:#}"
                );
            }
            self.mark_connected(target.as_str()).await;
            refresh();
            tracing::info!(ssid = %target.as_str(), "connect attempt landed");
            return;
        }
        tracing::info!(ssid = %target.as_str(), "connect attempt failed");
        if !current() {
            tracing::info!(ssid = %target.as_str(), "superseded; skipping stale failure handling");
            let _ = feed.try_send(UiEvent::ClearConnecting(target.clone()));
            return;
        }
        let reason = match poll_reason {
            Some(r) => Some(r),
            None => active_reason(self.system_conn(), active).await,
        };
        match reason_message(reason, wrong_password, enterprise) {
            Some(message) => {
                let _ = feed.try_send(UiEvent::SsidError {
                    ssid: target.clone(),
                    message,
                });
            }
            None => {
                let _ = feed.try_send(UiEvent::ClearConnecting(target.clone()));
            }
        }
        refresh();
        if let Some(path) = &commit {
            secrets.clear_served(&path.to_string()).await;
        }
        if let Some((path, old_map)) = &rollback
            && let Err(e) = self.restore_profile_settings(path, old_map).await
        {
            tracing::warn!(ssid = %target.as_str(), %path, "could not restore previous enterprise settings: {e:#}");
        }
        if let Some(path) = created
            && let Err(e) = self.delete_profile(&path).await
        {
            tracing::warn!(
                ssid = %target.as_str(),
                "could not remove failed connection profile: {e:#}"
            );
        }
        if let Some(p) = rollback_target(prev, target) {
            let start = std::time::Instant::now();
            while start.elapsed() < QUIET_BEFORE_RETRY {
                if !current() {
                    tracing::info!(ssid = %target.as_str(), "superseded during rollback wait");
                    return;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
                let active = watch_rx.borrow().active_ssid.clone();
                match active.as_deref() {
                    Some(t) if t == target.as_str() => return,
                    Some(_) => {
                        return;
                    }
                    None => {}
                }
            }
            for attempt in 1..=REACTIVATE_TRIES {
                if !current() {
                    tracing::info!(ssid = %target.as_str(), "superseded; aborting rollback");
                    return;
                }
                if watch_rx.borrow().active_ssid.is_some() {
                    return;
                }
                match self.reactivate_previous(&p.ssid, &p.profile).await {
                    Ok(()) => {
                        let deadline = std::time::Instant::now() + REACTIVATE_LAND_WINDOW;
                        loop {
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            match watch_rx.borrow().active_ssid.as_deref() {
                                Some(s) if s == p.ssid => {
                                    tracing::info!(
                                        ssid = %p.ssid,
                                        "returned to previous network after failed attempt"
                                    );
                                    return;
                                }
                                Some(_) => return,
                                None => {}
                            }
                            if std::time::Instant::now() >= deadline {
                                tracing::warn!(
                                    ssid = %p.ssid,
                                    attempt,
                                    "reactivation did not land; retrying"
                                );
                                break;
                            }
                        }
                    }
                    Err(e) => {
                        tracing::warn!(
                            ssid = %p.ssid,
                            attempt,
                            "could not return to previous network: {e:#}"
                        );
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                }
            }
            if watch_rx.borrow().active_ssid.is_none() && current() {
                let _ = feed.try_send(UiEvent::SsidError {
                    ssid: Ssid::from(p.ssid.clone()),
                    message: "Couldn't reconnect".into(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn open_profile_shape() {
        let p = crate::nm_client::profile_shape::open_profile("Cafe");
        assert_eq!(p.len(), 4);
        assert!(p.contains_key("connection"));
        assert!(p.contains_key("802-11-wireless"));
        assert!(p.contains_key("ipv4"));
        assert!(p.contains_key("ipv6"));
        let conn = &p["connection"];
        assert!(matches!(&conn["type"], Value::Str(s) if s.as_str() == "802-11-wireless"));
        let w = &p["802-11-wireless"];
        assert!(matches!(&w["ssid"], Value::Array(_)));
    }
    #[test]
    fn secure_profile_shape() {
        let p = crate::nm_client::profile_shape::secure_profile("Home", "hunter2");
        assert!(p.contains_key("802-11-wireless-security"));
        let sec = &p["802-11-wireless-security"];
        assert!(matches!(&sec["key-mgmt"], Value::Str(s) if s.as_str() == "wpa-psk"));
        assert!(matches!(&sec["psk"], Value::Str(s) if s.as_str() == "hunter2"));
    }
    #[test]
    fn hidden_profile_sets_flag() {
        let open = crate::nm_client::profile_shape::hidden_profile("Hid", "");
        assert!(matches!(
            &open["802-11-wireless"]["hidden"],
            Value::Bool(true)
        ));
        assert!(!open.contains_key("802-11-wireless-security"));
        let sec = crate::nm_client::profile_shape::hidden_profile("Hid", "pw123456");
        assert!(matches!(
            &sec["802-11-wireless"]["hidden"],
            Value::Bool(true)
        ));
        assert!(
            matches!(&sec["802-11-wireless-security"]["psk"], Value::Str(s) if s.as_str() == "pw123456")
        );
    }
    #[test]
    fn enterprise_profile_shape() {
        let opts = crate::state::EnterpriseOptions::default();
        let p = crate::nm_client::profile_shape::enterprise_profile(
            "CorpNet",
            "alice@corp.example",
            "s3cret!",
            &opts,
        );
        assert!(p.contains_key("802-11-wireless-security"));
        assert!(p.contains_key("802-1x"));
        let sec = &p["802-11-wireless-security"];
        assert!(matches!(&sec["key-mgmt"], Value::Str(s) if s.as_str() == "wpa-eap"));
        assert!(!sec.contains_key("psk"));
        let eap = &p["802-1x"];
        assert!(matches!(&eap["phase2-auth"], Value::Str(s) if s.as_str() == "mschapv2"));
        assert!(matches!(&eap["identity"], Value::Str(s) if s.as_str() == "alice@corp.example"));
        assert!(matches!(&eap["password"], Value::Str(s) if s.as_str() == "s3cret!"));
        assert!(matches!(&eap["eap"], Value::Array(_)));
    }
    #[test]
    fn enterprise_validation_rules() {
        assert!(crate::nm_client::profile_shape::validate_identity("alice").is_ok());
        assert!(crate::nm_client::profile_shape::validate_identity(" ").is_err());
        assert!(crate::nm_client::profile_shape::validate_identity("").is_err());
        assert!(crate::nm_client::profile_shape::validate_eap_password("x").is_ok());
        assert!(crate::nm_client::profile_shape::validate_eap_password("").is_err());
        assert!(crate::nm_client::profile_shape::validate_eap_password("a b c").is_ok());
        assert!(crate::nm_client::profile_shape::validate_eap_password("bad\npw").is_err());
    }
    #[test]
    fn apply_eap_settings_converts_a_psk_profile() {
        use zbus::zvariant::OwnedValue;
        let enc = |v: Value<'_>| OwnedValue::try_from(v).unwrap();
        let mut map: HashMap<String, HashMap<String, OwnedValue>> = HashMap::new();
        map.insert(
            "connection".to_string(),
            HashMap::from([("id".to_string(), enc(Value::new("Home")))]),
        );
        map.insert(
            "802-11-wireless-security".to_string(),
            HashMap::from([
                ("key-mgmt".to_string(), enc(Value::new("wpa-psk"))),
                ("psk".to_string(), enc(Value::new("hunter2"))),
            ]),
        );
        let opts = crate::state::EnterpriseOptions::default();
        crate::nm_client::profile_shape::apply_eap_settings(
            &mut map,
            "alice",
            Some("s3cret!"),
            &opts,
            false,
        )
        .unwrap();
        let sec = &map["802-11-wireless-security"];
        assert!(!sec.contains_key("psk"));
        let eap = &map["802-1x"];
        assert!(eap.contains_key("identity"));
        assert!(eap.contains_key("phase2-auth"));
        assert!(map.contains_key("connection"));
    }
    #[test]
    fn enterprise_tls_profile_shape() {
        let mut opts = crate::state::EnterpriseOptions {
            method: "tls".to_string(),
            ca_mode: 2,
            ca_cert: Some(vec![1, 2, 3]),
            client_cert: Some(vec![4, 5]),
            private_key: Some(vec![6, 7, 8]),
            private_key_password: "keypw".into(),
            ..Default::default()
        };
        assert!(opts.validate().is_ok());
        let p = crate::nm_client::profile_shape::enterprise_profile("CorpNet", "alice", "", &opts);
        let eap = &p["802-1x"];
        assert!(!eap.contains_key("phase2-auth"));
        assert!(!eap.contains_key("password"));
        assert!(eap.contains_key("ca-cert"));
        assert!(eap.contains_key("client-cert"));
        assert!(eap.contains_key("private-key"));
        assert!(matches!(&eap["system-ca-certs"], Value::Bool(false)));
        opts.method = "peap".to_string();
        opts.ca_mode = 1;
        opts.ca_cert = None;
        let p =
            crate::nm_client::profile_shape::enterprise_profile("CorpNet", "alice", "pw", &opts);
        let eap = &p["802-1x"];
        assert!(matches!(&eap["phase2-auth"], Value::Str(s) if s.as_str() == "mschapv2"));
        assert!(matches!(&eap["system-ca-certs"], Value::Bool(false)));
        assert!(!eap.contains_key("ca-cert"));
        assert!(!eap.contains_key("client-cert"));
    }
    #[test]
    fn enterprise_options_validation() {
        let mut opts = crate::state::EnterpriseOptions::default();
        assert!(opts.validate().is_ok());
        opts.method = "bogus".to_string();
        assert!(opts.validate().is_err());
        opts.method = "tls".to_string();
        assert!(opts.validate().is_err());
        opts.method = "peap".to_string();
        opts.phase2_auth = "bogus".to_string();
        assert!(opts.validate().is_err());
        opts.phase2_auth = "mschapv2".to_string();
        opts.ca_mode = 2;
        assert!(opts.validate().is_err());
    }
    #[test]
    fn apply_eap_settings_clears_stale_tls_keys_for_peap() {
        use zbus::zvariant::OwnedValue;
        let enc = |v: Value<'_>| OwnedValue::try_from(v).unwrap();
        let mut map: HashMap<String, HashMap<String, OwnedValue>> = HashMap::new();
        map.insert(
            "802-1x".to_string(),
            HashMap::from([
                ("eap".to_string(), enc(Value::new(vec!["tls"]))),
                ("client-cert".to_string(), enc(Value::new(vec![9u8]))),
                ("identity".to_string(), enc(Value::new("old"))),
            ]),
        );
        let opts = crate::state::EnterpriseOptions::default();
        crate::nm_client::profile_shape::apply_eap_settings(&mut map, "alice", None, &opts, true)
            .unwrap();
        let eap = &map["802-1x"];
        assert!(!eap.contains_key("client-cert"));
        assert!(eap.contains_key("phase2-auth"));
        let wireless = &map["802-11-wireless"];
        assert!(matches!(&*wireless["hidden"], Value::Bool(true)));
    }
    #[test]
    fn psk_validation_rules() {
        assert!(validate_psk("12345678").is_ok());
        assert!(validate_psk("p".repeat(63).as_str()).is_ok());
        assert!(validate_psk("short").is_err());
        assert!(validate_psk(&"p".repeat(64)).is_err());
        assert!(validate_psk(" 1234567").is_err());
        assert!(validate_psk("1234567 ").is_err());
        assert!(validate_psk("1234\n567").is_err());
        assert!(validate_psk("").is_err());
    }
    #[test]
    fn reason_message_table() {
        assert_eq!(
            reason_message(Some(10), false, false).as_deref(),
            Some(MSG_WRONG_PASSWORD)
        );
        assert_eq!(
            reason_message(Some(10), false, true).as_deref(),
            Some(crate::state::MSG_WRONG_ENTERPRISE)
        );
        assert_eq!(
            reason_message(None, true, true).as_deref(),
            Some(crate::state::MSG_WRONG_ENTERPRISE)
        );
        assert_eq!(
            reason_message(Some(9), false, false).as_deref(),
            Some("Password required")
        );
        assert_eq!(
            reason_message(Some(6), false, false).as_deref(),
            Some("Connection timed out")
        );
        assert_eq!(
            reason_message(Some(7), false, false).as_deref(),
            Some("Connection timed out")
        );
        assert_eq!(
            reason_message(Some(12), false, false).as_deref(),
            Some("A required service or dependency failed")
        );
        assert_eq!(
            reason_message(Some(11), false, false).as_deref(),
            Some("Connection disappeared; try again")
        );
        assert_eq!(reason_message(Some(2), false, false), None);
        assert_eq!(
            reason_message(Some(99), false, false).as_deref(),
            Some(MSG_FAILED)
        );
    }

    #[test]
    fn rollback_target_skips_the_target_itself() {
        let mk = || PrevWifi {
            profile: root_path().unwrap(),
            ssid: "Home".into(),
        };
        assert!(rollback_target(Some(mk()), &Ssid::from("Home")).is_none());
        let kept = rollback_target(Some(mk()), &Ssid::from("Cafe"));
        assert_eq!(
            kept.map(|p| p.ssid.as_str().to_string()),
            Some("Home".to_string())
        );
        assert!(rollback_target(None, &Ssid::from("Home")).is_none());
    }

    #[test]
    fn apply_clears_stale_keys_and_hidden() {
        use zbus::zvariant::OwnedValue;
        let enc = |v: Value<'_>| OwnedValue::try_from(v).unwrap();
        let mut map: HashMap<String, HashMap<String, OwnedValue>> = HashMap::new();
        map.insert(
            "802-1x".to_string(),
            HashMap::from([
                ("identity".to_string(), enc(Value::new("old"))),
                ("password".to_string(), enc(Value::new("oldpw"))),
                ("subject-match".to_string(), enc(Value::new("CN=x"))),
                ("pin".to_string(), enc(Value::new("1234"))),
                ("phase1-auth".to_string(), enc(Value::new("tls"))),
            ]),
        );
        map.insert(
            "802-11-wireless".to_string(),
            HashMap::from([("hidden".to_string(), enc(Value::new(true)))]),
        );
        map.insert(
            "802-11-wireless-security".to_string(),
            HashMap::from([
                ("wep-key0".to_string(), enc(Value::new("abcde"))),
                ("auth-alg".to_string(), enc(Value::new("open"))),
                ("psk".to_string(), enc(Value::new("hunter2"))),
            ]),
        );
        let opts = crate::state::EnterpriseOptions::default();
        crate::nm_client::profile_shape::apply_eap_settings(&mut map, "alice", None, &opts, false)
            .unwrap();
        let eap = &map["802-1x"];
        assert!(!eap.contains_key("subject-match"));
        assert!(!eap.contains_key("pin"));
        assert!(!eap.contains_key("phase1-auth"));
        assert!(!eap.contains_key("password"));
        assert_eq!(
            match &*eap["identity"] {
                Value::Str(s) => Some(s.as_str()),
                _ => None,
            },
            Some("alice")
        );
        assert!(!map["802-11-wireless"].contains_key("hidden"));
        let sec = &map["802-11-wireless-security"];
        assert!(!sec.contains_key("wep-key0"));
        assert!(!sec.contains_key("auth-alg"));
        assert!(!sec.contains_key("psk"));
    }

    #[test]
    fn psk_validation_accepts_64_hex() {
        assert!(validate_psk(&"ab".repeat(32)).is_ok());
        assert!(validate_psk(&format!("{}x", "ab".repeat(32))).is_err());
    }
}
