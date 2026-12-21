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
pub const ICON: &[u8] = include_bytes!("../assets/icons/herdport.png");

// Also included from build.rs. Keep the paths mods request, but don't embed
// any of the upstream logo images in the executable.
#[allow(dead_code)]
pub const WINDOWS_ICON: &str = "assets/icons/herdport.ico";

#[allow(dead_code)]
pub fn artwork(path: &str) -> &str {
    match path {
        "defaults/frame/welcome/herdr.png" => "assets/icons/herdport.png",
        "defaults/mods/win98/art/logo.svg"
        | "defaults/mods/win98/icons/start.svg"
        | "defaults/mods/win98/icons/start-sm.svg"
        | "defaults/mods/win98/icons/update.svg"
        | "defaults/mods/win98/icons/update-sm.svg" => "assets/icons/herdport.svg",
        "defaults/mods/win98/img/about.png" => "assets/icons/herdport-98/about.png",
        "defaults/mods/win98/img/banner.png" => "assets/icons/herdport-98/banner.png",
        "defaults/mods/win98/img/banner@2x.png" => "assets/icons/herdport-98/banner@2x.png",
        "defaults/mods/win98/img/splash.png" => "assets/icons/herdport-98/splash.png",
        _ => path,
    }
}

pub const BIN_DIR: &str = ".local/share/herdport/bin";

pub fn session(raw: Option<String>) -> String {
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
            "HC_SOCKET",
            "HC_TERMINAL_SOCKET",
            "HC_TERMINAL_ID",
            "HC_SCOPE",
            "HC_SSH",
            "HC_INSTALL_DIR",
            "HERDPORT_SOCKET",
            "HERDR_APP_HOME",
            "HERDR_APP_UPDATE_EXPECTED",
            "HERDR_RELEASES_URL",
            "HERDR_CORE_DIRS",
            "HERDR_TELEMETRY_URL",
            "HERDR_FEEDBACK_URL",
        ] {
            std::env::remove_var(key);
        }
        std::env::set_var("HC_SESSION", name);
        std::env::set_var("HERDR_APP_NO_UPDATE", "1");
        std::env::set_var("HERDR_TELEMETRY", "0");
    }
}

pub fn app_home(home: impl FnOnce() -> PathBuf) -> PathBuf {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    env(HOME).unwrap_or_else(|| {
        env("XDG_CONFIG_HOME")
            .unwrap_or_else(|| home().join(".config"))
            .join(DIR)
    })
}

/// Translate only presentation text at the boundary. Leave source files, mod names and APIs intact.
pub fn display(text: &str) -> String {
    text.replace("HERDR_APP_HOME", HOME)
        .replace("herdr-app", DIR)
        .replace("Herdr", DISPLAY)
}

/// Adapt a small set of bundled UI labels *before* the shipped-file hashes are
/// calculated. Never rewrite user mods, JS identifiers, or the upstream cloud service.
pub fn builtin<'a>(path: &str, bytes: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
    use std::borrow::Cow;
    let retro = path.starts_with("win98/") && path.ends_with(".js");
    if !retro
        && !matches!(
            path,
            "workspace-chrome/main.js"
                | "menu/main.js"
                | "feedback/main.js"
                | "machine-add/herd.js"
                | "settings/pages/herd.js"
                | "welcome/main.js"
                | "palette/main.js"
                | "settings/pages/updates.js"
                | "settings/pages/alerts.js"
                | "settings/pages/privacy.js"
                | "settings/pages/look.js"
                | "whatsnew/main.js"
                | "whatsnew/release-notes.js"
        )
    {
        return Cow::Borrowed(bytes);
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Cow::Borrowed(bytes);
    };
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    for (pos, _) in text.match_indices("Herdr") {
        let after = &text[pos + "Herdr".len()..];
        let before = &text[..pos];
        let label = before.ends_with([' ', '"', '`'])
            || (retro && (before.ends_with('(') || before.ends_with("\\n")));
        if label && !after.starts_with(" Cloud") {
            out.push_str(&text[start..pos]);
            out.push_str(DISPLAY);
            start = pos + "Herdr".len();
        }
    }
    out.push_str(&text[start..]);
    Cow::Owned(
        out.replace("~/.config/herdr-app/", &format!("~/.config/{DIR}/"))
            .replace("herdr-app --skill", &format!("{DIR} --skill"))
            .replace(
                "Updates are turned off by HERDR_APP_NO_UPDATE.",
                "Updates are disabled for this private build.",
            )
            .into_bytes(),
    )
}

