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
    let mut first = String::new();
    {
        use std::io::BufRead as _;
        let _ = std::io::stdin().lock().read_line(&mut first);
    }
    let initial = serde_json::from_str::<UiEvent>(&first)
        .ok()
        .and_then(|ev| match ev {
            UiEvent::Model(m) => Some(m),
            _ => None,
        })
        .map(|m| m.as_ref().clone())
        .unwrap_or_else(Model::empty);

    let (toggle_tx, toggle_rx) = async_channel::bounded::<Option<(i32, i32)>>(4);
    if !prewarm {
        let _ = toggle_tx.try_send(pos);
    }
    let toggle_tx_stdin = toggle_tx.clone();

    let (ev_tx, ev_rx) = async_channel::bounded::<UiEvent>(64);
    std::thread::spawn(move || {
        use std::io::BufRead as _;
        let mut dropped = 0u64;
        loop {
            let mut line = String::new();
            let n = std::io::stdin().lock().read_line(&mut line);
            let Ok(_) = n else {
                break;
            };
            if line.is_empty() {
                break;
            }
            let Ok(ev) = serde_json::from_str::<UiEvent>(&line) else {
                continue;
            };
            if let UiEvent::Toggle { x, y } = ev {
                if toggle_tx_stdin.try_send(x.zip(y)).is_err() {
                    tracing::debug!("popup toggle queue full; dropping toggle");
                }
                continue;
            }
            match ev_tx.try_send(ev) {
                Ok(()) => {}
                Err(async_channel::TrySendError::Full(_)) => {
                    dropped += 1;
                    tracing::debug!(dropped, "child model queue full; dropping stale model");
                }
                Err(async_channel::TrySendError::Closed(_)) => break,
            }
        }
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
    let (_quit_keep, quit_rx) = async_channel::bounded::<()>(2);
    let visible = Arc::new(AtomicBool::new(false));
    let frozen = Arc::new(AtomicBool::new(false));
    run(
        initial, ev_rx, toggle_rx, quit_rx, cmd_tx, visible, frozen, false,
    );
    Ok(())
}
