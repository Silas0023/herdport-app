//! Restricted services for the built-in remote setup frame. No general shell API.
pub(crate) mod ssh;
pub(crate) mod tailnet;

use crate::brand;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::time::Duration;

fn execute(program: &str, args: &[String], seconds: u64) -> Result<(i32, String, String)> {
    crate::mods::run_blocking(program, args, None, Duration::from_secs(seconds)).map_err(anyhow::Error::msg)
}

fn machine_name(s: &str) -> bool {
    let id = s.strip_prefix('t').is_some_and(|v| {
        v.starts_with(|c| matches!(c, '1'..='9')) && v.bytes().all(|b| b"0123456789bcdfghjkmnpqrstvwxyz".contains(&b))
    });
    !id && s.len() <= 32
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b))
}

fn add_args(profile: &ssh::Endpoint, root: &str, name: &str, install: bool) -> Result<Vec<String>> {
    ensure!(
        machine_name(name),
        "Enter a short lower-case machine name, starting with a letter or digit. Terminal IDs are reserved."
    );
    let session = brand::session(std::env::var(brand::SESSION_ENV).ok());
    let mut args = vec![
        "machine".into(),
        "add".into(),
        "--via".into(),
        profile.via(root),
        "--name".into(),
        name.into(),
        "--session".into(),
        session,
        "--json".into(),
    ];
    // stdin is closed in run_blocking, so upstream cannot assume consent from a TTY.
    if install {
        args.push("--install".into());
    }
    Ok(args)
}

fn machine_result(code: i32, out: &str, err: &str, via: &str, install: bool) -> Result<Value> {
    let payload = out.lines().rev().chain(err.lines().rev()).find_map(|s| serde_json::from_str::<Value>(s).ok());
    let value = payload.as_ref().unwrap_or(&Value::Null);
    if code == 0 && value["id"].is_string() && value["name"].is_string() {
        return Ok(json!({"kind":"added","id":value["id"],"name":value["name"],"version":value["version"]}));
    }
    let error = &value["error"];
    let kind = error["kind"].as_str().unwrap_or_default();
    if !install && matches!(kind, "hc_missing" | "incompatible") {
        return Ok(json!({"kind":"install","path":format!("~/{}/herdr-core",brand::BIN_DIR),
            "upgrade":kind=="incompatible"}));
    }
    let text = error["message"].as_str().or_else(|| err.lines().next_back()).unwrap_or("The core did not answer.");
    let message = text.replace(via, "the selected machine");
    bail!("{}", message.chars().take(500).collect::<String>())
}

fn request(op: &str, data: Value) -> Result<Value> {
    match op {
        "devices" => return Ok(json!({"peers":tailnet::list()?, "display":brand::DISPLAY})),
        "key" => return ssh::keys(false),
        "generate" => return ssh::keys(true),
        "test" | "add" | "install" => {}
        _ => bail!("Unknown remote setup operation"),
    }
    let endpoint: ssh::Endpoint =
        serde_json::from_value(data["endpoint"].clone()).context("Check the selected device, SSH user and port")?;
    let peers = tailnet::list()?;
    let peer = endpoint.resolve(&peers)?;
    if op == "test" {
        let mut result = ssh::test(&endpoint, data["fingerprint"].as_str())?;
        if result["kind"] == "ready" {
            let route = tailnet::list().ok().and_then(|ps| endpoint.resolve(&ps).ok()).unwrap_or(peer).route;
            result["route"] = json!(route);
        }
        return Ok(result);
    }
    let install = op == "install";
    let name = data["name"].as_str().context("Choose a machine name")?;
    let root = ssh::root()?;
    let args = add_args(&endpoint, &root, name, install)?;
    let (code, out, err) = execute("hc", &args, if install { 300 } else { 45 })?;
    machine_result(code, &out, &err, &endpoint.via(&root), install)
}

pub(crate) fn call(
    op: String,
    data: Value,
) -> impl std::future::Future<Output = Result<herdr_shell::HostValue, herdr_shell::HostError>> + Send {
    let (tx, rx) = async_channel::bounded(1);
    let work = move || {
        let result = request(&op, data).map_err(|e| format!("{e:#}"));
        let _ = tx.send_blocking(result);
    };
    #[cfg(not(test))]
    std::thread::spawn(work);
    #[cfg(test)]
    work();
    async move {
        let result = rx.recv().await.map_err(|_| herdr_shell::HostError::new("Remote setup interrupted"))?;
        result.map(|v| crate::mods::to_host(&v)).map_err(herdr_shell::HostError::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installation_requires_a_separate_request() {
        let ep = ssh::Endpoint {
            peer: "abc".into(),
            ip: "100.68.1.2".parse().unwrap(),
            user: "dev".into(),
            port: 2222,
            private_key: false,
        };
        let args = add_args(&ep, "/private", "lab", false).unwrap();
        assert!(args.contains(&"--via".to_string()));
        assert!(!args.contains(&"--install".to_string()));
        assert!(add_args(&ep, "/private", "lab", true).unwrap().ends_with(&["--install".into()]));
        for bad in ["", "--install", "test/name", "lab 1", "t7", "t5b", "lab;echo bad", "../dev", "A"] {
            assert!(!machine_name(bad));
        }
        for kind in ["hc_missing", "incompatible"] {
            let error = json!({"error":{"kind":kind,"message":"not ready"}}).to_string();
            assert_eq!(machine_result(1, "", &error, "via", false).unwrap()["kind"], "install");
            assert!(machine_result(1, &error, "", "via", true).is_err());
        }
        let error = json!({"error":{"kind":"needs_login","message":"auth failed"}}).to_string();
        assert!(machine_result(1, &error, "", "via", false).is_err());
        assert!(machine_result(0, "invalid", "", "via", false).is_err());
    }
}
