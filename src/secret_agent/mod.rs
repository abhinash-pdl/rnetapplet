use crate::state::{Secret, UiEvent};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, oneshot};
use zbus::fdo;
use zbus::zvariant::OwnedValue;
pub const AGENT_PATH: &str = "/org/freedesktop/NetworkManager/SecretAgent";
pub const AGENT_IDENTIFIER: &str = "dev.abhinash-pdl.rnetapplet";
pub const FLAG_REQUEST_NEW: u32 = 0x2;
pub const SECRET_TIMEOUT: Duration = Duration::from_secs(25);
pub const SETTING_WIRELESS_SECURITY: &str = "802-11-wireless-security";
pub const SETTING_802_1X: &str = "802-1x";
const MAX_PROVIDED_PATHS: usize = 16;
const MAX_PROVIDED_PER_PATH: usize = 4;
const MAX_WAITERS: usize = 16;

type SecretKey = (String, String);

struct Waiter {
    key: SecretKey,
    id: u64,
    tx: oneshot::Sender<Option<Secret>>,
}

#[derive(Default)]
struct Inner {
    provided: HashMap<SecretKey, Vec<Secret>>,
    provided_order: Vec<SecretKey>,
    waiters: Vec<Waiter>,
    served_psk: HashMap<String, Secret>,
    rejected: HashMap<String, u32>,
    next_id: u64,
}

fn sweep_dead(g: &mut Inner) {
    g.waiters.retain(|w| !w.tx.is_closed());
}

fn cap_served(g: &mut Inner) {
    while g.served_psk.len() > MAX_PROVIDED_PATHS
        && let Some(k) = g.served_psk.keys().next().cloned()
    {
        g.served_psk.remove(&k);
    }
    while g.rejected.len() > MAX_PROVIDED_PATHS
        && let Some(k) = g.rejected.keys().next().cloned()
    {
        g.rejected.remove(&k);
    }
}

#[derive(Default)]
pub struct SecretStore {
    inner: Mutex<Inner>,
}

pub enum WaitStart {
    Queued(Secret),
    Pending(PendingSecret),
}

pub struct PendingSecret {
    rx: Option<oneshot::Receiver<Option<Secret>>>,
    id: u64,
    store: Arc<SecretStore>,
}

impl PendingSecret {
    pub async fn resolve(&mut self) -> Option<Secret> {
        self.rx.take()?.await.ok().flatten()
    }
    pub async fn cancel(self) {
        let mut g = self.store.inner.lock().await;
        if let Some(pos) = g.waiters.iter().position(|w| w.id == self.id) {
            let w = g.waiters.remove(pos);
            let _ = w.tx.send(None);
        }
    }
}

