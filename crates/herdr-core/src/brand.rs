//! Identity of this build. Keep the wire protocol, CLI name and executable filenames upstream-compatible.
pub const DISPLAY: &str = "HerdPort Core";
pub const DIR: &str = "herdport-core";
pub const SESSION: &str = "herdport";
pub const SOCKET_ENV: &str = "HERDPORT_SOCKET";
pub const BIN: &str = ".local/share/herdport/bin";
pub const MAC_ROOT: &str = ".local/share/herdport/core";
pub const BUNDLE_ID: &str = "local.herdport.core";
pub const JOB_PREFIX: &str = "local.herdport.core.";
pub const JOB_DIR: &str = "hp-launchd-";
pub const WINDOWS_DIR: &str = r"Programs\herdport-core";
pub const WINDOWS_EXE: &str = r".\AppData\Local\Programs\herdport-core\herdr-core.exe";
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-herdport");
pub const MARKER: &str = "-herdport";
pub const RELEASE_ENV: &str = "HERDPORT_RELEASES_URL";
pub const RELEASE_DIR: &str = ".local/share/herdport/releases";

/// Other-architecture uploads use a local release tree unless the owner provides a private mirror.
pub fn releases() -> String {
    std::env::var(RELEASE_ENV)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("file://{}", std::env::home_dir().unwrap_or_default().join(RELEASE_DIR).display()))
        .trim_end_matches('/')
        .into()
}

pub fn is_ours(version: &str) -> bool {
    version.starts_with("hc ") && version.ends_with(MARKER)
}

/// The standalone Windows installer writes to the upstream install location and modifies PATH.
/// Only an explicitly supplied private installer can be used for a native Windows *server*.
pub fn windows_installer() -> std::io::Result<Vec<u8>> {
    let home = std::env::home_dir().ok_or_else(|| std::io::Error::other("no home directory"))?;
    std::fs::read(home.join(RELEASE_DIR).join("core/install.ps1"))
}