/// Only the ownership markers are different. Test sessions must never leave a keeper behind.
pub fn keeper(script: &str) -> String {
    if std::env::var("HC_SESSION").is_ok_and(|s| s.starts_with(TEST_PREFIX)) {
        return "return".into();
    }
    script
        .replace("HerdrAppWslKeepAwake", &format!("{DISPLAY}AppWslKeepAwake"))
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
        for name in [
            "",
            "default",
            "dev",
            "test-herdport-../x",
            "test-herdport-x y",
        ] {
            assert_eq!(session(Some(name.into())), SESSION);
        }
        assert_eq!(session(None), SESSION);
        assert_eq!(
            session(Some("test-herdport-smoke".into())),
            "test-herdport-smoke"
        );
    }

    #[test]
    fn branding_is_limited_to_bundled_labels() {
        let js = br#"comingFromHerdr("Welcome to Herdr", "Herdr Cloud")"#;
        assert_eq!(builtin("user/main.js", js).as_ref(), js);
        let expected = format!(r#"comingFromHerdr("Welcome to {DISPLAY}", "Herdr Cloud")"#);
        assert_eq!(builtin("welcome/main.js", js).as_ref(), expected.as_bytes());
    }

    #[test]
    fn the_window_setup_and_retro_theme_share_the_fork_mark() {
        // The standalone CLI integration test imports this module without
        // the GPUI host. Both harnesses can read the actual build output.
        mod embedded {
            include!(concat!(env!("OUT_DIR"), "/frame_mods.rs"));
            include!(concat!(env!("OUT_DIR"), "/default_mods.rs"));
        }

        let from = |items: &'static [(&str, &[u8])], path: &str| {
            items.iter().find(|(name, _)| *name == path).unwrap().1
        };
        let brand = from(embedded::FRAME_MODS, "welcome/herdr.png");
        assert_eq!(brand, ICON);
        assert_ne!(brand, include_bytes!("../defaults/frame/welcome/herdr.png"));
        for path in ["win98/icons/start.svg", "win98/icons/update-sm.svg"] {
            assert_eq!(
                from(embedded::DEFAULT_MODS, path),
                include_bytes!("../assets/icons/herdport.svg")
            );
        }
        assert_eq!(
            builtin("settings/pages/look.js", br#""Herdr 98""#).as_ref(),
            br#""HerdPort 98""#
        );
        assert_eq!(
            builtin("win98/sol.js", br#""Solitaire\nHerdr 98""#).as_ref(),
            br#""Solitaire\nHerdPort 98""#
        );
    }

    #[test]
    fn guest_discovery_never_probes_a_command_on_path() {
        let home = std::path::Path::new("/home/test with spaces");
        let fallback = PathBuf::from(format!("{}/{BIN_DIR}/herdr-core", home.display()));
        assert_eq!(guest_candidates(home, Some("hc")), [fallback.clone()]);
        assert_eq!(
            guest_candidates(home, Some("~/private/hc")),
            [home.join("private/hc"), fallback]
        );
    }

    #[test]
    fn private_cli_marker_is_mandatory() {
        assert!(private_version("hc 0.1.23-herdport"));
        assert!(!private_version("hc 0.1.23"));
        assert!(!private_version("0.1.23-herdport"));
    }
}
