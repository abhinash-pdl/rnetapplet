use std::collections::HashMap;

use anyhow::{Context, Result};
use zbus::zvariant::Value;

pub fn open_profile<'a>(ssid: &'a str) -> HashMap<&'a str, HashMap<&'a str, Value<'a>>> {
    let mut outer: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
    let mut connection = HashMap::new();
    connection.insert("id", Value::new(ssid));
    connection.insert("type", Value::new("802-11-wireless"));
    connection.insert("autoconnect", Value::new(true));
    outer.insert("connection", connection);
    let mut wireless = HashMap::new();
    wireless.insert("ssid", Value::new(ssid.as_bytes()));
    wireless.insert("mode", Value::new("infrastructure"));
    outer.insert("802-11-wireless", wireless);
    let mut ipv4 = HashMap::new();
    ipv4.insert("method", Value::new("auto"));
    outer.insert("ipv4", ipv4);
    let mut ipv6 = HashMap::new();
    ipv6.insert("method", Value::new("auto"));
    outer.insert("ipv6", ipv6);
    outer
}
pub fn secure_profile<'a>(
    ssid: &'a str,
    psk: &'a str,
) -> HashMap<&'a str, HashMap<&'a str, Value<'a>>> {
    let mut outer = open_profile(ssid);
    let mut sec = HashMap::new();
    sec.insert("key-mgmt", Value::new("wpa-psk"));
    sec.insert("psk", Value::new(psk));
    outer.insert("802-11-wireless-security", sec);
    outer
}
pub fn enterprise_profile<'a>(
    ssid: &'a str,
    identity: &'a str,
    password: &'a str,
    opts: &'a crate::state::EnterpriseOptions,
) -> HashMap<&'a str, HashMap<&'a str, Value<'a>>> {
    let mut outer = open_profile(ssid);
    let mut sec = HashMap::new();
    sec.insert("key-mgmt", Value::new("wpa-eap"));
    outer.insert("802-11-wireless-security", sec);
    let method: &'a str = match opts.method.trim().to_ascii_lowercase().as_str() {
        "ttls" => "ttls",
        "tls" => "tls",
        "fast" => "fast",
        _ => "peap",
    };
    let mut eap = HashMap::new();
    eap.insert("eap", Value::new(vec![method]));
    if !opts.is_tls() {
        let phase2 = opts.phase2_auth.trim().to_lowercase();
        eap.insert(
            "phase2-auth",
            Value::new(if phase2.is_empty() {
                "mschapv2".to_string()
            } else {
                phase2
            }),
        );
    }
    if !identity.trim().is_empty() {
        eap.insert("identity", Value::new(identity.trim()));
    }
    if !password.is_empty() {
        eap.insert("password", Value::new(password));
    }
    if !opts.anonymous_identity.trim().is_empty() {
        eap.insert(
            "anonymous-identity",
            Value::new(opts.anonymous_identity.trim()),
        );
    }
    if !opts.domain_suffix.trim().is_empty() {
        eap.insert("domain-suffix-match", Value::new(opts.domain_suffix.trim()));
    }
    match opts.ca_mode {
        1 => {
            eap.insert("system-ca-certs", Value::new(false));
        }
        2 => {
            if let Some(bytes) = &opts.ca_cert {
                eap.insert("ca-cert", Value::new(bytes.clone()));
            }
            eap.insert("system-ca-certs", Value::new(false));
        }
        _ => {}
    }
    if opts.is_tls() {
        if let Some(bytes) = &opts.client_cert {
            eap.insert("client-cert", Value::new(bytes.clone()));
        }
        if let Some(bytes) = &opts.private_key {
            eap.insert("private-key", Value::new(bytes.clone()));
        }
        if !opts.private_key_password.as_str().is_empty() {
            eap.insert(
                "private-key-password",
                Value::new(opts.private_key_password.as_str()),
            );
        }
    }
    outer.insert("802-1x", eap);
    outer
}

pub fn validate_eap_password(password: &str) -> Result<()> {
    if password.is_empty() {
        anyhow::bail!("password is required");
    }
    if password.len() > 255 {
        anyhow::bail!("password is too long");
    }
    if password.chars().any(|c| c.is_control()) {
        anyhow::bail!("password cannot contain control characters");
    }
    Ok(())
}

