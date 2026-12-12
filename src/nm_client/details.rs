use super::NmClient;
use super::uncached_proxy;
use crate::state::{HotspotInfo, Secret, Ssid, WiredInfo};
use anyhow::Result;
use zbus::zvariant::OwnedObjectPath;
pub struct ActiveNet {
    pub iface: Option<String>,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub bssid: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    pub freq_mhz: Option<u32>,
}
pub async fn active_details(client: &NmClient, wifi_path: Option<OwnedObjectPath>) -> ActiveNet {
    let Some(wifi) = wifi_path else {
        return ActiveNet {
            iface: None,
            ipv4: None,
            ipv6: None,
            bssid: None,
            bitrate_kbps: None,
            gateway: None,
            dns: Vec::new(),
            freq_mhz: None,
        };
    };
    let Some(dev) = uncached_proxy!(
        rusty_network_manager::DeviceProxy,
        client.system_conn(),
        wifi.clone()
    ) else {
        return ActiveNet {
            iface: None,
            ipv4: None,
            ipv6: None,
            bssid: None,
            bitrate_kbps: None,
            gateway: None,
            dns: Vec::new(),
            freq_mhz: None,
        };
    };
    let iface = dev.interface().await.ok();
    let ip_path = dev.ip4_config().await.ok().filter(|p| p.as_str() != "/");
    let ip4_proxy = match ip_path {
        Some(p) => uncached_proxy!(
            rusty_network_manager::IP4ConfigProxy,
            client.system_conn(),
            p
        ),
        None => None,
    };
    let ipv4 = match ip4_proxy.as_ref() {
        Some(proxy) => read_first_address(proxy).await,
        None => None,
    };
    let mut gateway = match ip4_proxy.as_ref() {
        Some(proxy) => read_gateway(proxy).await,
        None => None,
    };
    let mut dns = match ip4_proxy.as_ref() {
        Some(proxy) => read_dns(proxy).await,
        None => Vec::new(),
    };
    let ip6_path = dev.ip6_config().await.ok().filter(|p| p.as_str() != "/");
    let ipv6 = match ip6_path.clone() {
        Some(p) => read_first_address6(client, &p).await,
        None => None,
    };
    if gateway.is_none()
        && let Some(p) = ip6_path.clone()
    {
        gateway = read_gateway6(client, &p).await;
    }
    if dns.is_empty()
        && let Some(p) = ip6_path
    {
        dns = read_dns6(client, &p).await;
    }
    let wireless = uncached_proxy!(
        rusty_network_manager::WirelessProxy,
        client.system_conn(),
        wifi
    );
    let mut bitrate = None;
    let mut ap_path = None;
    if let Some(w) = wireless.as_ref() {
        bitrate = w.bitrate().await.ok().filter(|b| *b > 0);
        ap_path = w.active_access_point().await.ok();
    }
    let mut freq_mhz = None;
    let mut bssid = None;
    if let Some(ap_path) = ap_path.filter(|p| p.as_str() != "/")
        && let Some(ap) = uncached_proxy!(
            rusty_network_manager::AccessPointProxy,
            client.system_conn(),
            ap_path
        )
    {
        freq_mhz = ap.frequency().await.ok();
        bssid = ap
            .hw_address()
            .await
            .ok()
            .filter(|s| !s.is_empty() && s != "00:00:00:00:00:00");
    }
    ActiveNet {
        iface,
        ipv4,
        ipv6,
        bssid,
        bitrate_kbps: bitrate,
        gateway,
        dns,
        freq_mhz,
    }
}
fn clean_dns(list: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for entry in list {
        let entry = entry.trim().to_string();
        if !entry.is_empty() && seen.insert(entry.clone()) {
            out.push(entry);
        }
    }
    out
}

fn pick_ipv6(candidates: &[String]) -> Option<String> {
    let parsed: Vec<std::net::Ipv6Addr> = candidates
        .iter()
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    parsed
        .iter()
        .find(|a| {
            !a.is_unicast_link_local()
                && !a.is_unique_local()
                && !a.is_loopback()
                && !a.is_unspecified()
        })
        .or_else(|| parsed.iter().find(|a| !a.is_unicast_link_local()))
        .or_else(|| parsed.first())
        .map(|a| a.to_string())
}