impl SecretStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub async fn provide(&self, path: &str, setting: &str, psk: Secret) -> bool {
        let key = (path.to_string(), setting.to_string());
        let mut g = self.inner.lock().await;
        g.rejected.remove(path);
        sweep_dead(&mut g);
        let mut delivered = false;
        let mut i = 0;
        while i < g.waiters.len() {
            if g.waiters[i].key == key {
                let w = g.waiters.remove(i);
                if w.tx.send(Some(psk.clone())).is_ok() {
                    delivered = true;
                }
            } else {
                i += 1;
            }
        }
        if delivered {
            g.served_psk.insert(path.to_string(), psk);
            cap_served(&mut g);
            return true;
        }
        if !g.provided.contains_key(&key) {
            while g.provided.len() >= MAX_PROVIDED_PATHS {
                match g.provided_order.first() {
                    Some(oldest) if g.provided.contains_key(oldest) => {
                        let k = oldest.clone();
                        g.provided.remove(&k);
                    }
                    Some(_) => {
                        g.provided_order.remove(0);
                    }
                    None => break,
                }
            }
            g.provided_order.push(key.clone());
        }
        let slot = g.provided.entry(key).or_default();
        if slot.len() >= MAX_PROVIDED_PER_PATH {
            slot.remove(0);
        }
        slot.push(psk);
        false
    }

    pub async fn try_take(&self, path: &str, setting: &str) -> Option<Secret> {
        let key = (path.to_string(), setting.to_string());
        let mut g = self.inner.lock().await;
        let psk = g.provided.remove(&key)?.pop()?;
        g.served_psk.insert(path.to_string(), psk.clone());
        cap_served(&mut g);
        Some(psk)
    }

    pub async fn take_served_psk(&self, path: &str) -> Option<Secret> {
        self.inner.lock().await.served_psk.remove(path)
    }

    pub async fn note_rejected(&self, path: &str) {
        let mut g = self.inner.lock().await;
        if g.served_psk.contains_key(path) {
            *g.rejected.entry(path.to_string()).or_default() += 1;
            cap_served(&mut g);
        }
    }

    pub async fn rejected(&self, path: &str) -> bool {
        self.inner
            .lock()
            .await
            .rejected
            .get(path)
            .copied()
            .unwrap_or(0)
            > 0
    }

    pub async fn clear_served(&self, path: &str) {
        self.inner.lock().await.served_psk.remove(path);
    }

    pub async fn begin_wait(self: &Arc<Self>, path: &str, setting: &str) -> Result<WaitStart, ()> {
        let key = (path.to_string(), setting.to_string());
        let mut g = self.inner.lock().await;
        sweep_dead(&mut g);
        if let Some(mut queued) = g.provided.remove(&key)
            && let Some(psk) = queued.pop()
        {
            g.served_psk.insert(path.to_string(), psk.clone());
            cap_served(&mut g);
            return Ok(WaitStart::Queued(psk));
        }
        if g.waiters.len() >= MAX_WAITERS {
            return Err(());
        }
        let id = g.next_id;
        g.next_id += 1;
        let (tx, rx) = oneshot::channel();
        g.waiters.push(Waiter {
            key: key.clone(),
            id,
            tx,
        });
        Ok(WaitStart::Pending(PendingSecret {
            rx: Some(rx),
            id,
            store: self.clone(),
        }))
    }

    pub async fn forget_path(&self, path: &str) {
        let mut g = self.inner.lock().await;
        g.provided.retain(|k, _| k.0 != path);
        g.served_psk.remove(path);
        g.rejected.remove(path);
        g.waiters.retain(|w| w.key.0 != path);
    }

    pub async fn cancel_path(&self, path: &str, setting: &str) {
        let key = (path.to_string(), setting.to_string());
        let mut g = self.inner.lock().await;
        let mut i = 0;
        while i < g.waiters.len() {
            if g.waiters[i].key == key {
                let w = g.waiters.remove(i);
                let _ = w.tx.send(None);
            } else {
                i += 1;
            }
        }
    }
}
pub fn extract_ssid(connection: &HashMap<String, HashMap<String, OwnedValue>>) -> Option<String> {
    let ssid_val = connection
        .get("802-11-wireless")
        .and_then(|w| w.get("ssid"))?;
    let bytes: Vec<u8> = match &**ssid_val {
        zbus::zvariant::Value::Array(arr) => arr
            .iter()
            .map(|v| u8::try_from(v).ok())
            .collect::<Option<Vec<u8>>>()?,
        _ => return None,
    };
    crate::nm_client::aps::decode_ssid(&bytes)
}
const NO_SECRETS_AVAILABLE: &str =
    "org.freedesktop.NetworkManager.SecretAgent.Error.NoSecretsAvailable";

fn defer_to_other_agents(reason: &str) -> fdo::Error {
    tracing::debug!(reason, "deferring secret to other agents");
    let named = zbus::names::OwnedErrorName::try_from(NO_SECRETS_AVAILABLE)
        .ok()
        .and_then(|name| {
            zbus::Message::method_call("/", "rnetapplet")
                .ok()
                .and_then(|b| b.build(&()).ok())
                .map(|msg| {
                    fdo::Error::from(zbus::Error::MethodError(
                        name,
                        Some(reason.to_string()),
                        msg,
                    ))
                })
        });
    named.unwrap_or_else(|| fdo::Error::Failed(reason.to_string()))
}

