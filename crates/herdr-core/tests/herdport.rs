//! Check isolation before starting any process that might connect to a core.
use herdr_core::{brand, paths::Paths};
use std::path::Path;
use std::process::Command;

#[test]
fn herdport_ignores_inherited_upstream_endpoints() {
    if std::env::var_os("HERDPORT_PATH_CHILD").is_none() {
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "herdport_ignores_inherited_upstream_endpoints", "--nocapture"])
            .env("HERDPORT_PATH_CHILD", "1")
            .env("HC_SOCKET", "/upstream/official.sock")
            .env_remove(brand::SOCKET_ENV)
            .env_remove("HC_SESSION")
            .env("XDG_RUNTIME_DIR", "/hp-test/run")
            .env("XDG_CONFIG_HOME", "/hp-test/config")
            .env("XDG_STATE_HOME", "/hp-test/state")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    assert_ne!(brand::DIR, "herdr-core");
    assert_ne!(brand::SESSION, "default");
    assert_ne!(brand::SOCKET_ENV, "HC_SOCKET");
    let p = Paths::from_env().unwrap();
    assert_eq!(p.state, Path::new("/hp-test/state").join(brand::DIR).join(brand::SESSION));
    assert_eq!(p.config, Path::new("/hp-test/config").join(brand::DIR).join("config.toml"));
    if cfg!(windows) {
        assert!(p.socket.to_string_lossy().contains(&format!(r"\pipe\{}-", brand::DIR)));
        assert!(p.socket.to_string_lossy().ends_with(&format!("-{}.sock", brand::SESSION)));
    } else {
        let run = Path::new("/hp-test/run").join(brand::DIR);
        assert_eq!(p.socket, run.join(format!("{}.sock", brand::SESSION)));
        assert_eq!(p.holder_socket, run.join(format!("{}.holder.sock", brand::SESSION)));
    }
}

#[test]
fn herdport_version_distinguishes_an_official_binary_in_a_private_directory() {
    let out = Command::new(env!("CARGO_BIN_EXE_herdr-core")).arg("--version").output().unwrap();
    assert!(out.status.success());
    assert!(brand::is_ours(String::from_utf8(out.stdout).unwrap().trim()));
    assert!(!brand::is_ours("hc 0.1.23"));
}
