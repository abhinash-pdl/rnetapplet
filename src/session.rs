use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub(crate) struct SessionEnv {
    pub wayland_display: String,
    pub display: Option<String>,
    pub xdg_current_desktop: Option<String>,
    pub dbus_session_bus_address: Option<String>,
    pub xdg_runtime_dir: Option<String>,
}

const COMPOSITORS: &[&str] = &[
    "niri",
    "cosmic-comp",
    "sway",
    "Hyprland",
    "kwin_wayland",
    "gnome-shell",
    "wayfire",
    "weston",
    "river",
    "labwc",
    "gamescope",
    "mango",
];

#[derive(Default)]
struct ActiveSessions {
    users: HashSet<String>,
}

fn active_vt() -> Option<i32> {
    let active = std::fs::read_to_string("/sys/class/tty/tty0/active").ok()?;
    active.trim().strip_prefix("tty")?.parse::<i32>().ok()
}

async fn active_sessions() -> Option<ActiveSessions> {
    let conn = zbus::Connection::system().await.ok()?;
    let manager = zbus::Proxy::new(
        &conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await
    .ok()?;
    let uid = unsafe { libc::getuid() };
    let sessions: Vec<(String, u32, String, String, zbus::zvariant::OwnedObjectPath)> =
        manager.call("ListSessions", &()).await.ok()?;
    let mut out = ActiveSessions::default();
    for (id, session_uid, _user, _seat, path) in sessions {
        if session_uid != uid {
            continue;
        }
        let Ok(session) = zbus::Proxy::new(
            &conn,
            "org.freedesktop.login1",
            path.as_str(),
            "org.freedesktop.login1.Session",
        )
        .await
        else {
            continue;
        };
        let active: bool = session.get_property("Active").await.unwrap_or(false);
        if !active {
            continue;
        }
        let class: String = session.get_property("Class").await.unwrap_or_default();
        if class == "user" {
            out.users.insert(id);
        }
    }
    Some(out)
}

fn proc_environ(pid: u32) -> Option<HashMap<String, String>> {
    let raw = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let mut env = HashMap::new();
    for pair in raw.split(|b| *b == 0) {
        let Some(eq) = pair.iter().position(|b| *b == b'=') else {
            continue;
        };
        let key = String::from_utf8_lossy(&pair[..eq]).into_owned();
        let value = String::from_utf8_lossy(&pair[eq + 1..]).into_owned();
        env.insert(key, value);
    }
    Some(env)
}

fn proc_tty_nr(pid: u32) -> i32 {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return 0;
    };
    let Some(close) = stat.rfind(')') else {
        return 0;
    };
    stat[close + 1..]
        .split_whitespace()
        .nth(4)
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(0)
}

fn tty_from_nr(tty_nr: i32) -> Option<i32> {
    (tty_nr >> 8 == 4).then_some(tty_nr & 0xff)
}

struct Compositor {
    pid: u32,
    comm: String,
    display: String,
    runtime_dir: PathBuf,
    vt: Option<i32>,
    session_id: Option<String>,
    desktop: Option<String>,
    x11_display: Option<String>,
    dbus: Option<String>,
}

fn listening_wayland_sockets() -> HashMap<String, PathBuf> {
    let Ok(table) = std::fs::read_to_string("/proc/net/unix") else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    for line in table.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 8 || fields[5] != "01" || fields[3] != "00010000" {
            continue;
        }
        let path = PathBuf::from(fields[7]);
        if !path.is_absolute() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(digits) = name.strip_prefix("wayland-") else {
            continue;
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        out.insert(fields[6].to_string(), path);
    }
    out
}

fn owners_of(inodes: &HashSet<String>) -> HashMap<String, Vec<u32>> {
    let mut out: HashMap<String, Vec<u32>> = HashMap::new();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return out;
    };
    for entry in dir.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let fd_dir = format!("/proc/{pid}/fd");
        let Ok(fds) = std::fs::read_dir(&fd_dir) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(target) = std::fs::read_link(fd.path()) else {
                continue;
            };
            let Some(target) = target.to_str() else {
                continue;
            };
            let Some(ino) = target
                .strip_prefix("socket:[")
                .and_then(|s| s.strip_suffix(']'))
            else {
                continue;
            };
            if inodes.contains(ino) {
                out.entry(ino.to_string()).or_default().push(pid);
            }
        }
    }
    out
}

fn socket_is_live(path: &Path) -> bool {
    match UnixStream::connect(path) {
        Ok(mut stream) => {
            let _ = stream.flush();
            true
        }
        Err(_) => false,
    }
}

