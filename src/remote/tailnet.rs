//! Tailscale runs on the desktop. The guest's SSH client gets only numeric peer addresses.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::Value;
use std::net::IpAddr;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Peer {
    pub id: String,
    pub name: String,
    pub os: String,
    pub online: bool,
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

fn parse(status: &Value) -> Result<Vec<Peer>> {
    ensure!(status["BackendState"] == "Running", "Tailscale is not connected. Sign in on this computer and refresh.");
    let mut list = Vec::new();
    let peers = &status["Peer"];
    if peers.is_null() {
        return Ok(list);
    }
    for p in peers.as_object().context("Unexpected JSON from Tailscale")?.values() {
        let Some(id) = nonempty(&p["ID"]) else { continue };
        if p["ID"] == status["Self"]["ID"] || p["Expired"] == true {
            continue;
        }
        let Some(ip) = p["TailscaleIPs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str()?.parse::<IpAddr>().ok())
            .filter(|a| is_tailnet(*a))
            .min_by_key(|a| a.is_ipv6())
        else {
            continue;
        };
        let name = nonempty(&p["HostName"]).or_else(|| nonempty(&p["DNSName"])).unwrap_or(id);
        list.push(Peer {
            id: id.to_owned(),
            ip,
            name: name.trim_end_matches('.').to_owned(),
            os: nonempty(&p["OS"]).unwrap_or("Device").to_owned(),
            online: p["Online"] == true,
            route: route(p),
        });
    }
    list.sort_by_key(|p| (!p.online, p.name.to_lowercase(), p.id.clone()));
    Ok(list)
}

fn executable() -> PathBuf {
    #[cfg(windows)]
    if let Some(dir) = std::env::var_os("ProgramFiles") {
        let cli = PathBuf::from(dir).join("Tailscale").join("tailscale.exe");
        if cli.is_file() {
            return cli;
        }
    }
    #[cfg(target_os = "macos")]
    for path in
        ["/Applications/Tailscale.app/Contents/MacOS/Tailscale", "/opt/homebrew/bin/tailscale", "/usr/local/bin/tailscale"]
    {
        if std::path::Path::new(path).is_file() {
            return path.into();
        }
    }
    "tailscale".into()
}

pub(crate) fn list() -> Result<Vec<Peer>> {
    let mut c = crate::spawn::detached_command(executable());
    c.args(["status", "--json"]);
    let (code, out, _) = crate::mods::capture_command(c, "tailscale", false, std::time::Duration::from_secs(10))
        .map_err(anyhow::Error::msg)
        .context("Cannot run the Tailscale CLI on this computer")?;
    ensure!(code == 0, "Tailscale status failed. Open Tailscale and check that you are signed in.");
    parse(&serde_json::from_str(&out).context("Tailscale returned invalid JSON")?)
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
