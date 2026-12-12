use std::collections::BTreeSet;
use std::path::PathBuf;

fn store_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local/state"))
        })?;
    Some(base.join("rnetapplet").join("connected"))
}

pub fn hex_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn hex_decode(s: &str) -> Option<String> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(s.len() / 2);
    let raw = s.as_bytes();
    for pair in raw.chunks(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        bytes.push((hi * 16 + lo) as u8);
    }
    String::from_utf8(bytes).ok()
}

pub fn load() -> BTreeSet<String> {
    let Some(path) = store_path() else {
        return BTreeSet::new();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return BTreeSet::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut dropped = 0u32;
    let set: BTreeSet<String> = text
        .lines()
        .filter_map(|l| {
            let t = l.trim();
            if t.is_empty() {
                None
            } else if let Some(s) = hex_decode(t) {
                Some(s)
            } else {
                dropped += 1;
                None
            }
        })
        .collect();
    if dropped > 0 {
        tracing::warn!("dropped {dropped} invalid lines in connected-network list");
    }
    set
}

pub fn save(set: &BTreeSet<String>) {
    let Some(path) = store_path() else {
        return;
    };
    let Some(dir) = path.parent() else {
        return;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        if let Err(e) = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
        {
            tracing::warn!("could not create {}: {e}", dir.display());
            return;
        }
    }
    #[cfg(not(unix))]
    if let Err(e) = std::fs::create_dir_all(dir) {
        tracing::warn!("could not create {}: {e}", dir.display());
        return;
    }
    let mut text = String::new();
    for ssid in set {
        text.push_str(&hex_encode(ssid));
        text.push('\n');
    }
    let tmp = dir.join(format!("connected.tmp.{}", std::process::id()));
    let write_result = (|| -> std::io::Result<()> {
        use std::io::Write as _;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, &path)?;
        #[cfg(unix)]
        std::fs::File::open(dir)?.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&tmp);
        tracing::warn!("could not write {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip_handles_odd_ssid_bytes() {
        for ssid in ["Poudel", "caf\u{e9} \u{2603}", "\u{0}a b", ""] {
            assert_eq!(hex_decode(&hex_encode(ssid)).as_deref(), Some(ssid));
        }
    }

    #[test]
    fn hex_decode_rejects_garbage() {
        assert!(hex_decode("zz").is_none());
        assert!(hex_decode("abc").is_none());
    }
}
