use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::run;
use crate::state::{BackendCmd, Model, UiEvent};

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

    let visible = Arc::new(AtomicBool::new(false));
    let frozen = Arc::new(AtomicBool::new(false));
    run(initial, ev_rx, quit_rx, cmd_tx, visible, frozen);
    Ok(())
}
