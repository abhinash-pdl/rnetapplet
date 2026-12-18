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
    pub gtk_theme: Option<String>,
    pub gtk_icon_theme: Option<String>,
    pub gdk_scale: Option<String>,
    pub gdk_dpi_scale: Option<String>,
    pub xcursor_theme: Option<String>,
    pub xcursor_size: Option<String>,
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

fn current_uid() -> u32 {
    unsafe { libc::getuid() }
}

fn active_vt() -> Option<i32> {
    let active = std::fs::read_to_string("/sys/class/tty/tty0/active").ok()?;
    active.trim().strip_prefix("tty")?.parse::<i32>().ok()
}

async fn active_sessions() -> Option<ActiveSessions> {
    let conn = match zbus::Connection::system().await {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!("logind unreachable: {e:#}");
            return None;
        }
    };
    let manager = match zbus::Proxy::new(
        &conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await
    {
        Ok(m) => m,
        Err(e) => {
            tracing::debug!("logind manager proxy failed: {e:#}");
            return None;
        }
    };
    let uid = current_uid();
    let sessions: Vec<(String, u32, String, String, zbus::zvariant::OwnedObjectPath)> =
        match manager.call("ListSessions", &()).await {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!("logind ListSessions failed: {e:#}");
                return None;
            }
        };
    let mut out = ActiveSessions::default();
    for (id, session_uid, _user, _seat, path) in sessions {
        if session_uid != uid {
            continue;
        }
        let session = match zbus::Proxy::new(
            &conn,
            "org.freedesktop.login1",
            path.as_str(),
            "org.freedesktop.login1.Session",
        )
        .await
        {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!(session = %path, "logind session proxy failed: {e:#}");
                continue;
            }
        };
        let active: bool = session.get_property("Active").await.unwrap_or(false);
        if !active {
            continue;
        }
        let locked: bool = session.get_property("LockedHint").await.unwrap_or(false);
        if locked {
            continue;
        }
        let class: String = session.get_property("Class").await.unwrap_or_default();
        if class == "user" {
            out.users.insert(id);
        }
    }
    Some(out)
}

fn parse_environ(raw: &[u8]) -> HashMap<String, String> {
    let mut env = HashMap::new();
    for pair in raw.split(|b| *b == 0) {
        let Some(eq) = pair.iter().position(|b| *b == b'=') else {
            continue;
        };
        let key = String::from_utf8_lossy(&pair[..eq]).into_owned();
        let value = String::from_utf8_lossy(&pair[eq + 1..]).into_owned();
        env.insert(key, value);
    }
    env
}

fn proc_environ(pid: u32) -> Option<HashMap<String, String>> {
    let raw = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    Some(parse_environ(&raw))
}

fn parse_tty_nr(stat: &str) -> i32 {
    let Some(close) = stat.rfind(')') else {
        return 0;
    };
    stat[close + 1..]
        .split_whitespace()
        .nth(4)
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(0)
}

fn proc_tty_nr(pid: u32) -> i32 {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return 0;
    };
    parse_tty_nr(&stat)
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
    gtk_theme: Option<String>,
    gtk_icon_theme: Option<String>,
    gdk_scale: Option<String>,
    gdk_dpi_scale: Option<String>,
    xcursor_theme: Option<String>,
    xcursor_size: Option<String>,
}

fn parse_unix_sockets(table: &str) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    for line in table.lines().skip(1) {
        let mut it = line.split_whitespace();
        let _ = it.next();
        let _ = it.next();
        let _ = it.next();
        let flags = it.next();
        let _ = it.next();
        let st = it.next();
        let inode = it.next();
        let (Some(flags), Some(st), Some(inode)) = (flags, st, inode) else {
            continue;
        };
        if st != "01" || flags != "00010000" {
            continue;
        }
        let rest: Vec<&str> = it.collect();
        if rest.is_empty() {
            continue;
        }
        let path = PathBuf::from(rest.join(" "));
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
        out.insert(inode.to_string(), path);
    }
    out
}

fn listening_wayland_sockets() -> HashMap<String, PathBuf> {
    let Ok(table) = std::fs::read_to_string("/proc/net/unix") else {
        return HashMap::new();
    };
    parse_unix_sockets(&table)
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

fn pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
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
    let uid = current_uid();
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
        if !pids.iter().any(|p| pid_alive(*p)) {
            continue;
        }
        let runtime_dir = path.parent().unwrap_or(Path::new("/")).to_path_buf();
        let snapshot: Vec<(u32, String)> = pids
            .iter()
            .map(|pid| {
                (
                    *pid,
                    std::fs::read_to_string(format!("/proc/{pid}/comm"))
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                )
            })
            .collect();
        let Some((pid, comm)) = snapshot
            .iter()
            .min_by_key(|(pid, comm)| (!COMPOSITORS.contains(&comm.as_str()), *pid))
            .cloned()
        else {
            continue;
        };
        let env = proc_environ(pid).unwrap_or_default();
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
            gtk_theme: env.get("GTK_THEME").cloned(),
            gtk_icon_theme: env.get("GTK_ICON_THEME").cloned(),
            gdk_scale: env.get("GDK_SCALE").cloned(),
            gdk_dpi_scale: env.get("GDK_DPI_SCALE").cloned(),
            xcursor_theme: env.get("XCURSOR_THEME").cloned(),
            xcursor_size: env.get("XCURSOR_SIZE").cloned(),
        });
    }
    out.sort_by_key(|c| c.pid);
    out
}

