use super::{get_settings, map_bounded};
use anyhow::{Context, Result};
use std::collections::HashMap;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
pub type SettingsMap = HashMap<String, HashMap<String, OwnedValue>>;
pub async fn wireless_profile_paths(conn: &zbus::Connection) -> Result<Vec<OwnedObjectPath>> {
    let settings = rusty_network_manager::SettingsProxy::new(conn)
        .await
        .context("could not list connection profiles")?;
    settings
        .list_connections()
        .await
        .context("could not list connection profiles")
}
pub async fn load_wireless_settings(
    conn: &zbus::Connection,
    paths: Vec<OwnedObjectPath>,
) -> Vec<(OwnedObjectPath, SettingsMap)> {
    map_bounded(paths, {
        let conn: zbus::Connection = (*conn).clone();
        move |path| {
            let conn = conn.clone();
            async move {
                match get_settings(&conn, &path).await {
                    Some(m) => Some((path, m)),
                    None => {
                        tracing::warn!(%path, "could not read profile settings");
                        None
                    }
                }
            }
        }
    })
    .await
    .into_iter()
    .flatten()
    .collect()
}
pub fn wireless_ssid(map: &SettingsMap) -> Option<String> {
    map.get("802-11-wireless")
        .and_then(|w| w.get("ssid"))
        .and_then(super::bytes_to_ssid)
}
pub fn is_hotspot_profile(map: &SettingsMap) -> bool {
    map.get("802-11-wireless")
        .and_then(|w| w.get("mode"))
        .map(|v| matches!(&**v, Value::Str(s) if s.as_str() == "ap"))
        .unwrap_or(false)
}
pub fn connection_timestamp(map: &SettingsMap) -> Option<u64> {
    map.get("connection")
        .and_then(|c| c.get("timestamp"))
        .and_then(|v| match &**v {
            Value::U64(t) => Some(*t),
            Value::I64(t) => u64::try_from(*t).ok(),
            Value::U32(t) => Some(*t as u64),
            Value::I32(t) => u64::try_from(*t).ok(),
            Value::U16(t) => Some(*t as u64),
            Value::I16(t) => u64::try_from(*t).ok(),
            _ => None,
        })
}
pub fn autoconnect_priority(map: &SettingsMap) -> i32 {
    map.get("connection")
        .and_then(|c| c.get("autoconnect-priority"))
        .and_then(|v| match &**v {
            Value::I32(p) => Some(*p),
            Value::U32(p) => i32::try_from(*p).ok(),
            Value::I64(p) => i32::try_from(*p).ok(),
            Value::U64(p) => i32::try_from(*p).ok(),
            Value::U16(p) => Some(*p as i32),
            Value::I16(p) => Some(*p as i32),
            _ => None,
        })
        .unwrap_or(0)
}
fn pick_saved_candidate(candidates: &[(OwnedObjectPath, u64, i32)]) -> Option<OwnedObjectPath> {
    candidates
        .iter()
        .max_by_key(|(_, ts, prio)| (*ts, *prio))
        .map(|(p, _, _)| p.clone())
}

