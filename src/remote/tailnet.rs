//! Tailscale runs on the desktop. The guest's SSH client gets only numeric peer addresses.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::Value;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Peer {
    pub id: String,
    pub name: String,
    pub os: String,
    pub online: bool,
    pub possible_app: bool,
    pub ip: IpAddr,
    pub route: Route,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Route {
    Direct,
    PeerRelay,
    Derp,
    Unknown,
}

pub(crate) fn is_tailnet(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => matches!(a.octets(), [100, 64..=127, _, _]),
        IpAddr::V6(a) => a.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

fn nonempty(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn route(p: &Value) -> Route {
    // Relay is the home DERP even for idle or direct peers.
    if p["Active"] != true || p["Online"] != true {
        Route::Unknown
    } else if nonempty(&p["CurAddr"]).is_some() {
        Route::Direct
    } else if nonempty(&p["PeerRelay"]).is_some() {
        Route::PeerRelay
    } else if nonempty(&p["Relay"]).is_some() {
        Route::Derp
    } else {
        Route::Unknown
    }
}

fn addresses(v: &Value) -> impl Iterator<Item = IpAddr> + '_ {
    v["TailscaleIPs"].as_array().into_iter().flatten().filter_map(|s| s.as_str()?.parse().ok())
}

fn parse(status: &Value) -> Result<Vec<Peer>> {
    match status["BackendState"].as_str() {
        Some("Running") => {}
        Some("NeedsLogin") => bail!("Tailscale is signed out. Sign in on this computer and refresh."),
        Some("NeedsMachineAuth") => bail!("This computer needs approval in Tailscale. Approve it and refresh."),
        Some("Starting") => bail!("Tailscale is starting. Refresh in a moment."),
        Some("Stopped" | "NoState") => bail!("Tailscale is not running. Open Tailscale, connect and refresh."),
        Some("InUseOtherUser") => bail!("Another user is using Tailscale on this computer."),
        Some(_) => bail!("Tailscale is not connected. Check its status on this computer and refresh."),
        None => bail!("The Tailscale response is missing BackendState."),
    }
    let mut list = Vec::new();
    let local = &status["Self"];
    let ours: Vec<_> = addresses(local).chain(addresses(status)).collect();
    let peers = &status["Peer"];
    if peers.is_null() {
        return Ok(list);
    }
    for p in peers.as_object().context("Unexpected JSON from Tailscale")?.values() {
        let Some(id) = nonempty(&p["ID"]) else { continue };
        if p["ID"] == local["ID"]
            || nonempty(&local["PublicKey"]).is_some_and(|key| p["PublicKey"] == key)
            || addresses(p).any(|ip| ours.contains(&ip))
            || p["Expired"] == true
        {
            continue;
        }
        let Some(ip) = addresses(p).filter(|a| is_tailnet(*a)).min_by_key(|a| a.is_ipv6()) else {
            continue;
        };
        let name = nonempty(&p["HostName"]).or_else(|| nonempty(&p["DNSName"])).unwrap_or(id);
        list.push(Peer {
            id: id.to_owned(),
            ip,
            name: name.trim_end_matches('.').to_owned(),
            os: nonempty(&p["OS"]).unwrap_or("Device").to_owned(),
            online: p["Online"] == true,
            // TaildropTargetNoPeerAPI with no peer API is a hint, never proof. Some
            // embedded apps have their own identity on the same physical host.
            possible_app: p["TaildropTarget"] == 8 && p["PeerAPIURL"].as_array().is_none_or(Vec::is_empty),
            route: route(p),
        });
    }
    list.sort_by_key(|p| (!p.online, p.possible_app, p.name.to_lowercase(), p.id.clone()));
    Ok(list)
}

const MAC_CLI: [&str; 3] =
    ["/Applications/Tailscale.app/Contents/MacOS/Tailscale", "/opt/homebrew/bin/tailscale", "/usr/local/bin/tailscale"];

fn executables() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        // Finder's PATH is not the interactive shell's PATH.
        return MAC_CLI.into_iter().map(PathBuf::from).filter(|p| p.is_file()).collect();
    }
    #[cfg(windows)]
    if let Some(dir) = std::env::var_os("ProgramFiles") {
        let cli = PathBuf::from(dir).join("Tailscale").join("tailscale.exe");
        if cli.is_file() {
            return vec![cli];
        }
    }
    vec!["tailscale".into()]
}

