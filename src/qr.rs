use anyhow::{Context, Result};
use image::GrayImage;

use crate::state::{BackendCmd, Secret, Ssid};

#[derive(Debug, Clone, PartialEq)]
pub enum WifiSecurity {
    Open,
    Wpa,
    Sae,
    Wep,
    Unknown(String),
}

fn wifi_body(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    if trimmed
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("WIFI:"))
    {
        Some(&trimmed[5..])
    } else {
        None
    }
}

fn has_wifi_prefix(content: &str) -> bool {
    content
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("WIFI:"))
}

#[derive(Debug, Clone, PartialEq)]
pub struct WifiQr {
    pub ssid: String,
    pub password: Option<Secret>,
    pub hidden: bool,
    pub security: WifiSecurity,
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn split_fields(s: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            cur.push(c);
            if let Some(n) = chars.next() {
                cur.push(n);
            }
        } else if c == ';' {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

fn split_kv(field: &str) -> Option<(String, String)> {
    let mut key = String::new();
    let mut chars = field.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            key.push(c);
            if let Some(n) = chars.next() {
                key.push(n);
            }
        } else if c == ':' {
            let value: String = chars.collect();
            return Some((unescape(&key), unescape(&value)));
        } else {
            key.push(c);
        }
    }
    None
}

pub fn parse_wifi_qr(text: &str) -> Option<WifiQr> {
    let body = wifi_body(text)?;
    let mut ssid = None;
    let mut password = None;
    let mut hidden = false;
    let mut security = WifiSecurity::Open;
    let mut saw_t = false;
    for field in split_fields(body) {
        if field.is_empty() {
            continue;
        }
        let Some((k, v)) = split_kv(&field) else {
            continue;
        };
        match k.to_ascii_uppercase().as_str() {
            "S" => ssid = Some(v),
            "P" => {
                password = if v.is_empty() {
                    None
                } else {
                    Some(Secret::from(v))
                };
            }
            "H" => hidden = matches!(v.to_ascii_lowercase().as_str(), "true" | "1"),
            "T" => {
                let t = v.to_ascii_uppercase();
                if t.is_empty() {
                    continue;
                }
                saw_t = true;
                security = match t.as_str() {
                    "NOPASS" => WifiSecurity::Open,
                    "WEP" => WifiSecurity::Wep,
                    "WPA" | "WPA2" | "WPA3" => WifiSecurity::Wpa,
                    "SAE" => WifiSecurity::Sae,
                    other => WifiSecurity::Unknown(other.to_string()),
                };
            }
            _ => {}
        }
    }
    let ssid = ssid.filter(|s| !s.is_empty() && s.len() <= 32)?;
    if !saw_t && password.is_some() {
        security = WifiSecurity::Wpa;
    }
    Some(WifiQr {
        ssid,
        password,
        hidden,
        security,
    })
}

fn stretch_lut(gray: &GrayImage) -> [u8; 256] {
    let mut hist = [0u32; 256];
    let mut total = 0u32;
    for p in gray.pixels() {
        hist[p[0] as usize] += 1;
        total += 1;
    }
    let mut lut = [0u8; 256];
    if total == 0 {
        return lut;
    }
    let lo_cut = (total / 100).max(1);
    let hi_cut = total.saturating_sub(lo_cut).max(1);
    let mut acc = 0u32;
    let mut lo = 255u32;
    let mut hi = 0u32;
    for (v, count) in hist.iter().enumerate() {
        acc += *count;
        if lo == 255 && acc >= lo_cut {
            lo = v as u32;
        }
        if acc >= hi_cut {
            hi = v as u32;
            break;
        }
    }
    if hi <= lo {
        for (i, slot) in lut.iter_mut().enumerate() {
            *slot = i as u8;
        }
        return lut;
    }
    for (i, slot) in lut.iter_mut().enumerate() {
        let v = i as u32;
        *slot = (((v.saturating_sub(lo)) * 255) / (hi - lo).max(1)).min(255) as u8;
    }
    lut
}

fn gamma_lut() -> [u8; 256] {
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = (255.0 * (i as f64 / 255.0).powf(2.2)).round() as u8;
    }
    lut
}

fn scan_with(gray: &GrayImage, map: impl Fn(u8) -> u8) -> Option<String> {
    let (w, h) = gray.dimensions();
    let mut prepared =
        rqrr::PreparedImage::prepare_from_greyscale(w as usize, h as usize, |x, y| {
            map(gray.get_pixel(x as u32, y as u32)[0])
        });
    for grid in prepared.detect_grids() {
        if let Ok((_, content)) = grid.decode()
            && has_wifi_prefix(&content)
        {
            return Some(content);
        }
    }
    None
}