pub fn extract_psk(connection: &HashMap<String, HashMap<String, OwnedValue>>) -> Option<String> {
    connection
        .get("802-11-wireless-security")
        .and_then(|sec| sec.get("psk"))
        .and_then(|v| match &**v {
            zbus::zvariant::Value::Str(s) => Some(s.to_string()),
            _ => None,
        })
}

pub fn extract_eap_password(
    connection: &HashMap<String, HashMap<String, OwnedValue>>,
) -> Option<String> {
    connection
        .get("802-1x")
        .and_then(|sec| sec.get("password"))
        .and_then(|v| match &**v {
            zbus::zvariant::Value::Str(s) => Some(s.to_string()),
            _ => None,
        })
}

pub fn extract_identity(
    connection: &HashMap<String, HashMap<String, OwnedValue>>,
) -> Option<String> {
    connection
        .get("802-1x")
        .and_then(|sec| sec.get("identity"))
        .and_then(|v| match &**v {
            zbus::zvariant::Value::Str(s) => Some(s.to_string()),
            _ => None,
        })
}

fn eap_secrets_map_for(
    hints: &[String],
    password: &str,
) -> fdo::Result<HashMap<String, HashMap<String, OwnedValue>>> {
    let keys: Vec<&str> = hints
        .iter()
        .map(|h| h.as_str())
        .filter(|h| matches!(*h, "password" | "private-key-password"))
        .collect();
    let keys = if keys.is_empty() {
        vec!["password"]
    } else {
        keys
    };
    let mut inner = HashMap::new();
    for key in keys {
        let pw = OwnedValue::try_from(zbus::zvariant::Value::new(password))
            .map_err(|e| fdo::Error::Failed(format!("cannot encode EAP password for NM: {e}")))?;
        inner.insert(key.to_string(), pw);
    }
    let mut sec = HashMap::new();
    sec.insert("802-1x".to_string(), inner);
    Ok(sec)
}