async fn read_first_address(proxy: &rusty_network_manager::IP4ConfigProxy<'_>) -> Option<String> {
    let data = match proxy.address_data().await {
        Ok(d) => d,
        Err(e) => {
            tracing::debug!("could not read IPv4 addresses: {e:#}");
            return None;
        }
    };
    let first = data.first()?;
    match &**first.get("address")? {
        zbus::zvariant::Value::Str(s) => Some(s.to_string()).filter(|s| !s.is_empty()),
        _ => None,
    }
}
async fn read_gateway(proxy: &rusty_network_manager::IP4ConfigProxy<'_>) -> Option<String> {
    match proxy.gateway().await {
        Ok(g) => Some(g).filter(|s| !s.is_empty() && s != "0.0.0.0"),
        Err(e) => {
            tracing::debug!("could not read IPv4 gateway: {e:#}");
            None
        }
    }
}
async fn read_dns(proxy: &rusty_network_manager::IP4ConfigProxy<'_>) -> Vec<String> {
    let data = match proxy.nameserver_data().await {
        Ok(d) => d,
        Err(e) => {
            tracing::debug!("could not read IPv4 nameservers: {e:#}");
            return Vec::new();
        }
    };
    clean_dns(
        data.iter()
            .filter_map(|ns| match &**ns.get("address")? {
                zbus::zvariant::Value::Str(s) => Some(s.to_string()),
                _ => None,
            })
            .collect(),
    )
}
async fn read_gateway6(client: &NmClient, path: &OwnedObjectPath) -> Option<String> {
    let proxy = uncached_proxy!(
        rusty_network_manager::IP6ConfigProxy,
        client.system_conn(),
        path.clone()
    )?;
    match proxy.gateway().await {
        Ok(g) => Some(g).filter(|s| !s.is_empty() && s != "::"),
        Err(e) => {
            tracing::debug!("could not read IPv6 gateway: {e:#}");
            None
        }
    }
}
async fn read_dns6(client: &NmClient, path: &OwnedObjectPath) -> Vec<String> {
    let Some(proxy) = uncached_proxy!(
        rusty_network_manager::IP6ConfigProxy,
        client.system_conn(),
        path.clone()
    ) else {
        return Vec::new();
    };
    match proxy.nameservers().await {
        Ok(servers) => clean_dns(
            servers
                .iter()
                .filter_map(|b| {
                    let arr: [u8; 16] = <[u8; 16]>::try_from(b.as_slice()).ok()?;
                    Some(std::net::Ipv6Addr::from(arr).to_string())
                })
                .collect(),
        ),
        Err(e) => {
            tracing::debug!("could not read IPv6 nameservers: {e:#}");
            Vec::new()
        }
    }
}

pub async fn wired_status(client: &NmClient) -> Option<WiredInfo> {
    use rusty_network_manager::ActiveProxy;
    for path in client.nm.active_connections().await.unwrap_or_default() {
        let Some(proxy) = uncached_proxy!(ActiveProxy, client.system_conn(), path.clone()) else {
            continue;
        };
        if proxy.type_().await.as_deref() != Ok("802-3-ethernet") {
            continue;
        }
        if proxy.state().await.unwrap_or(0) != 2 {
            continue;
        }
        let id = proxy.id().await.unwrap_or_else(|_| "Wired".into());
        let device_path = proxy
            .devices()
            .await
            .ok()
            .and_then(|d| d.into_iter().next());
        let mut iface = String::new();
        if let Some(dp) = device_path.clone()
            && let Some(dev) =
                uncached_proxy!(rusty_network_manager::DeviceProxy, client.system_conn(), dp)
            && let Ok(name) = dev.interface().await
        {
            iface = name;
        }
        let ip_path = proxy.ip4_config().await.ok().filter(|p| p.as_str() != "/");
        let ipv4 = match ip_path {
            Some(p) => {
                match uncached_proxy!(
                    rusty_network_manager::IP4ConfigProxy,
                    client.system_conn(),
                    p
                ) {
                    Some(ip4) => read_first_address(&ip4).await,
                    None => None,
                }
            }
            None => None,
        };
        let speed_mbps = device_speed(client, device_path).await;
        return Some(WiredInfo {
            id,
            iface,
            ipv4,
            speed_mbps,
        });
    }
    None
}
async fn device_speed(client: &NmClient, path: Option<OwnedObjectPath>) -> Option<u32> {
    use zbus::fdo::PropertiesProxy;
    use zbus::names::InterfaceName;
    let path = path?;
    let props = PropertiesProxy::builder(client.system_conn())
        .destination("org.freedesktop.NetworkManager")
        .ok()?
        .path(path)
        .ok()?
        .build()
        .await
        .ok()?;
    let all = props
        .get_all(InterfaceName::try_from("org.freedesktop.NetworkManager.Device").ok()?)
        .await
        .ok()?;
    match &**all.get("Speed")? {
        zbus::zvariant::Value::U32(v) => (*v > 0).then_some(*v),
        zbus::zvariant::Value::I32(v) => (*v > 0).then_some(*v as u32),
        _ => None,
    }
}

