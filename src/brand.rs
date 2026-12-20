//! Process identity and storage boundaries shared by all HerdPort entry points.
use std::path::PathBuf;

pub const DISPLAY: &str = "HerdPort";
pub const DIR: &str = "herdport";
pub const HOME: &str = "HERDPORT_HOME";
pub const CONTROL: &str = "herdport.sock";
#[cfg(target_os = "macos")]
pub const INSTALL_CLI_LINK: bool = false;
pub const UPDATES: Option<&str> = None;
pub const MARKER: &str = "-herdport";
pub const WSL: Option<&str> = if cfg!(windows) { Some("Ubuntu") } else { None };
pub const TEST_PREFIX: &str = "test-herdport-";
pub const SESSION_ENV: &str = "HERDPORT_SESSION";
pub const APP_ID: &str = "local.herdport.app";
pub const SESSION: &str = DIR;
pub const BIN_DIR: &str = ".local/share/herdport/bin";

fn session(raw: Option<String>) -> String {
    raw.filter(|s| {
        s.starts_with(TEST_PREFIX)
            && s.len() <= 32
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
    .unwrap_or_else(|| SESSION.to_owned())
}

/// Called once at process entry, before the CLI, single-instance lookup or GPUI.
pub fn init() {
    let name = session(std::env::var(SESSION_ENV).ok());
    // SAFETY: there are no application threads at this point.
    unsafe {
        for key in [
            "HC_SOCKET", "HC_TERMINAL_SOCKET", "HC_TERMINAL_ID", "HC_SCOPE",
            "HC_SSH", "HC_INSTALL_DIR", "HERDPORT_SOCKET", "HERDR_APP_HOME",
            "HERDR_APP_UPDATE_EXPECTED", "HERDR_RELEASES_URL", "HERDR_CORE_DIRS",
            "HERDR_TELEMETRY_URL", "HERDR_FEEDBACK_URL",
        ] {
            std::env::remove_var(key);
        }
        std::env::set_var("HC_SESSION", name);
        std::env::set_var("HERDR_APP_NO_UPDATE", "1");
        std::env::set_var("HERDR_TELEMETRY", "0");
    }
}

pub fn app_home(home: impl FnOnce() -> PathBuf) -> PathBuf {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    env(HOME).unwrap_or_else(|| {
        env("XDG_CONFIG_HOME").unwrap_or_else(|| home().join(".config")).join(DIR)
    })
}

/// Translate only presentation text at the boundary. Leave source files, mod names and APIs intact.
pub fn display(text: &str) -> String {
    text.replace("HERDR_APP_HOME", HOME)
        .replace("herdr-app", DIR)
        .replace("Herdr", DISPLAY)
}

/// Only the ownership markers are different. Test sessions must never leave a keeper behind.
pub fn keeper(script: &str) -> String {
    if std::env::var("HC_SESSION").is_ok_and(|s| s.starts_with(TEST_PREFIX)) {
        return "return".into();
    }
    script.replace("HerdrAppWslKeepAwake", &format!("{DISPLAY}AppWslKeepAwake"))
        .replace("herdr-app-keep-awake", &format!("{DIR}-keep-awake"))
}

/// Construct Linux paths as strings because Windows PathBuf::join would insert backslashes.
pub fn guest_candidates(home: &std::path::Path, configured: Option<&str>) -> Vec<PathBuf> {
    let home = home.to_string_lossy();
    let mut candidates = Vec::new();
    if let Some(path) = configured {
        if let Some(rest) = path.strip_prefix("~/") {
            candidates.push(PathBuf::from(format!("{home}/{rest}")));
        } else if path.starts_with('/') {
            candidates.push(PathBuf::from(path));
        }
    }
    let installed = PathBuf::from(format!("{home}/{BIN_DIR}/herdr-core"));
    if !candidates.contains(&installed) {
        candidates.push(installed);
    }
    candidates
}

pub fn private_version(v: &str) -> bool {
    v.starts_with("hc ") && v.ends_with(MARKER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_dedicated_test_sessions_can_override_the_fork() {
        for name in ["", "default", "dev", "test-herdport-../x", "test-herdport-x y"] {
            assert_eq!(session(Some(name.into())), SESSION);
        }
        assert_eq!(session(None), SESSION);
        assert_eq!(session(Some("test-herdport-smoke".into())), "test-herdport-smoke");
    }

    #[test]
    fn guest_discovery_never_probes_a_command_on_path() {
        let home = std::path::Path::new("/home/test with spaces");
        let fallback = PathBuf::from(format!("{}/{BIN_DIR}/herdr-core", home.display()));
        assert_eq!(guest_candidates(home, Some("hc")), [fallback.clone()]);
        assert_eq!(guest_candidates(home, Some("~/private/hc")), [home.join("private/hc"), fallback]);
    }

    #[test]
    fn private_cli_marker_is_mandatory() {
        assert!(private_version("hc 0.1.23-herdport"));
        assert!(!private_version("hc 0.1.23"));
        assert!(!private_version("0.1.23-herdport"));
    }
}