fn secrets_map(psk: &str) -> fdo::Result<HashMap<String, HashMap<String, OwnedValue>>> {
    let psk = OwnedValue::try_from(zbus::zvariant::Value::new(psk))
        .map_err(|e| fdo::Error::Failed(format!("cannot encode PSK for NM: {e}")))?;
    let mut sec = HashMap::new();
    sec.insert(
        "802-11-wireless-security".to_string(),
        HashMap::from([("psk".to_string(), psk)]),
    );
    Ok(sec)
}
pub struct SecretAgentImpl {
    store: Arc<SecretStore>,
    events: async_channel::Sender<UiEvent>,
}
#[zbus::interface(name = "org.freedesktop.NetworkManager.SecretAgent")]
impl SecretAgentImpl {
    async fn get_secrets(
        &self,
        connection: HashMap<String, HashMap<String, OwnedValue>>,
        connection_path: zbus::zvariant::OwnedObjectPath,
        setting_name: String,
        hints: Vec<String>,
        flags: u32,
    ) -> fdo::Result<HashMap<String, HashMap<String, OwnedValue>>> {
        let path = connection_path.to_string();
        let request_new = flags & FLAG_REQUEST_NEW != 0;
        let enterprise = setting_name == SETTING_802_1X;
        if setting_name != SETTING_WIRELESS_SECURITY && !enterprise {
            return Err(defer_to_other_agents("not a Wi-Fi security setting"));
        }
        if request_new {
            self.store.note_rejected(&path).await;
        }
        let cached = if request_new {
            None
        } else {
            self.store.try_take(&path, &setting_name).await
        };
        if let Some(psk) = cached {
            let ssid = extract_ssid(&connection).unwrap_or_default();
            tracing::info!(%ssid, %setting_name, "served stored secret");
            return if enterprise {
                eap_secrets_map_for(&hints, psk.as_str())
            } else {
                secrets_map(psk.as_str())
            };
        }
        let Some(ssid) = extract_ssid(&connection) else {
            return Err(defer_to_other_agents("no 802-11-wireless.ssid in request"));
        };
        tracing::info!(%ssid, %setting_name, flags, "SecretAgent GetSecrets");
        if !request_new {
            return Err(defer_to_other_agents("secret not held by this agent"));
        }
        let mut pending = match self.store.begin_wait(&path, &setting_name).await {
            Ok(WaitStart::Queued(psk)) => {
                return if enterprise {
                    eap_secrets_map_for(&hints, psk.as_str())
                } else {
                    secrets_map(psk.as_str())
                };
            }
            Ok(WaitStart::Pending(p)) => p,
            Err(()) => {
                return Err(fdo::Error::Failed("secret request cancelled".into()));
            }
        };
        let event = if enterprise {
            UiEvent::EnterpriseSecretsNeeded {
                ssid: ssid.clone().into(),
                path: path.clone(),
                request_new,
                identity: extract_identity(&connection),
            }
        } else {
            UiEvent::SecretsNeeded {
                ssid: ssid.clone().into(),
                path: path.clone(),
                request_new,
            }
        };
        match self.events.try_send(event) {
            Ok(()) => {}
            Err(async_channel::TrySendError::Full(_)) => {
                pending.cancel().await;
                tracing::warn!(%ssid, "UI channel busy; cancelling secret request");
                return Err(fdo::Error::Failed("UI channel busy".into()));
            }
            Err(async_channel::TrySendError::Closed(_)) => {
                pending.cancel().await;
                return Err(defer_to_other_agents("UI unavailable"));
            }
        }
        match tokio::time::timeout(SECRET_TIMEOUT, pending.resolve()).await {
            Ok(Some(psk)) => {
                if enterprise {
                    eap_secrets_map_for(&hints, psk.as_str())
                } else {
                    secrets_map(psk.as_str())
                }
            }
            Ok(None) => Err(fdo::Error::Failed("secret request cancelled".into())),
            Err(_) => {
                pending.cancel().await;
                Err(fdo::Error::Failed("timed out waiting for password".into()))
            }
        }
    }
    async fn cancel_get_secrets(
        &self,
        connection_path: zbus::zvariant::OwnedObjectPath,
        setting_name: String,
    ) -> fdo::Result<()> {
        tracing::debug!(%connection_path, %setting_name, "SecretAgent CancelGetSecrets");
        self.store
            .cancel_path(&connection_path.to_string(), &setting_name)
            .await;
        Ok(())
    }
    async fn save_secrets(
        &self,
        connection: HashMap<String, HashMap<String, OwnedValue>>,
        connection_path: zbus::zvariant::OwnedObjectPath,
    ) -> fdo::Result<()> {
        let (psk, setting) = if let Some(psk) = extract_psk(&connection) {
            (psk, SETTING_WIRELESS_SECURITY)
        } else if let Some(psk) = extract_eap_password(&connection) {
            (psk, SETTING_802_1X)
        } else {
            tracing::debug!(%connection_path, "SaveSecrets without a secret");
            return Ok(());
        };
        self.store
            .provide(
                &connection_path.to_string(),
                setting,
                Secret::from(psk.as_str()),
            )
            .await;
        tracing::debug!(%connection_path, "SaveSecrets kept for this session");
        Ok(())
    }
    async fn delete_secrets(
        &self,
        _connection: HashMap<String, HashMap<String, OwnedValue>>,
        connection_path: zbus::zvariant::OwnedObjectPath,
    ) -> fdo::Result<()> {
        let path = connection_path.to_string();
        self.store.forget_path(&path).await;
        tracing::debug!(%connection_path, "DeleteSecrets dropped cached secret");
        Ok(())
    }
}
pub async fn register(
    client: &crate::nm_client::NmClient,
    store: Arc<SecretStore>,
    events: async_channel::Sender<UiEvent>,
) -> anyhow::Result<()> {
    static PLACED: AtomicBool = AtomicBool::new(false);
    if !PLACED.load(Ordering::SeqCst) {
        let agent = SecretAgentImpl { store, events };
        client
            .system_conn()
            .object_server()
            .at(AGENT_PATH, agent)
            .await?;
        PLACED.store(true, Ordering::SeqCst);
    }
    let mgr = rusty_network_manager::AgentManagerProxy::new(client.system_conn()).await?;
    mgr.register_with_capabilities(AGENT_IDENTIFIER, 0).await?;
    tracing::info!("SecretAgent registered with NetworkManager");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn ssid_map(ssid: &[u8]) -> HashMap<String, HashMap<String, OwnedValue>> {
        let arr = zbus::zvariant::Value::new(ssid.to_vec());
        HashMap::from([(
            "802-11-wireless".to_string(),
            HashMap::from([("ssid".to_string(), OwnedValue::try_from(arr).unwrap())]),
        )])
    }
    #[test]
    fn extracts_ssid_bytes() {
        assert_eq!(extract_ssid(&ssid_map(b"Home")), Some("Home".into()));
        assert_eq!(extract_ssid(&HashMap::new()), None);
    }
    fn psk_map(psk: &str) -> HashMap<String, HashMap<String, OwnedValue>> {
        let v = OwnedValue::try_from(zbus::zvariant::Value::new(psk.to_string())).unwrap();
        HashMap::from([(
            "802-11-wireless-security".to_string(),
            HashMap::from([("psk".to_string(), v)]),
        )])
    }

    #[test]
    fn extracts_psk_string() {
        assert_eq!(extract_psk(&psk_map("hunter2")).as_deref(), Some("hunter2"));
        assert_eq!(extract_psk(&HashMap::new()), None);
    }

    #[test]
    fn deferral_carries_nm_error_name() {
        let err = defer_to_other_agents("not ours");
        let name = match &err {
            fdo::Error::ZBus(zbus::Error::MethodError(name, _, _)) => name.to_string(),
            _ => panic!("expected a named method error, got {err:?}"),
        };
        assert_eq!(name, NO_SECRETS_AVAILABLE);
    }

    #[tokio::test]
    async fn forget_path_drops_secret_and_waiters() {
        let s = SecretStore::new();
        s.provide("/c/1", SETTING_WIRELESS_SECURITY, Secret::from("pw1"))
            .await;
        s.forget_path("/c/1").await;
        assert_eq!(s.try_take("/c/1", SETTING_WIRELESS_SECURITY).await, None);
    }

    #[test]
    fn secrets_map_shape() {
        let m = secrets_map("hunter2").expect("test map");
        assert!(m.contains_key("802-11-wireless-security"));
        assert!(m["802-11-wireless-security"].contains_key("psk"));
    }

    fn eap_map(identity: &str, password: &str) -> HashMap<String, HashMap<String, OwnedValue>> {
        let id = OwnedValue::try_from(zbus::zvariant::Value::new(identity.to_string())).unwrap();
        let pw = OwnedValue::try_from(zbus::zvariant::Value::new(password.to_string())).unwrap();
        HashMap::from([(
            "802-1x".to_string(),
            HashMap::from([("identity".to_string(), id), ("password".to_string(), pw)]),
        )])
    }

    #[test]
    fn extracts_eap_password_and_identity() {
        let m = eap_map("alice@corp.example", "s3cret!");
        assert_eq!(extract_eap_password(&m).as_deref(), Some("s3cret!"));
        assert_eq!(extract_identity(&m).as_deref(), Some("alice@corp.example"));
        assert_eq!(extract_eap_password(&psk_map("hunter2")), None);
        assert_eq!(extract_identity(&HashMap::new()), None);
    }

    #[test]
    fn eap_secrets_map_for_hints() {
        let m = eap_secrets_map_for(&["private-key-password".to_string()], "keypw").unwrap();
        assert!(m["802-1x"].contains_key("private-key-password"));
        assert!(!m["802-1x"].contains_key("password"));
        let m2 = eap_secrets_map_for(&[], "pw").unwrap();
        assert!(m2["802-1x"].contains_key("password"));
        let m3 = eap_secrets_map_for(&["something-else".to_string()], "pw").unwrap();
        assert!(m3["802-1x"].contains_key("password"));
    }

    #[test]
    fn eap_both_hints_share_one_password() {
        let m = eap_secrets_map_for(
            &["password".to_string(), "private-key-password".to_string()],
            "pw",
        )
        .unwrap();
        assert!(m["802-1x"].contains_key("password"));
        assert!(m["802-1x"].contains_key("private-key-password"));
    }

    #[test]
    fn eap_secrets_map_shape() {
        let m = eap_secrets_map_for(&["password".to_string()], "s3cret!").expect("test map");
        assert!(m.contains_key("802-1x"));
        assert!(m["802-1x"].contains_key("password"));
        assert!(!m["802-1x"].contains_key("psk"));
    }
    #[tokio::test]
    async fn clear_served_drops_consumption_proof() {
        let s = SecretStore::new();
        s.provide("/c/3", SETTING_WIRELESS_SECURITY, Secret::from("pw3"))
            .await;
        assert_eq!(
            s.try_take("/c/3", SETTING_WIRELESS_SECURITY)
                .await
                .as_deref(),
            Some("pw3")
        );
        s.clear_served("/c/3").await;
        assert!(s.take_served_psk("/c/3").await.is_none());
    }
    #[tokio::test]
    async fn rejection_tracks_only_served_secrets() {
        let s = SecretStore::new();
        s.note_rejected("/c/9").await;
        assert!(!s.rejected("/c/9").await);
        s.provide("/c/9", SETTING_WIRELESS_SECURITY, Secret::from("pw9"))
            .await;
        assert_eq!(
            s.try_take("/c/9", SETTING_WIRELESS_SECURITY)
                .await
                .as_deref(),
            Some("pw9")
        );
        s.note_rejected("/c/9").await;
        assert!(s.rejected("/c/9").await);
        s.provide("/c/9", SETTING_WIRELESS_SECURITY, Secret::from("pw9b"))
            .await;
        assert!(!s.rejected("/c/9").await);
    }
    #[tokio::test]
    async fn take_reports_consumed_secret_value_once() {
        let s = SecretStore::new();
        assert!(s.take_served_psk("/c/1").await.is_none());
        s.provide("/c/1", SETTING_WIRELESS_SECURITY, Secret::from("pw1"))
            .await;
        assert!(s.take_served_psk("/c/1").await.is_none());
        assert_eq!(
            s.try_take("/c/1", SETTING_WIRELESS_SECURITY)
                .await
                .as_deref(),
            Some("pw1")
        );
        assert_eq!(s.take_served_psk("/c/1").await.as_deref(), Some("pw1"));
        assert!(s.take_served_psk("/c/1").await.is_none());
    }
    #[tokio::test]
    async fn wait_success_marks_path_served() {
        let s = SecretStore::new();
        let s2 = s.clone();
        let waiter = tokio::spawn(async move {
            match s2.begin_wait("/c/2", SETTING_WIRELESS_SECURITY).await {
                Ok(WaitStart::Pending(mut p)) => p.resolve().await,
                _ => None,
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        s.provide("/c/2", SETTING_WIRELESS_SECURITY, Secret::from("pw2"))
            .await;
        assert_eq!(waiter.await.unwrap().as_deref(), Some("pw2"));
        assert_eq!(s.take_served_psk("/c/2").await.as_deref(), Some("pw2"));
    }
    #[tokio::test]
    async fn wait_then_provide_resolves() {
        let s = SecretStore::new();
        let s2 = s.clone();
        let waiter = tokio::spawn(async move {
            match s2.begin_wait("/c/1", SETTING_WIRELESS_SECURITY).await {
                Ok(WaitStart::Pending(mut p)) => p.resolve().await,
                _ => None,
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        s.provide("/c/1", SETTING_WIRELESS_SECURITY, Secret::from("pw2"))
            .await;
        assert_eq!(waiter.await.unwrap().as_deref(), Some("pw2"));
    }
    #[tokio::test]
    async fn cancel_path_drops_waiter() {
        let s = SecretStore::new();
        let s2 = s.clone();
        let waiter = tokio::spawn(async move {
            match s2.begin_wait("/c/9", SETTING_WIRELESS_SECURITY).await {
                Ok(WaitStart::Pending(mut p)) => p.resolve().await,
                _ => None,
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        s.cancel_path("/c/9", SETTING_WIRELESS_SECURITY).await;
        assert_eq!(waiter.await.unwrap(), None);
    }

    #[tokio::test]
    async fn forget_path_resolves_a_live_waiter() {
        let s = SecretStore::new();
        let s2 = s.clone();
        let waiter = tokio::spawn(async move {
            match s2.begin_wait("/c/7", SETTING_WIRELESS_SECURITY).await {
                Ok(WaitStart::Pending(mut p)) => p.resolve().await,
                _ => None,
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        s.forget_path("/c/7").await;
        assert_eq!(
            waiter.await.unwrap(),
            None,
            "forget must never leave NM blocked"
        );
    }

    #[tokio::test]
    async fn waiters_are_setting_scoped() {
        let s = SecretStore::new();
        let s2 = s.clone();
        let waiter = tokio::spawn(async move {
            match s2.begin_wait("/c/5", SETTING_802_1X).await {
                Ok(WaitStart::Pending(mut p)) => p.resolve().await,
                _ => None,
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(
            !s.provide("/c/5", SETTING_WIRELESS_SECURITY, Secret::from("pw-psk"))
                .await
        );
        assert!(!waiter.is_finished());
        assert!(
            s.provide("/c/5", SETTING_802_1X, Secret::from("pw-eap"))
                .await
        );
        assert_eq!(waiter.await.unwrap().as_deref(), Some("pw-eap"));
    }

    #[tokio::test]
    async fn dead_waiters_are_swept_and_provide_queues() {
        let s = SecretStore::new();
        let s2 = s.clone();
        let waiter = tokio::spawn(async move {
            match s2.begin_wait("/c/6", SETTING_WIRELESS_SECURITY).await {
                Ok(WaitStart::Pending(p)) => {
                    drop(p);
                    None::<Secret>
                }
                _ => None::<Secret>,
            }
        });
        let _ = waiter.await;
        assert!(
            !s.provide("/c/6", SETTING_WIRELESS_SECURITY, Secret::from("pw6"))
                .await
        );
        assert_eq!(
            s.try_take("/c/6", SETTING_WIRELESS_SECURITY)
                .await
                .as_deref(),
            Some("pw6")
        );
    }

    #[tokio::test]
    async fn forget_clears_rejected() {
        let s = SecretStore::new();
        s.provide("/c/8", SETTING_WIRELESS_SECURITY, Secret::from("pw8"))
            .await;
        assert_eq!(
            s.try_take("/c/8", SETTING_WIRELESS_SECURITY)
                .await
                .as_deref(),
            Some("pw8")
        );
        s.note_rejected("/c/8").await;
        assert!(s.rejected("/c/8").await);
        s.forget_path("/c/8").await;
        assert!(!s.rejected("/c/8").await);
    }

    #[tokio::test]
    async fn try_take_drains_older_queued_secrets() {
        let s = SecretStore::new();
        s.provide("/c/4", SETTING_WIRELESS_SECURITY, Secret::from("old"))
            .await;
        s.provide("/c/4", SETTING_WIRELESS_SECURITY, Secret::from("new"))
            .await;
        assert_eq!(
            s.try_take("/c/4", SETTING_WIRELESS_SECURITY)
                .await
                .as_deref(),
            Some("new")
        );
        assert_eq!(s.try_take("/c/4", SETTING_WIRELESS_SECURITY).await, None);
    }

    #[tokio::test]
    async fn sibling_cancel_leaves_other_waiter() {
        let s = SecretStore::new();
        let s2 = s.clone();
        let waiter = tokio::spawn(async move {
            match s2.begin_wait("/c/11", SETTING_802_1X).await {
                Ok(WaitStart::Pending(mut p)) => p.resolve().await,
                _ => None,
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        s.cancel_path("/c/11", SETTING_WIRELESS_SECURITY).await;
        assert!(!waiter.is_finished());
        assert!(
            s.provide("/c/11", SETTING_802_1X, Secret::from("pw-eap"))
                .await
        );
        assert_eq!(waiter.await.unwrap().as_deref(), Some("pw-eap"));
    }
}