pub async fn hotspot_status(client: &NmClient) -> Result<Option<HotspotInfo>> {
    let mut active = super::active_hotspot_profile(client.system_conn()).await?;
    if active.is_none() && client.hotspot_expected().await.is_some() {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        active = super::active_hotspot_profile(client.system_conn()).await?;
    }
    if let Some((_profile, map)) = active {
        let mut from_map = map
            .get("802-11-wireless")
            .and_then(|w| w.get("ssid"))
            .and_then(super::bytes_to_ssid);
        let map_psk: Option<Secret> = map
            .get("802-11-wireless-security")
            .and_then(|w| w.get("psk"))
            .and_then(|v| match &**v {
                zbus::zvariant::Value::Str(s) => Some(s.to_string()),
                _ => None,
            })
            .map(Secret::from);
        let mut saved_psk: Option<String> = None;
        if (from_map.is_none() || map_psk.is_none())
            && let Ok(Some((saved, psk))) = client.saved_hotspot_config().await
        {
            if from_map.is_none() {
                from_map = Some(saved);
            }
            saved_psk = psk;
        }
        let ssid = Ssid::from(from_map.unwrap_or_else(|| {
            tracing::warn!("active hotspot profile has no readable SSID; using placeholder");
            "hotspot".into()
        }));
        let mut psk = map_psk.or_else(|| saved_psk.map(Secret::from));
        if let Some(p) = psk.as_deref() {
            client.remember_hotspot_psk(ssid.as_str(), p).await;
        } else if let Some(cached) = client.cached_hotspot_psk(ssid.as_str()).await {
            psk = Some(Secret::from(cached));
        }
        let secured = psk.is_some()
            || map
                .get("802-11-wireless-security")
                .and_then(|w| w.get("key-mgmt"))
                .is_some_and(
                    |v| matches!(&**v, zbus::zvariant::Value::Str(s) if s.as_str() != "none"),
                );
        return Ok(Some(HotspotInfo {
            secured,
            ssid,
            psk,
            active: true,
            shared_radio: client.active_wifi_snapshot().await.is_none(),
            pending: 0,
        }));
    }
    if client.hotspot_expected().await.is_some() {
        let actives = client.describe_wifi_actives().await;
        tracing::info!(?actives, "hotspot expected but active profile not found");
    }
    if let Ok(Some((ssid, psk))) = client.saved_hotspot_config().await {
        if let Some(p) = psk.as_deref() {
            client.remember_hotspot_psk(&ssid, p).await;
        }
        let mut psk = psk;
        if psk.is_none() {
            psk = client.cached_hotspot_psk(&ssid).await;
        }
        let secured = psk.is_some();
        return Ok(Some(HotspotInfo {
            secured,
            ssid: ssid.into(),
            psk: psk.map(Secret::from),
            active: false,
            shared_radio: false,
            pending: 0,
        }));
    }
    Ok(None)
}

async fn read_first_address6(client: &NmClient, path: &OwnedObjectPath) -> Option<String> {
    let proxy = uncached_proxy!(
        rusty_network_manager::IP6ConfigProxy,
        client.system_conn(),
        path.clone()
    )?;
    let data = match proxy.address_data().await {
        Ok(d) => d,
        Err(e) => {
            tracing::debug!("could not read IPv6 addresses: {e:#}");
            return None;
        }
    };
    let candidates: Vec<String> = data
        .iter()
        .filter_map(|entry| match entry.get("address").map(|v| &**v) {
            Some(zbus::zvariant::Value::Str(s)) => Some(s.to_string()),
            _ => None,
        })
        .collect();
    pick_ipv6(&candidates)
}

#[cfg(test)]
mod tests {
    use super::{clean_dns, pick_ipv6};

    #[test]
    fn pick_ipv6_prefers_global_and_canonicalizes() {
        assert_eq!(
            pick_ipv6(&["fe90::1".into(), "2001:db8::1".into()]).as_deref(),
            Some("2001:db8::1")
        );
        assert_eq!(
            pick_ipv6(&["2001:0DB8:0:0:0:0:0:1".into()]).as_deref(),
            Some("2001:db8::1")
        );
        assert_eq!(
            pick_ipv6(&["fd00::1".into(), "fe80::1".into()]).as_deref(),
            Some("fd00::1")
        );
        assert_eq!(pick_ipv6(&["fe80::1".into()]).as_deref(), Some("fe80::1"));
        assert_eq!(pick_ipv6(&[]), None);
        assert_eq!(pick_ipv6(&["not-an-ip".into()]), None);
    }

    #[test]
    fn clean_dns_dedups_and_drops_empties() {
        let input = vec![
            "8.8.8.8".to_string(),
            "8.8.8.8".to_string(),
            "".to_string(),
            " 1.1.1.1 ".to_string(),
            "9.9.9.9".to_string(),
        ];
        assert_eq!(
            clean_dns(input),
            vec![
                "8.8.8.8".to_string(),
                "1.1.1.1".to_string(),
                "9.9.9.9".to_string()
            ]
        );
    }
}