fn status_command(path: &Path) -> Command {
    let mut cmd = crate::spawn::detached_command(path);
    if cfg!(target_os = "macos") {
        // The app and CLI share an executable. A GUI parent has no terminal.
        cmd.env("TAILSCALE_BE_CLI", "1");
    }
    cmd.args(["status", "--json"]);
    cmd
}

fn status_json(stdout: &str) -> Result<Value> {
    // A launcher may print a banner before the JSON. Consume one complete
    // object, never a substring of a broken object or a second response.
    let start = stdout.find('{').context("Tailscale did not return a JSON status object")?;
    let status: Value = serde_json::from_str(&stdout[start..]).context("Invalid Tailscale status JSON")?;
    ensure!(status["BackendState"].is_string(), "Unexpected Tailscale response without BackendState");
    Ok(status)
}

fn excerpt(text: &str) -> String {
    // Diagnostics stay in the local UI. Login links and keys can occur even
    // in the first line of an error, before any device data.
    static PRIVATE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?i)(https?://|tskey-|privkey:|nodekey:|machinekey:)[^\s"]+"#).unwrap()
    });
    let prefix: String = text.chars().take(200).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if prefix.trim().is_empty() { "(empty)".into() } else { PRIVATE.replace_all(&prefix, "[redacted]").into_owned() }
}