pub fn validate_identity(identity: &str) -> Result<()> {
    let identity = identity.trim();
    if identity.is_empty() {
        anyhow::bail!("identity is required");
    }
    if identity.len() > 255 || identity.chars().any(|c| c.is_control()) {
        anyhow::bail!("identity is invalid");
    }
    Ok(())
}

pub fn apply_eap_settings(
    map: &mut HashMap<String, HashMap<String, zbus::zvariant::OwnedValue>>,
    identity: &str,
    password: Option<&str>,
    opts: &crate::state::EnterpriseOptions,
    hidden: bool,
) -> Result<()> {
    fn encode(v: Value<'_>) -> Result<zbus::zvariant::OwnedValue> {
        zbus::zvariant::OwnedValue::try_from(v).context("could not encode profile value")
    }
    let sec = map
        .entry("802-11-wireless-security".to_string())
        .or_default();
    sec.insert("key-mgmt".to_string(), encode(Value::new("wpa-eap"))?);
    sec.remove("psk");
    sec.retain(|k, _| !k.starts_with("wep-") && k != "auth-alg");
    let wireless = map.entry("802-11-wireless".to_string()).or_default();
    if hidden {
        wireless.insert("hidden".to_string(), encode(Value::new(true))?);
    } else {
        wireless.remove("hidden");
    }
    let eap = map.entry("802-1x".to_string()).or_default();
    for stale in [
        "anonymous-identity",
        "domain-suffix-match",
        "ca-cert",
        "client-cert",
        "private-key",
        "private-key-password",
        "system-ca-certs",
        "phase2-auth",
        "phase1-auth",
        "subject-match",
        "altsubject-matches",
        "pac-file",
        "pin",
        "identity",
        "password",
    ] {
        eap.remove(stale);
    }
    let method = opts.method.trim().to_lowercase();
    eap.insert(
        "eap".to_string(),
        encode(Value::new(vec![method.as_str()]))?,
    );
    if !opts.is_tls() {
        let phase2 = opts.phase2_auth.trim().to_lowercase();
        eap.insert(
            "phase2-auth".to_string(),
            encode(Value::new(if phase2.is_empty() {
                "mschapv2".to_string()
            } else {
                phase2
            }))?,
        );
    }
    if !identity.trim().is_empty() {
        eap.insert("identity".to_string(), encode(Value::new(identity.trim()))?);
    }
    if let Some(pw) = password
        && !pw.is_empty()
    {
        eap.insert("password".to_string(), encode(Value::new(pw))?);
    }
    if !opts.anonymous_identity.trim().is_empty() {
        eap.insert(
            "anonymous-identity".to_string(),
            encode(Value::new(opts.anonymous_identity.trim()))?,
        );
    }
    if !opts.domain_suffix.trim().is_empty() {
        eap.insert(
            "domain-suffix-match".to_string(),
            encode(Value::new(opts.domain_suffix.trim()))?,
        );
    }
    match opts.ca_mode {
        1 => {
            eap.insert("system-ca-certs".to_string(), encode(Value::new(false))?);
        }
        2 => {
            if let Some(bytes) = &opts.ca_cert {
                eap.insert("ca-cert".to_string(), encode(Value::new(bytes.clone()))?);
            }
            eap.insert("system-ca-certs".to_string(), encode(Value::new(false))?);
        }
        _ => {}
    }
    if opts.is_tls() {
        if let Some(bytes) = &opts.client_cert {
            eap.insert(
                "client-cert".to_string(),
                encode(Value::new(bytes.clone()))?,
            );
        }
        if let Some(bytes) = &opts.private_key {
            eap.insert(
                "private-key".to_string(),
                encode(Value::new(bytes.clone()))?,
            );
        }
        if !opts.private_key_password.as_str().is_empty() {
            eap.insert(
                "private-key-password".to_string(),
                encode(Value::new(opts.private_key_password.as_str()))?,
            );
        }
    }
    Ok(())
}
pub fn hidden_profile<'a>(
    ssid: &'a str,
    psk: &'a str,
) -> HashMap<&'a str, HashMap<&'a str, Value<'a>>> {
    let mut outer = if psk.is_empty() {
        open_profile(ssid)
    } else {
        secure_profile(ssid, psk)
    };
    if let Some(wireless) = outer.get_mut("802-11-wireless") {
        wireless.insert("hidden", Value::new(true));
    }
    outer
}
