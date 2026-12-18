use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct PopupProc {
    pub(crate) child: tokio::process::Child,
    pub(crate) stdin: tokio::process::ChildStdin,
}
pub(crate) async fn write_event(
    stdin: &mut tokio::process::ChildStdin,
    ev: &crate::state::UiEvent,
) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt as _;
    let mut line = serde_json::to_vec(ev)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push(b'\n');
    stdin.write_all(&line).await?;
    stdin.flush().await
}
pub(crate) async fn spawn_popup(
    watch_rx: &crate::state::ModelRx,
    tray_ev_tx: &async_channel::Sender<crate::tray::TrayEvent>,
    visible: &Arc<AtomicBool>,
    pos: Option<(i32, i32)>,
    prewarm: bool,
) -> Option<PopupProc> {
    let exe = std::env::current_exe().ok()?;
    let sibling = exe.parent().map(|d| d.join("rnetapplet-popup"));
    let mut child = match sibling.filter(|p| p.is_file()) {
        Some(path) => tokio::process::Command::new(path),
        None => tokio::process::Command::new("rnetapplet-popup"),
    };
    child.arg("--popup-child");
    if prewarm {
        child.arg("--prewarm");
    }
    child.env("MALLOC_TRIM_THRESHOLD_", "65536");
    child.env("MALLOC_MMAP_THRESHOLD_", "131072");
    child.env("MALLOC_ARENA_MAX", "2");
    if let Some(target) = crate::session::resolve().await {
        child.env("WAYLAND_DISPLAY", &target.wayland_display);
        child.env("XDG_SESSION_TYPE", "wayland");
        child.env("GDK_BACKEND", "wayland");
        match &target.display {
            Some(display) => {
                child.env("DISPLAY", display);
            }
            None => {
                child.env_remove("DISPLAY");
            }
        }
        if let Some(desktop) = &target.xdg_current_desktop {
            child.env("XDG_CURRENT_DESKTOP", desktop);
        }
        if let Some(bus) = &target.dbus_session_bus_address {
            child.env("DBUS_SESSION_BUS_ADDRESS", bus);
        }
        if let Some(runtime) = &target.xdg_runtime_dir {
            child.env("XDG_RUNTIME_DIR", runtime);
        }
        for (key, value) in [
            ("GTK_THEME", &target.gtk_theme),
            ("GTK_ICON_THEME", &target.gtk_icon_theme),
            ("GDK_SCALE", &target.gdk_scale),
            ("GDK_DPI_SCALE", &target.gdk_dpi_scale),
            ("XCURSOR_THEME", &target.xcursor_theme),
            ("XCURSOR_SIZE", &target.xcursor_size),
        ] {
            if let Some(value) = value {
                child.env(key, value);
            }
        }
    }
    if let Some((x, y)) = pos {
        child
            .arg("--popup-x")
            .arg(x.to_string())
            .arg("--popup-y")
            .arg(y.to_string());
    }
    let mut child = child
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let tray_ev_tx = tray_ev_tx.clone();
    let visible_reader = visible.clone();
    tokio::spawn(async move {
        use tokio::io::AsyncBufReadExt as _;
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&line)
                && let Some(vis) = value
                    .get("PopupVisibility")
                    .and_then(serde_json::Value::as_bool)
            {
                visible_reader.store(vis, Ordering::Relaxed);
                continue;
            }
            if let Ok(cmd) = serde_json::from_str::<crate::state::BackendCmd>(&line)
                && tray_ev_tx.send(cmd).await.is_err()
            {
                break;
            }
        }
    });
    let initial = crate::state::UiEvent::Model(watch_rx.borrow().clone());
    if write_event(&mut stdin, &initial).await.is_err() {
        return None;
    }
    if !prewarm {
        visible.store(true, Ordering::Relaxed);
    }
    Some(PopupProc { child, stdin })
}
