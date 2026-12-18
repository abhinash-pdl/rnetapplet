# rnetapplet

A NetworkManager tray applet for wlroots-based Wayland compositors
(niri, Hyprland, Sway, river, …) that ship no built-in network UI.

The tray process stays resident and owns the NetworkManager connection and
state. The popup runs in a separate GTK process that the tray starts ahead
of time and keeps hidden, so the first click opens it instantly instead of
paying a cold start. Closing the popup only hides it; after a quiet period
it exits and the operating system reclaims its memory, and the tray warms a
fresh one the next time it is needed. The QR scanner is a short-lived
process of its own. Everything network-related happens in the popup: Wi-Fi
(connecting, passwords, the radio and airplane mode), the hotspot, saved
VPNs, QR-code connect, and connection details.

<p>
  <img src="docs/popup-dark.png" width="49%" alt="rnetapplet in a dark theme, password field expanded">
  <img src="docs/popup-light.png" width="49%" alt="rnetapplet in a light theme">
</p>

## Features

- Opens instantly: the popup is kept warm in the background, so a click maps an already-built window
- Nearby networks listed live with signal bands (2.4G/5G/6G), sorted by signal strength
- Every network row expands to a details card (connect/forget, band,
  saved state), so open and secured networks behave the same
- One-click connect to saved or open networks; saved networks stay
  listed with connect/forget even out of range
- Warns inside the popup and on the tray icon when a connection has no
  internet access, and when NetworkManager is unavailable
- Inline password entry: the applet acts as its own NetworkManager
  SecretAgent, so a wrong password can be retried without a dialog
- Enterprise (802.1X) Wi-Fi: connect with an identity and password right in
  the popup; advanced options (EAP method, phase-2 authentication,
  anonymous identity, domain suffix, CA/client certificates for EAP-TLS)
  live under an Advanced section in the network row, and saved enterprise
  networks prompt inline when they ask for a password again
- Hidden networks: join by name with open, WPA password, or enterprise
  credentials from the popup's hidden-network card
- Connected details now include IPv6 and BSSID, with copy buttons, plus a
  sign-in shortcut when the connection has no internet access
- Keyboard: `/` or Ctrl+F searches, arrow keys move between networks,
  Enter expands the top search result, Escape clears search, collapses,
  then closes
- Malformed passwords are rejected before they reach NetworkManager, and
  if a connect attempt fails, the previous network is re-activated
  automatically
- Connected details: IPv4, IPv6, gateway, DNS, band, BSSID, device, live up/down speeds
- Wi-Fi and all-networking (airplane) toggles, wired connection status
- Hotspot creation (with name and password)
- QR-code connect from a webcam or an image file
- Desktop notifications on connect/disconnect
- Settings shortcut that opens the system `nm-connection-editor`
- Tray icon follows the icon theme and the real state: signal, wired,
  hotspot, disconnected, no-internet, networking off
- Saved VPN connections listed with connect/disconnect
- Manual rescan button plus automatic live updates

## What it uses

| Part | Technology |
|---|---|
| Language | Rust (edition 2024) |
| GUI toolkit | GTK 4 |
| Popup layer | `wlr-layer-shell` (via gtk4-layer-shell) |
| Tray icon | StatusNotifierItem (via ksni) |
| NetworkManager API | D-Bus (via zbus / rusty-network-manager) |
| QR scanning | `rqrr` (decode) and `nokhwa` (webcam capture) |
| Async runtime | tokio (background multi-thread runtime) |

## Requirements