pub async fn saved_profile_path(
    conn: &zbus::Connection,
    ssid: &str,
) -> Result<Option<OwnedObjectPath>> {
    let loaded = load_wireless_settings(conn, wireless_profile_paths(conn).await?).await;
    let mut candidates: Vec<(OwnedObjectPath, u64, i32)> = Vec::new();
    for (path, map) in loaded {
        if is_hotspot_profile(&map) || wireless_ssid(&map).as_deref() != Some(ssid) {
            continue;
        }
        if super::profile_unsaved(conn, &path).await != Some(false) {
            continue;
        }
        candidates.push((
            path,
            connection_timestamp(&map).unwrap_or(0),
            autoconnect_priority(&map),
        ));
    }
    Ok(pick_saved_candidate(&candidates))
}
pub fn is_our_hotspot_profile(map: &SettingsMap) -> bool {
    is_hotspot_profile(map)
        && map
            .get("connection")
            .and_then(|c| c.get("id"))
            .map(|v| matches!(&**v, Value::Str(s) if s.as_str() == super::hotspot::HOTSPOT_CONN_ID))
            .unwrap_or(false)
}
pub async fn hotspot_profile_path(conn: &zbus::Connection) -> Result<Option<OwnedObjectPath>> {
    let loaded = load_wireless_settings(conn, wireless_profile_paths(conn).await?).await;
    for (path, map) in loaded {
        if is_our_hotspot_profile(&map) {
            return Ok(Some(path));
        }
    }
    Ok(None)
}
pub async fn delete_all_hotspot_profiles_except(
    conn: &zbus::Connection,
    keep: &zbus::zvariant::OwnedObjectPath,
) {
    use rusty_network_manager::SettingsConnectionProxy;
    let Ok(paths) = wireless_profile_paths(conn).await else {
        tracing::warn!("could not list profiles for hotspot cleanup");
        return;
    };
    let loaded = load_wireless_settings(conn, paths).await;
    for (path, map) in loaded {
        if !is_our_hotspot_profile(&map) {
            continue;
        }
        if path == *keep {
            continue;
        }
        match super::uncached_proxy!(SettingsConnectionProxy, conn, path.clone()) {
            Some(proxy) => {
                if let Err(e) = proxy.delete().await {
                    tracing::warn!(%path, error = %e, "could not delete stale hotspot profile");
                }
            }
            None => {
                tracing::warn!(%path, "could not open stale hotspot profile for deletion");
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn v<T: Into<Value<'static>>>(t: T) -> OwnedValue {
        OwnedValue::try_from(t.into()).unwrap()
    }
    fn map() -> SettingsMap {
        HashMap::from([
            (
                "802-11-wireless".to_string(),
                HashMap::from([
                    ("ssid".to_string(), v(b"Home".to_vec())),
                    ("mode".to_string(), v("infrastructure")),
                ]),
            ),
            (
                "connection".to_string(),
                HashMap::from([("timestamp".to_string(), v(1234u64))]),
            ),
        ])
    }
    #[test]
    fn reads_ssid_and_mode() {
        let m = map();
        assert_eq!(wireless_ssid(&m).as_deref(), Some("Home"));
        assert!(!is_hotspot_profile(&m));
    }
    #[test]
    fn detects_hotspot_profile() {
        let mut m = map();
        m.get_mut("802-11-wireless")
            .unwrap()
            .insert("mode".to_string(), v("ap"));
        assert!(is_hotspot_profile(&m));
    }
    #[test]
    fn reads_autoconnect_priority() {
        let mut m = map();
        assert_eq!(
            autoconnect_priority(&m),
            0,
            "absent means NetworkManager default"
        );
        m.get_mut("connection")
            .unwrap()
            .insert("autoconnect-priority".to_string(), v(90i32));
        assert_eq!(autoconnect_priority(&m), 90);
    }
    #[test]
    fn priority_accepts_wide_integers() {
        let mut m = map();
        m.get_mut("connection")
            .unwrap()
            .insert("autoconnect-priority".to_string(), v(-5i64));
        assert_eq!(autoconnect_priority(&m), -5);
    }
    #[test]
    fn detects_our_hotspot_profile() {
        let mut m = map();
        m.get_mut("802-11-wireless")
            .unwrap()
            .insert("mode".to_string(), v("ap"));
        assert!(!is_our_hotspot_profile(&m));
        m.get_mut("connection")
            .unwrap()
            .insert("id".to_string(), v(super::super::hotspot::HOTSPOT_CONN_ID));
        assert!(is_our_hotspot_profile(&m));
        m.get_mut("802-11-wireless")
            .unwrap()
            .insert("mode".to_string(), v("infrastructure"));
        assert!(!is_our_hotspot_profile(&m));
    }
    fn path(n: u32) -> OwnedObjectPath {
        OwnedObjectPath::try_from(format!("/org/freedesktop/NetworkManager/Settings/{n}")).unwrap()
    }
    #[test]
    fn pick_saved_prefers_newest_then_priority() {
        let cands = vec![(path(1), 100, 0), (path(2), 200, 0), (path(3), 200, 50)];
        assert_eq!(pick_saved_candidate(&cands), Some(path(3)));
        let cands = vec![(path(1), 300, 0), (path(2), 200, 99)];
        assert_eq!(pick_saved_candidate(&cands), Some(path(1)));
        assert_eq!(pick_saved_candidate(&[]), None);
    }
    #[test]
    fn timestamp_and_priority_type_matrix() {
        let mut m = map();
        m.get_mut("connection")
            .unwrap()
            .insert("timestamp".to_string(), v(-5i64));
        assert_eq!(connection_timestamp(&m), None);
        m.get_mut("connection")
            .unwrap()
            .insert("timestamp".to_string(), v(1234u64));
        assert_eq!(connection_timestamp(&m), Some(1234));
        m.get_mut("connection")
            .unwrap()
            .insert("autoconnect-priority".to_string(), v(u64::MAX));
        assert_eq!(autoconnect_priority(&m), 0);
        m.get_mut("connection")
            .unwrap()
            .insert("autoconnect-priority".to_string(), v(-7i32));
        assert_eq!(autoconnect_priority(&m), -7);
    }
    #[test]
    fn missing_fields_are_safe() {
        let empty = SettingsMap::new();
        assert_eq!(wireless_ssid(&empty), None);
        assert!(!is_hotspot_profile(&empty));
        assert_eq!(autoconnect_priority(&empty), 0);
    }
}
