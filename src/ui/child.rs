use gtk4::prelude::*;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::run;
use crate::state::{BackendCmd, Model, UiEvent};

fn graphics_state() -> Option<(String, i32)> {
    if gtk4::init().is_err() {
        return None;
    }
    let display = gtk4::gdk::Display::default()?;
    let monitors = display.monitors();
    if monitors.n_items() == 0 {
        return None;
    }
    let theme = gtk4::IconTheme::for_display(&display);
    if !theme.has_icon("network-wireless-signal-ok-symbolic")
        || !theme.has_icon("network-wireless-symbolic")
    {
        return None;
    }
    let settings = gtk4::Settings::default()?;
    let theme_name = settings.gtk_theme_name()?;
    let icon_name = settings.gtk_icon_theme_name()?;
    if theme_name.is_empty() || icon_name.is_empty() {
        return None;
    }
    let scale = monitors
        .item(0)
        .and_then(|obj| obj.downcast::<gtk4::gdk::Monitor>().ok())
        .map(|monitor| monitor.scale_factor())
        .unwrap_or(1);
    Some((format!("{theme_name}/{icon_name}"), scale))
}

fn wait_for_graphics(prewarm: bool) {
    let budget_secs = if prewarm { 20 } else { 3 };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(budget_secs);
    let mut previous: Option<(String, i32)> = None;
    loop {
        let state = graphics_state();
        if state.is_some() && state == previous {
            return;
        }
        previous = state;
        if std::time::Instant::now() >= deadline {
            tracing::warn!(
                budget_secs,
                "graphics/theme not ready; starting popup anyway"
            );
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

pub(crate) fn run_popup_child(pos: Option<(i32, i32)>, prewarm: bool) -> anyhow::Result<()> {
    let ppid = std::os::unix::process::parent_id();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if std::os::unix::process::parent_id() != ppid {
                std::process::exit(1);
            }
        }
    });

    let (ev_tx, ev_rx) = async_channel::bounded::<UiEvent>(64);
    let (quit_tx, quit_rx) = async_channel::bounded::<()>(2);

    let mut first = String::new();
    {
        use std::io::BufRead as _;
        let _ = std::io::stdin().lock().read_line(&mut first);
    }
    let initial = match serde_json::from_str::<UiEvent>(&first) {
        Ok(UiEvent::Model(m)) => m.as_ref().clone(),
        Ok(other) => {
            let _ = ev_tx.try_send(other);
            Model::empty()
        }
        Err(e) => {
            if !first.trim().is_empty() {
                tracing::warn!("dropping malformed first line from parent: {e}");
            }
            Model::empty()
        }
    };

    if !prewarm {
        let (x, y) = pos.map(|(x, y)| (Some(x), Some(y))).unwrap_or((None, None));
        let _ = ev_tx.try_send(UiEvent::Toggle { x, y });
    }

    let quit_tx_reader = quit_tx.clone();
    std::thread::spawn(move || {
        use std::io::BufRead as _;
        let mut dropped_models = 0u64;
        let mut dropped_parse = 0u64;
        loop {
            let mut line = String::new();
            let n = std::io::stdin().lock().read_line(&mut line);
            let Ok(_) = n else {
                break;
            };
            if line.is_empty() {
                break;
            }
            let ev = match serde_json::from_str::<UiEvent>(&line) {
                Ok(ev) => ev,
                Err(_) => {
                    dropped_parse += 1;
                    tracing::debug!(dropped_parse, "child stdin: skipping malformed line");
                    continue;
                }
            };
            if matches!(ev, UiEvent::Model(_)) {
                match ev_tx.try_send(ev) {
                    Ok(()) => {}
                    Err(async_channel::TrySendError::Full(_)) => {
                        dropped_models += 1;
                        tracing::debug!(
                            dropped_models,
                            "child model queue full; dropping stale model"
                        );
                    }
                    Err(async_channel::TrySendError::Closed(_)) => break,
                }
            } else if ev_tx.send_blocking(ev).is_err() {
                break;
            }
        }
        let _ = quit_tx_reader.try_send(());
    });

    let (cmd_tx, cmd_rx) = async_channel::bounded::<BackendCmd>(64);
    std::thread::spawn(move || {
        use std::io::Write as _;
        let stdout = std::io::stdout();
        while let Ok(cmd) = cmd_rx.recv_blocking() {
            let Ok(mut line) = serde_json::to_string(&cmd) else {
                continue;
            };
            line.push('\n');
            let mut guard = stdout.lock();
            if guard.write_all(line.as_bytes()).is_err() {
                break;
            }
            let _ = guard.flush();
        }
    });

    wait_for_graphics(prewarm);

    let visible = Arc::new(AtomicBool::new(false));
    let frozen = Arc::new(AtomicBool::new(false));
    run(initial, ev_rx, quit_rx, cmd_tx, visible, frozen);
    Ok(())
}