const THEME_ENV_KEYS: [&str; 6] = [
    "GTK_THEME",
    "GTK_ICON_THEME",
    "GDK_SCALE",
    "GDK_DPI_SCALE",
    "XCURSOR_THEME",
    "XCURSOR_SIZE",
];

fn strip_kdl_comment(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            quoted = !quoted;
            out.push(c);
        } else if !quoted && c == '/' && chars.peek() == Some(&'/') {
            break;
        } else {
            out.push(c);
        }
    }
    out
}

fn niri_environment_from_text(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut depth: i32 = 0;
    let mut env_depth: Option<i32> = None;
    for raw in text.lines() {
        let line = strip_kdl_comment(raw);
        let depth_before = depth;
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        let trimmed = line.trim();
        if env_depth.is_none() {
            if trimmed.starts_with("environment") && line.contains('{') {
                env_depth = Some(depth_before + 1);
            }
            continue;
        }
        if depth_before < env_depth.unwrap_or(0) {
            env_depth = None;
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let Some(key) = parts.next() else { continue };
        if !THEME_ENV_KEYS.contains(&key) {
            continue;
        }
        let Some(rest) = parts.next() else { continue };
        let Some(open) = rest.find('"') else { continue };
        let Some(close) = rest[open + 1..].find('"') else {
            continue;
        };
        out.insert(
            key.to_string(),
            rest[open + 1..open + 1 + close].to_string(),
        );
    }
    out
}

fn hyprland_env_from_text(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let Some(rest) = line.strip_prefix("env") else {
            continue;
        };
        let Some(rest) = rest.trim().strip_prefix('=') else {
            continue;
        };
        let Some((key, value)) = rest.split_once(',') else {
            continue;
        };
        let key = key.trim();
        if THEME_ENV_KEYS.contains(&key) {
            out.insert(key.to_string(), value.trim().trim_matches('"').to_string());
        }
    }
    out
}

fn session_config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
}

fn collect_config_texts(
    start: &Path,
    hyprland: bool,
    depth: u32,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<String>,
) {
    let canonical = std::fs::canonicalize(start).unwrap_or_else(|_| start.to_path_buf());
    if !seen.insert(canonical) || depth == 0 {
        return;
    }
    let Ok(text) = std::fs::read_to_string(start) else {
        return;
    };
    let targets: Vec<String> = text
        .lines()
        .filter_map(|raw| {
            let line = raw.trim();
            if hyprland {
                let rest = line.strip_prefix("source")?;
                let rest = rest.trim().strip_prefix('=')?.trim();
                let token = rest.split_whitespace().next()?;
                Some(token.trim_matches('"').to_string())
            } else {
                let rest = line.strip_prefix("include")?;
                let open = rest.find('"')?;
                let close = rest[open + 1..].find('"')?;
                Some(rest[open + 1..open + 1 + close].to_string())
            }
        })
        .collect();
    out.push(text);
    let base = start.parent().unwrap_or(start);
    for target in targets {
        let resolved = if let Some(stripped) = target.strip_prefix("~/") {
            session_config_dir()
                .map(|dir| dir.join("../").join(stripped))
                .unwrap_or_else(|| PathBuf::from(target.clone()))
        } else if Path::new(&target).is_absolute() {
            PathBuf::from(&target)
        } else {
            base.join(&target)
        };
        let name = resolved
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        if let Some(star) = name.find('*') {
            let (prefix, suffix) = name.split_at(star);
            let suffix = &suffix[1..];
            if let Some(parent) = resolved.parent()
                && let Ok(entries) = std::fs::read_dir(parent)
            {
                for entry in entries.flatten() {
                    let entry_name = entry.file_name().to_string_lossy().into_owned();
                    if entry_name.starts_with(prefix) && entry_name.ends_with(suffix) {
                        collect_config_texts(&entry.path(), hyprland, depth - 1, seen, out);
                    }
                }
            }
        } else {
            collect_config_texts(&resolved, hyprland, depth - 1, seen, out);
        }
    }
}

