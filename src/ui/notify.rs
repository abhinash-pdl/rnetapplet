pub(crate) fn send(summary: &str, body: &str) {
    match std::process::Command::new("notify-send")
        .arg("rnetapplet")
        .arg(format!("{summary}: {body}"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => {
            tracing::warn!("could not launch notify-send: {e}");
        }
    }
}
