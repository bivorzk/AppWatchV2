//! Explicitly invoked installation of the public inspection CA for the current Windows user.
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};

pub fn trust_user_root(certificate: &Path) -> Result<(), String> {
    if !certificate.is_file() {
        return Err("The inspection certificate is unavailable. Start the proxy first.".into());
    }
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .ok_or("Windows system directory is unavailable")?;
    let result = Command::new(system.join("System32").join("certutil.exe"))
        .args(["-user", "-addstore", "Root"])
        .arg(certificate)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|error| format!("Could not start certutil: {error}"))?;
    if result.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&result.stderr);
        Err(format!(
            "Could not trust the certificate: {}",
            detail.trim()
        ))
    }
}