fn compositor_config_env(comm: &str) -> HashMap<String, String> {
    let Some(base) = session_config_dir() else {
        return HashMap::new();
    };
    let (start, hyprland) = match comm {
        "niri" => (base.join("niri/config.kdl"), false),
        "Hyprland" => (base.join("hypr/hyprland.conf"), true),
        _ => return HashMap::new(),
    };
    let mut seen = HashSet::new();
    let mut texts = Vec::new();
    collect_config_texts(&start, hyprland, 3, &mut seen, &mut texts);
    let mut out = HashMap::new();
    for text in &texts {
        if hyprland {
            out.extend(hyprland_env_from_text(text));
        } else {
            out.extend(niri_environment_from_text(text));
        }
    }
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
            gtk_theme: std::env::var("GTK_THEME").ok(),
            gtk_icon_theme: std::env::var("GTK_ICON_THEME").ok(),
            gdk_scale: std::env::var("GDK_SCALE").ok(),
            gdk_dpi_scale: std::env::var("GDK_DPI_SCALE").ok(),
            xcursor_theme: std::env::var("XCURSOR_THEME").ok(),
            xcursor_size: std::env::var("XCURSOR_SIZE").ok(),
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
    let cfg_env = compositor_config_env(&best.comm);
    let pick = |key: &str, from_compositor: &Option<String>| {
        cfg_env
            .get(key)
            .cloned()
            .or_else(|| from_compositor.clone())
    };
    Some(SessionEnv {
        wayland_display: best.display.clone(),
        display: best.x11_display.clone(),
        xdg_current_desktop: best.desktop.clone(),
        dbus_session_bus_address: best.dbus.clone(),
        xdg_runtime_dir: best.runtime_dir.to_str().map(str::to_string),
        gtk_theme: pick("GTK_THEME", &best.gtk_theme),
        gtk_icon_theme: pick("GTK_ICON_THEME", &best.gtk_icon_theme),
        gdk_scale: pick("GDK_SCALE", &best.gdk_scale),
        gdk_dpi_scale: pick("GDK_DPI_SCALE", &best.gdk_dpi_scale),
        xcursor_theme: pick("XCURSOR_THEME", &best.xcursor_theme),
        xcursor_size: pick("XCURSOR_SIZE", &best.xcursor_size),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_environ_splits_on_first_equals() {
        let env = parse_environ(b"WAYLAND_DISPLAY=wayland-1\0DISPLAY=\0NOEQUALS\0X=a=b=c\0");
        assert_eq!(
            env.get("WAYLAND_DISPLAY").map(String::as_str),
            Some("wayland-1")
        );
        assert_eq!(env.get("DISPLAY").map(String::as_str), Some(""));
        assert_eq!(env.get("X").map(String::as_str), Some("a=b=c"));
        assert!(!env.contains_key("NOEQUALS"));
    }

    #[test]
    fn parse_tty_nr_reads_field_after_comm() {
        let stat = "123 (my (weird) proc) S 1 2 3 1048577 4 5";
        assert_eq!(parse_tty_nr(stat), 1048577);
        assert_eq!(parse_tty_nr("no parens here"), 0);
        assert_eq!(parse_tty_nr("1 (x) S"), 0);
    }

    #[test]
    fn tty_from_nr_only_accepts_primary_ttys() {
        assert_eq!(tty_from_nr((4 << 8) | 2), Some(2));
        assert_eq!(tty_from_nr((5 << 8) | 2), None);
        assert_eq!(tty_from_nr(0), None);
    }

    #[test]
    fn niri_environment_block_parsed() {
        let text = r#"
environment {
    XCURSOR_THEME "Bibata-Modern-Classic"
    // XCURSOR_SIZE "99"
    GTK_THEME "Materia-dark" // trailing comment
    GDK_SCALE "2"
}
output "eDP-1" {
    GTK_THEME "Should-Not-Appear"
}
"#;
        let env = niri_environment_from_text(text);
        assert_eq!(
            env.get("GTK_THEME").map(String::as_str),
            Some("Materia-dark")
        );
        assert_eq!(env.get("GDK_SCALE").map(String::as_str), Some("2"));
        assert_eq!(
            env.get("XCURSOR_THEME").map(String::as_str),
            Some("Bibata-Modern-Classic")
        );
        assert!(!env.contains_key("XCURSOR_SIZE"));
    }

    #[test]
    fn hyprland_env_lines_parsed() {
        let text =
            "\n# comment\nenv = GTK_THEME,Materia-dark\nenv = XCURSOR_SIZE,24\n$mod = SUPER\n";
        let env = hyprland_env_from_text(text);
        assert_eq!(
            env.get("GTK_THEME").map(String::as_str),
            Some("Materia-dark")
        );
        assert_eq!(env.get("XCURSOR_SIZE").map(String::as_str), Some("24"));
        assert_eq!(env.len(), 2);
    }

    #[test]
    fn parse_unix_sockets_filters_listening_wayland_sockets() {
        let table = "\
Num       RefCount Protocol Flags    Type St Inode Path
0000000000000000: 00000002 00000000 00010000 0001 01 11111 /run/user/1000/wayland-1
0000000000000000: 00000002 00000000 00010000 0001 01 22222 /run/user/1000/wayland-0.lock
0000000000000000: 00000002 00000000 00010000 0001 01 33333 /run/user/1000/other-1
0000000000000000: 00000002 00000000 00000000 0001 01 44444 /run/user/1000/wayland-2
0000000000000000: 00000002 00000000 00010000 0001 03 55555 /run/user/1000/wayland-3
0000000000000000: 00000002 00000000 00010000 0001 01 66666 @wayland-4
0000000000000000: 00000002 00000000 00010000 0001 01 77777 relative/wayland-5
";
        let out = parse_unix_sockets(table);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out.get("11111"),
            Some(&PathBuf::from("/run/user/1000/wayland-1"))
        );
    }
}