fn try_variant(gray: &GrayImage, lut: &[u8; 256], invert: bool) -> Option<WifiQr> {
    scan_with(gray, |p| {
        let v = lut[p as usize];
        if invert { 255 - v } else { v }
    })
    .and_then(|c| parse_wifi_qr(&c))
}

pub(crate) fn decode_gray_variants(gray: &GrayImage) -> Option<WifiQr> {
    let lut = stretch_lut(gray);
    try_variant(gray, &lut, false)
        .or_else(|| try_variant(gray, &lut, true))
        .or_else(|| scan_with(gray, |p| p).and_then(|c| parse_wifi_qr(&c)))
}

fn upscale_nearest(gray: &GrayImage, factor: u32) -> GrayImage {
    let (w, h) = gray.dimensions();
    image::imageops::resize(
        gray,
        w.saturating_mul(factor).max(1),
        h.saturating_mul(factor).max(1),
        image::imageops::FilterType::Nearest,
    )
}

fn otsu_lut(gray: &GrayImage) -> [u8; 256] {
    let mut hist = [0u64; 256];
    let mut total = 0u64;
    for p in gray.pixels() {
        hist[p[0] as usize] += 1;
        total += 1;
    }
    let mut lut = [0u8; 256];
    if total == 0 {
        return lut;
    }
    let sum: u64 = hist
        .iter()
        .enumerate()
        .map(|(v, count)| v as u64 * *count)
        .sum();
    let mut sum_bg = 0u64;
    let mut weight_bg = 0u64;
    let mut best = -1.0f64;
    let mut threshold = 127u32;
    for (v, count) in hist.iter().enumerate() {
        weight_bg += *count;
        if weight_bg == 0 || weight_bg == total {
            continue;
        }
        sum_bg += v as u64 * *count;
        let weight_fg = total - weight_bg;
        let mean_bg = sum_bg as f64 / weight_bg as f64;
        let mean_fg = (sum - sum_bg) as f64 / weight_fg as f64;
        let between =
            weight_bg as f64 * weight_fg as f64 * (mean_bg - mean_fg) * (mean_bg - mean_fg);
        if between > best {
            best = between;
            threshold = v as u32;
        }
    }
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = if (i as u32) > threshold { 255 } else { 0 };
    }
    lut
}

fn blur3(gray: &GrayImage) -> GrayImage {
    let (w, h) = gray.dimensions();
    let mut out = GrayImage::new(w, h);
    if w == 0 || h == 0 {
        return out;
    }
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0u32;
            let mut n = 0u32;
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let cx = (x as i32 + dx).clamp(0, w as i32 - 1) as u32;
                    let cy = (y as i32 + dy).clamp(0, h as i32 - 1) as u32;
                    sum += gray.get_pixel(cx, cy)[0] as u32;
                    n += 1;
                }
            }
            out.put_pixel(x, y, image::Luma([(sum / n.max(1)) as u8]));
        }
    }
    out
}

fn center_crop(gray: &GrayImage) -> GrayImage {
    let (w, h) = gray.dimensions();
    let cw = (w / 2).max(1);
    let ch = (h / 2).max(1);
    image::imageops::crop_imm(gray, (w - cw) / 2, (h - ch) / 2, cw, ch).to_image()
}

pub(crate) fn decode_gray_exhaustive(gray: &GrayImage) -> Option<WifiQr> {
    let gamma = gamma_lut();
    if let Some(qr) = try_variant(gray, &gamma, false) {
        return Some(qr);
    }
    if let Some(qr) = try_variant(gray, &gamma, true) {
        return Some(qr);
    }
    let otsu = otsu_lut(gray);
    if let Some(qr) = try_variant(gray, &otsu, false) {
        return Some(qr);
    }
    if let Some(qr) = try_variant(gray, &otsu, true) {
        return Some(qr);
    }
    let blurred = blur3(gray);
    let blur_lut = stretch_lut(&blurred);
    if let Some(qr) = try_variant(&blurred, &blur_lut, false) {
        return Some(qr);
    }
    if let Some(qr) = try_variant(&blurred, &blur_lut, true) {
        return Some(qr);
    }
    let (w, h) = gray.dimensions();
    if w.saturating_mul(h) <= 4_000_000 {
        let up = upscale_nearest(gray, 2);
        let lut = stretch_lut(&up);
        if let Some(qr) = try_variant(&up, &lut, false) {
            return Some(qr);
        }
        if let Some(qr) = try_variant(&up, &lut, true) {
            return Some(qr);
        }
    }
    let center = center_crop(gray);
    let lut = stretch_lut(&center);
    if let Some(qr) = try_variant(&center, &lut, false) {
        return Some(qr);
    }
    try_variant(&center, &lut, true)
}