fn uid_of(path: &Path) -> Option<u32> {
    std::fs::metadata(path).ok().map(|m| m.uid())
}

fn scan_compositors() -> Vec<Compositor> {
    let sockets = listening_wayland_sockets();
    if sockets.is_empty() {
        return Vec::new();
    }
    let uid = unsafe { libc::getuid() };
    let inodes: HashSet<String> = sockets
        .iter()
        .filter(|(_, path)| uid_of(path) == Some(uid))
        .map(|(ino, _)| ino.clone())
        .collect();
    let owners = owners_of(&inodes);
    let mut out = Vec::new();
    for (ino, path) in sockets {
        let Some(pids) = owners.get(&ino) else {
            continue;
        };
        if !socket_is_live(&path) {
            continue;
        }
        let runtime_dir = path.parent().unwrap_or(Path::new("/")).to_path_buf();
        let pid = pids
            .iter()
            .copied()
            .min_by_key(|pid| {
                let comm = std::fs::read_to_string(format!("/proc/{pid}/comm"))
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                (!COMPOSITORS.contains(&comm.as_str()), *pid)
            })
            .unwrap_or(pids[0]);
        let env = proc_environ(pid).unwrap_or_default();
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .unwrap_or_default()
            .trim()
            .to_string();
        let Some(display) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let vt = env
            .get("XDG_VTNR")
            .and_then(|v| v.parse::<i32>().ok())
            .or_else(|| tty_from_nr(proc_tty_nr(pid)));
        out.push(Compositor {
            pid,
            comm,
            display,
            runtime_dir,
            vt,
            session_id: env.get("XDG_SESSION_ID").cloned(),
            desktop: env.get("XDG_CURRENT_DESKTOP").cloned(),
            x11_display: env.get("DISPLAY").cloned(),
            dbus: env.get("DBUS_SESSION_BUS_ADDRESS").cloned(),
        });
    }
    out.sort_by_key(|c| c.pid);
    out
}

pub(crate) async fn resolve() -> Option<SessionEnv> {
    if let Some(forced) = std::env::var_os("RNETAPPLET_WAYLAND_DISPLAY") {
        let target_display = forced.to_string_lossy().into_owned();
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/run/user/1000"));
        if !socket_is_live(&runtime.join(&target_display)) {
            tracing::warn!(
                wayland = %target_display,
                "RNETAPPLET_WAYLAND_DISPLAY points at a dead socket"
            );
            return None;
        }
        return Some(SessionEnv {
            wayland_display: target_display,
            display: std::env::var("DISPLAY").ok(),
            xdg_current_desktop: std::env::var("XDG_CURRENT_DESKTOP").ok(),
            dbus_session_bus_address: std::env::var("DBUS_SESSION_BUS_ADDRESS").ok(),
            xdg_runtime_dir: runtime.to_str().map(str::to_string),
        });
    }

    let compositors = scan_compositors();
    if compositors.is_empty() {
        tracing::debug!("no live Wayland compositor sockets found");
        return None;
    }
    let active_vt = active_vt();
    let sessions = active_sessions().await;
    let inherited = std::env::var("WAYLAND_DISPLAY").ok();
    let inherited_desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();

    let mut best: Option<(&Compositor, i32)> = None;
    for c in &compositors {
        let mut score = 0;
        if c.vt.is_some() && c.vt == active_vt {
            score += 1000;
        }
        if let Some(sessions) = &sessions
            && c.session_id
                .as_ref()
                .is_some_and(|id| sessions.users.contains(id))
        {
            score += 400;
        }
        if COMPOSITORS.contains(&c.comm.as_str()) {
            score += 100;
        }
        if inherited.as_deref() == Some(c.display.as_str()) {
            score += 50;
        }
        if inherited_desktop.is_some() && inherited_desktop == c.desktop {
            score += 20;
        }
        if best.is_none_or(|(_, best_score)| score > best_score) {
            best = Some((c, score));
        }
    }
    let (best, score) = best?;
    tracing::debug!(
        display = %best.display,
        pid = best.pid,
        comm = %best.comm,
        vt = ?best.vt,
        active_vt = ?active_vt,
        score,
        "resolved Wayland compositor"
    );
    Some(SessionEnv {
        wayland_display: best.display.clone(),
        display: best.x11_display.clone(),
        xdg_current_desktop: best.desktop.clone(),
        dbus_session_bus_address: best.dbus.clone(),
        xdg_runtime_dir: best.runtime_dir.to_str().map(str::to_string),
    })
}
