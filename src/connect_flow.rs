use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::CONNECT_TIMEOUT;

pub(crate) async fn scan_once_now(client: &Arc<crate::nm_client::NmClient>) -> bool {
    let path = client.wifi_device_path().await.ok().flatten();
    let Some(path) = path else {
        return false;
    };
    client
        .scan_and_wait(&path, crate::nm_client::SCAN_WAIT)
        .await
        .unwrap_or(false)
}
pub(crate) async fn with_bus_timeout<T>(
    secs: u64,
    what: &str,
    fut: impl std::future::Future<Output = T>,
) -> Option<T> {
    match tokio::time::timeout(std::time::Duration::from_secs(secs), fut).await {
        Ok(v) => Some(v),
        Err(_) => {
            tracing::warn!("{what} timed out after {secs}s; carrying on");
            None
        }
    }
}
pub(crate) async fn restore_hotspot_prev(
    client: &crate::nm_client::NmClient,
    prev: &crate::nm_client::hotspot::HotspotPrev,
) -> bool {
    if let Some(up) = client.active_ssid().await.unwrap_or(None) {
        tracing::info!(ssid = %up.as_str(), "station already back after hotspot; leaving it");
        return true;
    }
    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
    if let Some(up) = client.active_ssid().await.unwrap_or(None) {
        tracing::info!(ssid = %up.as_str(), "station already back after hotspot; leaving it");
        return true;
    }
    for attempt in 1..=3 {
        if client.reactivate_hotspot_prev(prev).await.is_ok() {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            if client.active_ssid().await.unwrap_or(None).as_deref() == Some(prev.ssid.as_str()) {
                tracing::info!(ssid = %prev.ssid, "station restored after hotspot");
                return true;
            }
            tracing::warn!(ssid = %prev.ssid, attempt, "station reactivation did not land");
        } else {
            tracing::warn!(ssid = %prev.ssid, attempt, "station reactivation failed");
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    }
    false
}
#[derive(Clone)]
pub(crate) struct ConnectCtx {
    pub(crate) client: Arc<crate::nm_client::NmClient>,
    pub(crate) watch_rx: crate::state::ModelRx,
    pub(crate) model_feed: async_channel::Sender<crate::state::UiEvent>,
    pub(crate) refresher: Arc<crate::nm_client::signals::Refresher>,
    pub(crate) secrets: Arc<crate::secret_agent::SecretStore>,
    pub(crate) scan_frozen: Arc<AtomicBool>,
    pub(crate) connect_epoch: Arc<AtomicU64>,
}
pub(crate) enum ConnectKind {
    Open,
    Saved,
    Secure(crate::state::Secret),
    RetrySaved(crate::state::Secret),
    Hidden {
        psk: crate::state::Secret,
        identity: String,
        enterprise: bool,
        options: crate::state::EnterpriseOptions,
    },
    Enterprise {
        identity: String,
        password: crate::state::Secret,
        options: Option<crate::state::EnterpriseOptions>,
    },
}
pub(crate) async fn guarded_connect(ctx: ConnectCtx, ssid: crate::state::Ssid, kind: ConnectKind) {
    let mine = ctx.connect_epoch.fetch_add(1, Ordering::Relaxed) + 1;
    tracing::info!(ssid = %ssid.as_str(), "connect started");
    ctx.scan_frozen.store(true, Ordering::Relaxed);
    let prev = with_bus_timeout(8, "previous-connection snapshot", async {
        ctx.client.active_wifi_snapshot().await.map(|(p, s, _d)| {
            crate::nm_client::connect::PrevWifi {
                profile: p,
                ssid: s,
            }
        })
    })
    .await
    .flatten();
    tracing::info!(ssid = %ssid.as_str(), "connect past snapshot");
    let refresh: Arc<dyn Fn() + Send + Sync> = Arc::new({
        let refresher = ctx.refresher.clone();
        move || refresher.request(crate::nm_client::signals::Cmd::Refresh)
    });
    let is_enterprise = matches!(&kind, ConnectKind::Enterprise { .. })
        || matches!(
            &kind,
            ConnectKind::Hidden {
                enterprise: true,
                ..
            }
        );
    let outcome = match kind {
        ConnectKind::Open => {
            tokio::time::timeout(CONNECT_TIMEOUT, ctx.client.connect_open(ssid.as_str())).await
        }
        ConnectKind::Saved => {
            tokio::time::timeout(CONNECT_TIMEOUT, ctx.client.connect_saved(ssid.as_str())).await
        }
        ConnectKind::Secure(psk) => {
            tokio::time::timeout(
                CONNECT_TIMEOUT,
                ctx.client.connect_secure(ssid.as_str(), psk, &ctx.secrets),
            )
            .await
        }
        ConnectKind::RetrySaved(psk) => {
            tokio::time::timeout(
                CONNECT_TIMEOUT,
                ctx.client
                    .retry_saved_with_psk(ssid.as_str(), psk, &ctx.secrets),
            )
            .await
        }
        ConnectKind::Hidden {
            psk,
            identity,
            enterprise,
            options,
        } => {
            tokio::time::timeout(
                CONNECT_TIMEOUT,
                ctx.client.connect_hidden(
                    ssid.as_str(),
                    psk,
                    &identity,
                    enterprise,
                    &options,
                    &ctx.secrets,
                ),
            )
            .await
        }
        ConnectKind::Enterprise {
            identity,
            password,
            options,
        } => {
            tokio::time::timeout(
                CONNECT_TIMEOUT,
                ctx.client.connect_enterprise(
                    ssid.as_str(),
                    &identity,
                    password,
                    options.as_ref(),
                    &ctx.secrets,
                ),
            )
            .await
        }
    };
    match outcome {
        Ok(Ok(o)) => {
            ctx.client
                .watch_attempt(
                    &ssid,
                    &o.active,
                    prev,
                    o.created,
                    o.commit,
                    o.commit_eap,
                    o.persist_on_success,
                    o.rollback,
                    is_enterprise,
                    &ctx.secrets,
                    &ctx.model_feed,
                    &ctx.watch_rx,
                    &refresh,
                    &ctx.connect_epoch,
                    mine,
                )
                .await;
        }
        Ok(Err(e)) => {
            ctx.scan_frozen.store(false, Ordering::Relaxed);
            tracing::warn!("connect {} failed: {e:#}", ssid);
            if ctx.connect_epoch.load(Ordering::Relaxed) != mine {
                tracing::info!(ssid = %ssid.as_str(), "superseded; skipping stale failure handling");
                return;
            }
            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            if ctx.connect_epoch.load(Ordering::Relaxed) != mine
                || ctx.watch_rx.borrow().active_ssid.is_some()
            {
                tracing::info!(ssid = %ssid.as_str(), "link already back; skipping restore");
            } else if let Some(p) = prev
                && p.ssid.as_str() != ssid.as_str()
            {
                let _ = ctx.client.reactivate_previous(&p.ssid, &p.profile).await;
            }
            let _ = ctx.model_feed.try_send(crate::state::UiEvent::SsidError {
                ssid: ssid.clone(),
                message: crate::state::MSG_FAILED.into(),
            });
        }
        Err(_) => {
            ctx.scan_frozen.store(false, Ordering::Relaxed);
            tracing::warn!("connect {} timed out", ssid);
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(3),
                ctx.client.dispose_stuck_activation(ssid.as_str()),
            )
            .await;
            if ctx.connect_epoch.load(Ordering::Relaxed) != mine {
                tracing::info!(ssid = %ssid.as_str(), "superseded; skipping stale failure handling");
                return;
            }
            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            if ctx.connect_epoch.load(Ordering::Relaxed) != mine
                || ctx.watch_rx.borrow().active_ssid.is_some()
            {
                tracing::info!(ssid = %ssid.as_str(), "link already back; skipping restore");
            } else if let Some(p) = prev
                && p.ssid.as_str() != ssid.as_str()
            {
                let _ = ctx.client.reactivate_previous(&p.ssid, &p.profile).await;
            }
            let _ = ctx.model_feed.try_send(crate::state::UiEvent::SsidError {
                ssid: ssid.clone(),
                message: crate::state::MSG_FAILED.into(),
            });
        }
    }
    if ctx.connect_epoch.load(Ordering::Relaxed) == mine {
        ctx.scan_frozen.store(false, Ordering::Relaxed);
    }
    ctx.refresher
        .request(crate::nm_client::signals::Cmd::Refresh);
}