- A Wayland compositor that supports `wlr-layer-shell`
- NetworkManager running as the system network service (works with
  either the `wpa_supplicant` or `iwd` Wi-Fi backend, since the applet only
  uses NetworkManager's own D-Bus API, which is identical for both)
- A tray host with StatusNotifierItem support (e.g. the waybar `tray`
  module, swaync)
- Optional: a webcam for QR-code camera scanning
- Recommended: `xdg-desktop-portal` (plus the compositor's portal
  implementation) so the theme, colors and scale are known before the
  popup first renders

## Dependencies

Rust crates (fetched and built automatically by cargo):

`tokio`, `async-channel`, `anyhow`, `libc`, `tikv-jemallocator`,
`tikv-jemalloc-ctl`, `tracing`, `tracing-subscriber`, `zbus`,
`rusty-network-manager`, `ksni`, `serde`, `serde_json`, `futures-core`,
and, for the popup, `gtk4`, `gtk4-layer-shell`, `glib`, `gio`, `image`,
`rqrr`, `nokhwa`.

System packages:

Arch Linux:

```sh
sudo pacman -S gtk4 gtk4-layer-shell networkmanager nm-connection-editor \
  rustup pkgconf gcc
```

Debian/Ubuntu (trixie or newer):

```sh
sudo apt install libgtk-4-dev libgtk4-layer-shell-dev network-manager \
  network-manager-gnome cargo pkg-config gcc
```

Fedora:

```sh
sudo dnf install gtk4-devel gtk4-layer-shell-devel NetworkManager \
  nm-connection-editor cargo gcc
```

## Installation

### Prebuilt binary

Download the latest binary tarball from the
[releases page](https://github.com/abhinash-pdl/rnetapplet/releases) and
install it:

```sh
curl -LO \
  https://github.com/abhinash-pdl/rnetapplet/releases/download/v1.2.4/rnetapplet-1.2.4-x86_64-linux.tar.gz
curl -LO \
  https://github.com/abhinash-pdl/rnetapplet/releases/download/v1.2.4/rnetapplet-1.2.4-x86_64-linux.tar.gz.sha256
sha256sum -c rnetapplet-1.2.4-x86_64-linux.tar.gz.sha256
tar xzf rnetapplet-1.2.4-x86_64-linux.tar.gz
cd rnetapplet-1.2.4-x86_64-linux
sudo install -Dm755 rnetapplet /usr/bin/rnetapplet
sudo install -Dm755 rnetapplet-popup /usr/bin/rnetapplet-popup
sudo install -Dm644 rnetapplet.desktop /usr/share/applications/rnetapplet.desktop
sudo install -Dm644 rnetapplet.service /usr/lib/systemd/user/rnetapplet.service
```

On 64-bit ARM machines, use the `rnetapplet-1.2.4-aarch64-linux.tar.gz`
asset from the same release instead (same steps, same checksum flow with
its own `.sha256` file).

### cargo

```sh
cargo install --git https://github.com/abhinash-pdl/rnetapplet --features popup
```

Both binaries land in `~/.cargo/bin/` (`rnetapplet` and
`rnetapplet-popup`); the popup feature is required or the tray has no
window to open.

### From source with make

```sh
git clone https://github.com/abhinash-pdl/rnetapplet
cd rnetapplet
make build-release
sudo make install    # installs to /usr by default, honours PREFIX/DESTDIR
```

`make install` installs:

- `/usr/bin/rnetapplet`
- `/usr/bin/rnetapplet-popup`
- `/usr/share/applications/rnetapplet.desktop`
- `/usr/lib/systemd/user/rnetapplet.service`

Uninstall with `sudo make uninstall`.

### Arch Linux (PKGBUILDs)

AUR-style PKGBUILDs for local builds live in `aur/` (they are not published
to the AUR):

- `aur/rnetapplet` — build from the tagged source tarball:
  `cd aur/rnetapplet && makepkg -si`
- `aur/rnetapplet-bin` — install the prebuilt release binaries (no
  compilation): `cd aur/rnetapplet-bin && makepkg -si`
- `aur/rnetapplet-git` — build the latest git snapshot:
  `cd aur/rnetapplet-git && makepkg -si`

`makepkg -s` installs dependencies with sudo. Source and git builds need
network access once to fetch crates. All variants install a man page
(`rnetapplet.1`, also linked as `rnetapplet-popup.1`). On each release, CI
automatically updates the versions and checksums in the README and the
PKGBUILDs (`packaging/bump_release.py`).

## Autostart

Desktop file (any compositor or desktop; waits for the session bus,
settings portal, display and GPU before launching, so the theme and
colors always match):

```sh
mkdir -p ~/.config/autostart
cp /usr/share/applications/rnetapplet.desktop ~/.config/autostart/
```

systemd (works with most compositors):

```sh
systemctl --user enable --now rnetapplet
```

niri (`~/.config/niri/config.kdl`):

```kdl
spawn-at-startup "/usr/bin/rnetapplet"
```

Hyprland (`~/.config/hypr/hyprland.conf`):

```ini
exec-once = /usr/bin/rnetapplet
```

Sway (`~/.config/sway/config`):

```ini
exec /usr/bin/rnetapplet
```

## Running under systemd

The shipped unit (`rnetapplet.service`) runs per-user, stops with the
graphical session (`PartOf=graphical-session.target`), and restarts on
failure (`Restart=on-failure`). Manage it with systemd:

```sh
systemctl --user enable --now rnetapplet   # start now and at login
systemctl --user restart rnetapplet        # after updating or reinstalling
systemctl --user status rnetapplet
journalctl --user -u rnetapplet -f          # follow its logs
```

The user manager starts with a minimal environment. The applet works out
which Wayland session you are actually using on its own (it inspects the
live compositor sockets and the active VT), so the popup lands on the right
display even when several sessions are open. Variables it cannot infer,
though, such as `GTK_THEME`, `GDK_BACKEND`, scale and GPU/Mesa overrides, are
not carried over, which can make the popup render in a default theme, at a
different scale, or through a software-GL path. If that happens, give the
service the same environment as your session with a drop-in:

```sh
mkdir -p ~/.config/systemd/user/rnetapplet.service.d
cat > ~/.config/systemd/user/rnetapplet.service.d/10-desktop-env.conf <<'EOF'
[Service]
Environment=GTK_THEME=Materia-dark
Environment=GDK_BACKEND=wayland,x11
Environment=MESA_LOADER_DRIVER_OVERRIDE=iris
EOF
systemctl --user daemon-reload
systemctl --user restart rnetapplet
```

Set each `Environment=` line to match your own session. The applet itself
defaults `GDK_BACKEND=wayland,x11` when the variable is unset, so the main
things to mirror are the theme and any GPU/driver overrides. As an
alternative to a drop-in, import the session environment into the user
manager before the service starts (niri:
`spawn-at-startup "systemctl --user import-environment GTK_THEME GDK_BACKEND GDK_SCALE"`,
Hyprland: the same command in `exec-once`).

## Usage

- Left-click the tray icon to open or close the popup.
- Click anywhere outside the popup to dismiss it.
- Right-click the tray icon for the context menu (Open, Enable Wi-Fi, Rescan, Start/Stop Hotspot when a hotspot is saved or active, Restart applet, Quit).
- Click a network row (or its chevron) to expand its details.
- Use the row's Connect button to connect: saved and open networks connect
  immediately; secured networks reveal an inline password field first.

Command-line helpers:

```sh
rnetapplet --help            # list all options
rnetapplet --dump-aps        # scan and print networks, then exit
rnetapplet --wifi on|off     # toggle the Wi-Fi radio, then exit
rnetapplet --connect-saved "SSID"
```

Environment variables: `RUST_LOG` (log filter, default `info`),
`RNETAPPLET_NO_AUTO_FAILOVER=1` (disable the no-internet failover nudge),
`RNETAPPLET_POPUP_IDLE_SECS` (popup idle exit timeout, default 90;
0 disables), `RNETAPPLET_WAYLAND_DISPLAY` (force the Wayland socket the
popup child connects to), and `RNETAPPLET_TRACE=1` (per-frame animation
tracing).

The popup anchors next to the tray icon automatically (panel edge, bar
thickness and tray position are detected from COSMIC, Waybar and Quickshell
shell configs, including iNiR). If your shell gives it no usable position,
override it in `~/.config/rnetapplet/panel`:

```
edge=bottom
margin=8
thickness=48
along=end
output=HDMI-A-1
```

`edge` is `top`, `bottom`, `left` or `right`, `along` is `start`, `end` or
`center`; the other keys are optional.

## Memory

The applet is two processes so the always-on part stays lean:

| Process | Measured RSS | Notes |
|---|---|---|
| `rnetapplet` (tray daemon) | ~11–14 MB | Links 5 shared libraries; no GTK. Target: stay under 30 MB. |
| `rnetapplet-popup` (window, prewarmed) | ~60 MB | Hidden and ready for instant opens; ~20 MB proportional set size (PSS), since most of the footprint is the GTK stack shared with every other GTK app. |
| `rnetapplet-popup` (window, open) | ~80 MB | After the first open, the hidden popup retains ~73 MB (widget and icon caches stay resident for instant reopen) until it exits after the idle timeout (90 s by default), which reclaims all of it; the next open spawns a fresh ~60 MB prewarm. |

Measured on Arch Linux, 2026-12-12 (`grep VmRSS /proc/<pid>/status`;
proportional size via `/proc/<pid>/smaps_rollup` `Pss` line). The tray
keeps a jemalloc allocator tuned for prompt release (250 ms dirty decay,
immediate muzzy decay, no transparent hugepages) and logs its breakdown
every 5 minutes (`journalctl --user -u rnetapplet | grep "allocator stats"`).

## Troubleshooting

| Symptom | Likely cause / fix |
|---|---|
| No tray icon | No StatusNotifierItem host running; enable the waybar `tray` module. |
| Popup does not open | The compositor must support `wlr-layer-shell`. |
| Hotspot fails to start | The Wi-Fi driver does not support AP mode; check `journalctl -u NetworkManager`. |
| Hotspot disconnects Wi-Fi | Expected on single-radio cards: the same radio cannot stay on a network and host an AP at once. The applet restores the station automatically on stop. |
| Missing icons | Run `rnetapplet-popup --audit-icons` and look at the icon-theme audit. |
| Camera QR fails | Your user must be in the `video` group for `/dev/video*` access; test with `rnetapplet-popup --camera-test`. |
| Shows "no internet" on working Wi-Fi | Usually a captive portal or a failing connectivity check; the icon clears when NetworkManager reports full connectivity. |
| Popup theme differs when autostarted by systemd | The user manager did not inherit the compositor's environment. See [Running under systemd](#running-under-systemd) for the per-service drop-in or `import-environment` fix. |

## Development

```sh
cargo check
cargo test
cargo run -- --dump-aps
RUST_LOG=rnetapplet=debug cargo run
```

The code is split into `nm_client` (NetworkManager over D-Bus),
`secret_agent` (the NetworkManager SecretAgent implementation), `tray`
(the StatusNotifierItem), `session` (finds the Wayland display the user is
actually looking at), `ui` (the GTK4 + wlr-layer-shell popup), and `qr` /
`qr_scan` (QR decode and camera scanning). The resident process
(`rnetapplet`) owns the NetworkManager connection, the tray icon and the
background tokio runtime, and never loads GTK, so idle memory stays small.
The popup and the QR scanner each run in an `rnetapplet-popup` child process
(`--popup-child`, `--scan-qr`) that renders models streamed over a pipe and
sends commands back the same way. The tray starts the popup early
(`--prewarm`) and keeps it hidden; opening it just maps the already-built
window, and closing it hides it again until the idle timeout exits the
process. The QR scanner is short-lived. Building the tray alone needs no
GTK: plain `cargo build`; `--features popup` pulls the GUI stack for the
popup binary.

MSRV is Rust 1.92 (`rust-version` in `Cargo.toml`); CI pins `--locked`
dependencies.