fn discover(
    paths: &[PathBuf],
    mut capture: impl FnMut(Command, Duration) -> Result<(i32, String, String), String>,
) -> Result<Vec<Peer>> {
    ensure!(
        !paths.is_empty(),
        "Tailscale CLI not found. Install Tailscale or enable its CLI integration, then refresh.\nChecked {}",
        MAC_CLI.join(", ")
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut failures = Vec::new();
    for path in paths {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let (code, out, err) = match capture(status_command(path), remaining) {
            Ok(output) => output,
            Err(error) => {
                failures.push(format!("{} (no exit code) {error}", path.display()));
                continue;
            }
        };
        let detail = || {
            let mut message = format!("{} (exit {code})\nstdout  {}", path.display(), excerpt(&out));
            if !err.is_empty() {
                message.push_str(&format!("\nstderr  {}", excerpt(&err)));
            }
            message
        };
        // A real backend state is authoritative. In particular, don't switch
        // profiles just because the selected client is stopped or signed out.
        match status_json(&out) {
            Ok(status) => {
                let peers = parse(&status).map_err(|e| anyhow::anyhow!("{e:#}\n{}", detail()))?;
                ensure!(code == 0, "Tailscale status failed. Open Tailscale and refresh.\n{}", detail());
                return Ok(peers);
            }
            Err(error) if code == 0 => failures.push(format!("{error:#}\n{}", detail())),
            Err(_) => failures.push(format!("Tailscale status failed.\n{}", detail())),
        }
    }
    bail!(
        "Cannot read Tailscale devices. Open Tailscale, check that it is running and refresh.\n{}",
        failures.join("\n")
    )
}

pub(crate) fn list() -> Result<Vec<Peer>> {
    discover(&executables(), |cmd, limit| crate::mods::capture_command(cmd, "tailscale", false, limit))
}

pub(crate) fn select(peers: &[Peer], id: &str, ip: IpAddr) -> Result<Peer> {
    let mut matched = peers.iter().filter(|p| p.ip == ip);
    let Some(peer) = matched.next() else { bail!("This address is no longer in your tailnet. Refresh devices.") };
    ensure!(
        is_tailnet(ip) && peer.id == id && matched.next().is_none(),
        "Device or address changed. Refresh devices and verify the new address."
    );
    ensure!(peer.online, "This device is offline. Reconnect it to your tailnet and try again.");
    Ok(peer.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn response(code: i32, out: &str, err: &str) -> Result<Vec<Peer>> {
        discover(&[MAC_CLI[0].into()], |_, _| Ok((code, out.into(), err.into())))
    }

    #[test]
    fn status_tolerates_banners_and_bom_but_not_truncated_or_multiple_objects() {
        let status =
            json!({"BackendState":"Running","Peer":{"peer":{"ID":"box","Online":true,"TailscaleIPs":["100.64.0.2"]}}});
        let json = serde_json::to_string_pretty(&status).unwrap();
        for prefix in ["", "\u{feff}", "Warning: old launcher\r\n\n  ", "CLI notice: "] {
            let peers = response(0, &format!("{prefix}{json}\n"), "warning on stderr").unwrap();
            assert_eq!(peers.len(), 1);
            assert_eq!(peers[0].id, "box");
        }
        for bad in ["", "{}", "{broken", &format!("{json}\n{json}"), &format!("{json} trailing text")] {
            assert!(response(0, bad, &json).is_err(), "{bad}");
        }
        assert!(response(1, &json, "failed").is_err());
    }

    #[test]
    fn missing_cli_names_the_paths_without_spawning() {
        let error = discover(&[], |_, _| panic!("no CLI")).unwrap_err().to_string();
        assert!(error.contains("CLI not found"));
        for path in MAC_CLI {
            assert!(error.contains(path));
        }
    }

    #[test]
    fn a_broken_launcher_falls_back_in_order_and_never_parses_stderr() {
        let mut tried = Vec::new();
        let data = r#"{"BackendState":"Running"}"#;
        let peers = discover(&MAC_CLI.map(PathBuf::from), |cmd, limit| {
            tried.push(cmd.get_program().to_string_lossy().into_owned());
            assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["status", "--json"]);
            assert!(limit <= Duration::from_secs(10));
            let forced = cmd.get_envs().any(|(key, value)| key == "TAILSCALE_BE_CLI" && value == Some("1".as_ref()));
            assert_eq!(forced, cfg!(target_os = "macos"));
            match tried.len() {
                1 => Err("not executable".into()),
                2 => Ok((0, "Use the app".into(), data.into())),
                _ => Ok((0, data.into(), String::new())),
            }
        })
        .unwrap();
        assert_eq!(tried, MAC_CLI);
        assert!(peers.is_empty());
    }

    #[test]
    fn stopped_and_signed_out_clients_do_not_switch_profiles() {
        for (state, hint) in [
            ("NeedsLogin", "Sign in"),
            ("Stopped", "not running"),
            ("NoState", "not running"),
            ("NeedsMachineAuth", "approval"),
            ("Starting", "starting"),
        ] {
            let out = json!({"BackendState":state,"AuthURL":"https://example.invalid/login/private"}).to_string();
            let error = discover(&MAC_CLI.map(PathBuf::from), |cmd, _| {
                assert_eq!(cmd.get_program(), MAC_CLI[0]);
                Ok((0, out.clone(), "tskey-auth-secret".into()))
            })
            .unwrap_err()
            .to_string();
            assert!(error.contains(hint) && error.contains(MAC_CLI[0]) && error.contains("exit 0"), "{error}");
            assert!(!error.contains("private") && !error.contains("tskey-"));
        }
    }

    #[test]
    fn diagnostics_bound_unicode_output_and_separate_the_streams() {
        let text = "测".repeat(200);
        let error = response(0, &format!("{text}not-in-preview"), "separate warning").unwrap_err().to_string();
        assert!(error.contains(MAC_CLI[0]) && error.contains("exit 0"));
        assert!(error.contains(&text) && !error.contains("not-in-preview"));
        assert!(error.contains("stderr  separate warning"));
        let down = response(7, "", "failed to connect to local tailscaled").unwrap_err().to_string();
        assert!(down.contains("exit 7") && down.contains("stdout  (empty)") && down.contains("local tailscaled"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_cli_gets_its_own_environment_and_separate_pipes() {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let path = std::env::temp_dir().join(format!("herdport-test-cli-{}", std::process::id()));
        {
            let mut file = std::fs::OpenOptions::new().create_new(true).write(true).mode(0o700).open(&path).unwrap();
            file.write_all(
                br#"#!/bin/sh
[ "$TAILSCALE_BE_CLI" = 1 ] && [ "$*" = "status --json" ] || exit 12
echo 'Info from the launcher'
echo '{"BackendState":"Running"}'
echo '{"BackendState":"Stopped"}' >&2
"#,
            )
            .unwrap();
        }
        let result = discover(std::slice::from_ref(&path), |cmd, limit| {
            crate::mods::capture_command(cmd, "test-cli", false, limit)
        });
        std::fs::remove_file(path).unwrap();
        assert_eq!(result.unwrap(), Vec::new());
    }

    #[test]
    fn address_ranges_exclude_public_ipv4_localhost_and_mapped_ipv6() {
        for ip in ["100.64.0.0", "100.127.255.255", "fd7a:115c:a1e0::a"] {
            assert!(is_tailnet(ip.parse().unwrap()));
        }
        for ip in
            ["100.63.255.255", "100.128.0.0", "127.0.0.1", "192.168.1.1", "::ffff:100.100.5.4", "fd7a:115c:a1e1::1", "::1"]
        {
            assert!(!is_tailnet(ip.parse().unwrap()));
        }
    }

    #[test]
    fn exclude_our_id_key_and_both_addresses_but_only_label_app_peers() {
        let status = json!({"BackendState":"Running","Self":{"ID":"self","PublicKey":"self-key","TailscaleIPs":["100.64.0.1"]},
            "TailscaleIPs":["fd7a:115c:a1e0::1"],"Peer":{
                "id":{"ID":"self","TailscaleIPs":["100.64.0.2"]},
                "key":{"ID":"b","PublicKey":"self-key","TailscaleIPs":["100.64.0.3"]},
                "v4":{"ID":"c","TailscaleIPs":["100.64.0.1"]},
                "v6":{"ID":"d","TailscaleIPs":["100.64.0.4","fd7a:115c:a1e0::1"]},
                "app":{"ID":"app","Online":true,"TaildropTarget":8,"HostName":"app","TailscaleIPs":["100.64.0.5"]},
                "vps":{"ID":"vps","Online":true,"HostName":"vps","TailscaleIPs":["100.64.0.6"]}}});
        let peers = parse(&status).unwrap();
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].id, "vps");
        assert!(!peers[0].possible_app);
        assert!(peers[1].possible_app);
        assert!(select(&peers, "app", peers[1].ip).is_ok());
    }

    #[test]
    fn idle_home_derp_is_not_an_active_relay() {
        let mut p = json!({"Relay":"sea","Online":true});
        assert_eq!(route(&p), Route::Unknown);
        p["Active"] = json!(true);
        assert_eq!(route(&p), Route::Derp);
        p["PeerRelay"] = json!("friend");
        assert_eq!(route(&p), Route::PeerRelay);
        p["CurAddr"] = json!("203.0.113.1:41641");
        assert_eq!(route(&p), Route::Direct);
        p["Online"] = json!(false);
        assert_eq!(route(&p), Route::Unknown);
    }

    #[test]
    fn selection_binds_address_to_a_current_peer_and_never_uses_physical_addresses() {
        let status = json!({"BackendState":"Running","Self":{"ID":"self"},"Peer":{
            "a":{"ID":"one","HostName":"box","Online":true,"TailscaleIPs":["fd7a:115c:a1e0::1","100.75.0.1"]},
            "b":{"ID":"two","TailscaleIPs":["fd7a:115c:a1e0::2"]},
            "c":{"ID":"self","TailscaleIPs":["100.100.0.3"]},
            "d":{"ID":"bad","TailscaleIPs":["203.0.113.8"],"CurAddr":"100.90.1.2","AllowedIPs":["100.90.0.0/16"]}
        }});
        let peers = parse(&status).unwrap();
        assert_eq!(peers.len(), 2);
        let ip = "100.75.0.1".parse().unwrap();
        assert_eq!(select(&peers, "one", ip).unwrap().name, "box");
        assert!(select(&peers, "two", ip).is_err());
        assert!(select(&peers, "one", "100.80.1.2".parse().unwrap()).is_err());
        assert!(select(&peers, "two", peers[1].ip).is_err());
        assert!(parse(&json!({"BackendState":"NeedsLogin"})).is_err());
    }
}