pub fn decode_wifi_qr(bytes: &[u8]) -> Result<WifiQr> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    let mut original = reader.decode().context("not a readable image")?.to_luma8();
    const MAX_DIM: u32 = 1280;
    let (w, h) = original.dimensions();
    if w.max(h) > MAX_DIM {
        let s = MAX_DIM as f32 / w.max(h) as f32;
        original = image::imageops::resize(
            &original,
            ((w as f32 * s) as u32).max(1),
            ((h as f32 * s) as u32).max(1),
            image::imageops::FilterType::Triangle,
        );
    }
    decode_gray_variants(&original)
        .or_else(|| decode_gray_exhaustive(&original))
        .ok_or_else(|| anyhow::anyhow!("no Wi-Fi QR payload found"))
}

pub fn route(qr: &WifiQr) -> Option<BackendCmd> {
    let ssid = Ssid::from(qr.ssid.clone());
    let psk = qr
        .password
        .as_deref()
        .filter(|p| crate::ui::enterprise::password_problem(p).is_none());
    match &qr.security {
        WifiSecurity::Open if !qr.hidden => Some(BackendCmd::ConnectOpen(ssid)),
        WifiSecurity::Open => Some(BackendCmd::ConnectHidden {
            ssid,
            psk: Secret::from(""),
            identity: String::new(),
            enterprise: false,
            options: crate::state::EnterpriseOptions::default(),
        }),
        WifiSecurity::Wpa if qr.hidden => match psk {
            Some(p) => Some(BackendCmd::ConnectHidden {
                ssid,
                psk: Secret::from(p),
                identity: String::new(),
                enterprise: false,
                options: crate::state::EnterpriseOptions::default(),
            }),
            None => Some(BackendCmd::OpenHidden { ssid }),
        },
        WifiSecurity::Wpa => match psk {
            Some(p) => Some(BackendCmd::ConnectSecure {
                ssid,
                psk: Secret::from(p),
            }),
            None => Some(BackendCmd::ExpandRow(ssid)),
        },
        WifiSecurity::Sae | WifiSecurity::Wep | WifiSecurity::Unknown(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_open() {
        let qr = parse_wifi_qr("WIFI:S:Coffee;T:nopass;;").unwrap();
        assert_eq!(qr.ssid, "Coffee");
        assert_eq!(qr.security, WifiSecurity::Open);
        assert!(!qr.hidden);
    }

    #[test]
    fn parse_wpa_hidden() {
        let qr = parse_wifi_qr("WIFI:S:Home;T:WPA;P:hunter2;H:true;;").unwrap();
        assert_eq!(qr.ssid, "Home");
        assert_eq!(qr.password.as_deref(), Some("hunter2"));
        assert!(qr.hidden);
        assert_eq!(qr.security, WifiSecurity::Wpa);
    }

    #[test]
    fn parse_escapes() {
        let qr = parse_wifi_qr(r"WIFI:S:My\;Net;T:WPA;P:a\:b\\c;;").unwrap();
        assert_eq!(qr.ssid, "My;Net");
        assert_eq!(qr.password.as_deref(), Some("a:b\\c"));
    }

    #[test]
    fn parse_rejects_garbage() {
        assert!(parse_wifi_qr("hello").is_none());
        assert!(parse_wifi_qr("WIFI:T:WPA;P:x;;").is_none());
        assert!(parse_wifi_qr("WIFI:S:;;").is_none());
    }

    #[test]
    fn route_maps_flows() {
        let open = WifiQr {
            ssid: "C".into(),
            password: None,
            hidden: false,
            security: WifiSecurity::Open,
        };
        assert!(matches!(route(&open), Some(BackendCmd::ConnectOpen(_))));
        let wep = WifiQr {
            security: WifiSecurity::Wep,
            ..open.clone()
        };
        assert!(route(&wep).is_none());
    }

    #[test]
    fn route_expands_when_the_password_is_missing() {
        let bare = WifiQr {
            ssid: "C".into(),
            password: None,
            hidden: false,
            security: WifiSecurity::Wpa,
        };
        assert!(matches!(route(&bare), Some(BackendCmd::ExpandRow(_))));
        let bare_hidden = WifiQr {
            hidden: true,
            ..bare.clone()
        };
        assert!(matches!(
            route(&bare_hidden),
            Some(BackendCmd::OpenHidden { .. })
        ));
    }

    #[test]
    fn invalid_password_routes_to_prompt_not_connect() {
        let visible = WifiQr {
            ssid: "C".into(),
            password: Some(Secret::from("hunter2")),
            hidden: false,
            security: WifiSecurity::Wpa,
        };
        assert!(matches!(route(&visible), Some(BackendCmd::ExpandRow(_))));
        let hidden = WifiQr {
            hidden: true,
            ..visible.clone()
        };
        assert!(matches!(
            route(&hidden),
            Some(BackendCmd::OpenHidden { .. })
        ));
    }

    #[test]
    fn parse_lowercase_prefix_and_empty_password() {
        let qr = parse_wifi_qr("wifi:S:Cafe;t:nopass;;").unwrap();
        assert_eq!(qr.security, WifiSecurity::Open);
        let open = parse_wifi_qr("WIFI:S:Open;P:;").unwrap();
        assert_eq!(open.security, WifiSecurity::Open);
        assert!(open.password.is_none());
        let wpa = parse_wifi_qr("WIFI:S:Home;P:hunter22;;").unwrap();
        assert_eq!(wpa.security, WifiSecurity::Wpa);
    }

    #[test]
    fn parse_rejects_overlong_ssid() {
        assert!(parse_wifi_qr(&format!("WIFI:S:{};T:nopass;;", "a".repeat(33))).is_none());
        assert!(parse_wifi_qr(&format!("WIFI:S:{};T:nopass;;", "a".repeat(32))).is_some());
        assert!(parse_wifi_qr(&format!("WIFI:S:{};T:nopass;;", "é".repeat(17))).is_none());
    }

    #[test]
    fn sae_does_not_route_to_psk() {
        let qr = parse_wifi_qr("WIFI:S:Home;T:SAE;P:hunter22;;").unwrap();
        assert_eq!(qr.security, WifiSecurity::Sae);
        assert!(route(&qr).is_none());
    }

    #[test]
    fn enterprise_qr_never_routes() {
        let eap = parse_wifi_qr("WIFI:S:Corp;T:WPA2-EAP;P:secret;;").unwrap();
        assert!(matches!(eap.security, WifiSecurity::Unknown(_)));
        assert!(route(&eap).is_none());
    }

    #[test]
    fn empty_type_falls_back_to_missing() {
        let qr = parse_wifi_qr("WIFI:S:Home;T:;P:hunter2;;").unwrap();
        assert_eq!(qr.security, WifiSecurity::Wpa);
    }

    #[test]
    fn hidden_wpa_with_password_routes_hidden() {
        let qr = WifiQr {
            ssid: "H".into(),
            password: Some(Secret::from("hunter22")),
            hidden: true,
            security: WifiSecurity::Wpa,
        };
        assert!(matches!(route(&qr), Some(BackendCmd::ConnectHidden { .. })));
    }

    #[test]
    fn password_is_redacted_in_debug() {
        let qr = WifiQr {
            ssid: "H".into(),
            password: Some(Secret::from("hunter2")),
            hidden: false,
            security: WifiSecurity::Wpa,
        };
        let shown = format!("{qr:?}");
        assert!(!shown.contains("hunter2"), "password leaked: {shown}");
    }

    fn qr_png(payload: &str, invert: bool) -> Vec<u8> {
        let code = qrcode::QrCode::new(payload.as_bytes()).expect("qr content");
        let mut img = code.render::<image::Luma<u8>>().quiet_zone(false).build();
        if invert {
            image::imageops::invert(&mut img);
        }
        let mut bytes = Vec::new();
        image::DynamicImage::ImageLuma8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .expect("png encode");
        bytes
    }

    #[test]
    fn round_trip_qr_from_generated_image() {
        let qr = decode_wifi_qr(&qr_png("WIFI:S:Cafe;T:WPA;P:hunter2;;", false)).expect("decode");
        assert_eq!(qr.ssid, "Cafe");
        assert_eq!(qr.password.as_deref(), Some("hunter2"));
        assert_eq!(qr.security, WifiSecurity::Wpa);
    }

    #[test]
    fn stretch_lut_ignores_outlier_pixels() {
        let mut img = GrayImage::new(100, 100);
        for (i, p) in img.pixels_mut().enumerate() {
            *p = image::Luma([if i % 2 == 0 { 100 } else { 200 }]);
        }
        for x in 0..20 {
            img.put_pixel(x, 0, image::Luma([0]));
            img.put_pixel(x, 99, image::Luma([255]));
        }
        let lut = stretch_lut(&img);
        assert_eq!(lut[100], 0);
        assert_eq!(lut[200], 255);
        assert_eq!(lut[50], 0);
    }

    #[test]
    fn gamma_lut_darkens_midtones_monotonically() {
        let lut = gamma_lut();
        assert_eq!(lut[0], 0);
        assert_eq!(lut[255], 255);
        assert!(lut[128] < 100, "got {}", lut[128]);
        assert!(lut.windows(2).all(|w| w[0] <= w[1]));
    }

    fn small_qr_canvas(washed: bool) -> GrayImage {
        let code = qrcode::QrCode::new(b"WIFI:S:Cafe;T:WPA;P:hunter2;;").expect("qr content");
        let img = code.render::<image::Luma<u8>>().quiet_zone(false).build();
        let (w, h) = img.dimensions();
        let small = image::imageops::resize(
            &img,
            (w / 3).max(1),
            (h / 3).max(1),
            image::imageops::FilterType::Nearest,
        );
        let mut canvas = GrayImage::from_pixel(320, 320, image::Luma([255]));
        let (sw, sh) = small.dimensions();
        for y in 0..sh {
            for x in 0..sw {
                canvas.put_pixel(110 + x, 110 + y, *small.get_pixel(x, y));
            }
        }
        if washed {
            for p in canvas.pixels_mut() {
                p[0] = if p[0] < 128 { 108 } else { 188 };
            }
        }
        canvas
    }

    #[test]
    fn exhaustive_decodes_small_qr_in_frame() {
        let canvas = small_qr_canvas(false);
        let qr = decode_gray_exhaustive(&canvas).expect("decode small");
        assert_eq!(qr.ssid, "Cafe");
    }

    #[test]
    fn washed_out_qr_decodes() {
        let canvas = small_qr_canvas(true);
        let qr = decode_gray_variants(&canvas)
            .or_else(|| decode_gray_exhaustive(&canvas))
            .expect("decode washed");
        assert_eq!(qr.ssid, "Cafe");
        assert_eq!(qr.password.as_deref(), Some("hunter2"));
    }

    #[test]
    fn otsu_lut_separates_bimodal_image() {
        let mut img = GrayImage::new(100, 100);
        for (x, p) in img.pixels_mut().enumerate() {
            *p = image::Luma([if x % 100 < 50 { 20 } else { 220 }]);
        }
        let lut = otsu_lut(&img);
        assert_eq!(lut[20], 0);
        assert_eq!(lut[220], 255);
    }

    #[test]
    fn blur3_damps_checkerboard_noise() {
        let mut img = GrayImage::new(32, 32);
        for y in 0..32 {
            for x in 0..32 {
                img.put_pixel(x, y, image::Luma([if (x + y) % 2 == 0 { 0 } else { 255 }]));
            }
        }
        let blurred = blur3(&img);
        let center = blurred.get_pixel(16, 16)[0];
        assert!((100..=160).contains(&center), "center={center}");
    }

    #[test]
    fn noisy_small_qr_decodes_exhaustive() {
        let mut canvas = small_qr_canvas(false);
        for y in 0..canvas.height() {
            for x in 0..canvas.width() {
                let v = canvas.get_pixel(x, y)[0] as i32;
                let noise = if (x + y) % 2 == 0 { 38 } else { -38 };
                let nv = (v + noise).clamp(0, 255) as u8;
                canvas.put_pixel(x, y, image::Luma([nv]));
            }
        }
        let qr = decode_gray_exhaustive(&canvas).expect("decode noisy");
        assert_eq!(qr.ssid, "Cafe");
    }

    #[test]
    fn round_trip_inverted_qr_from_generated_image() {
        let qr = decode_wifi_qr(&qr_png("WIFI:S:Cafe;T:nopass;;", true)).expect("decode");
        assert_eq!(qr.ssid, "Cafe");
        assert_eq!(qr.security, WifiSecurity::Open);
    }
}
