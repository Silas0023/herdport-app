//! OpenSSH runs inside Ubuntu on Windows and natively on macOS.
//! Use one argument builder for the test, the core's --via command and SFTP.
use super::{
    execute,
    tailnet::{self, Peer},
};
use crate::brand;
use anyhow::{Context, Result, bail, ensure};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::net::IpAddr;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub(crate) struct Endpoint {
    pub peer: String,
    pub ip: IpAddr,
    pub user: String,
    pub port: u16,
    pub private_key: bool,
}

pub(crate) fn username(user: &str) -> bool {
    !user.is_empty()
        && user.len() <= 64
        && !user.starts_with(['-', '.'])
        && user.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

impl Endpoint {
    pub fn resolve(&self, peers: &[Peer]) -> Result<Peer> {
        ensure!(username(&self.user), "Enter a valid SSH user name.");
        ensure!(self.port > 0, "Choose an SSH port between 1 and 65535.");
        tailnet::select(peers, &self.peer, self.ip)
    }

    fn alias(&self) -> String {
        // A new tailnet device at a reused IP needs its own confirmation.
        let id = Sha256::digest(format!("{}|{}|{}", self.peer, self.ip, self.port));
        format!("{}-{id:x}", brand::DIR)
    }

    pub(crate) fn args(&self, root: &str) -> Vec<String> {
        // No config includes, proxies, jump hosts, fallbacks to DNS, or password prompts.
        let mut args: Vec<_> = [
            "-T",
            "-F",
            "/dev/null",
            "-oBatchMode=yes",
            "-oConnectTimeout=10",
            "-oServerAliveInterval=15",
            "-oServerAliveCountMax=3",
            "-oStrictHostKeyChecking=yes",
            "-oGlobalKnownHostsFile=/dev/null",
            "-oUpdateHostKeys=no",
            "-oClearAllForwardings=yes",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let alias = self.alias();
        args.push(format!("-oHostKeyAlias={alias}"));
        args.push(format!("-oUserKnownHostsFile=\"{root}/hosts/{alias}\""));
        if self.private_key {
            args.extend(["-oIdentitiesOnly=yes".into(), "-i".into(), format!("{root}/id_ed25519")]);
        }
        args.extend(["-p".into(), self.port.to_string(), "-l".into(), self.user.clone(), self.ip.to_string()]);
        args
    }

    pub(crate) fn via(&self, root: &str) -> String {
        let args = self.args(root).into_iter().map(|a| quote(&a)).collect::<Vec<_>>();
        format!("ssh {}", args.join(" "))
    }
}

// --via is a POSIX command prefix. Only this function turns argv into shell syntax.
fn quote(s: &str) -> String {
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_:./=".contains(&b)) {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

pub(crate) fn root() -> Result<String> {
    let home = if cfg!(windows) {
        ensure!(crate::wsl::active().is_some(), "Select Ubuntu under Settings → Machines and restart.");
        crate::wsl::home().context("Cannot find your home in WSL")?
    } else {
        crate::mods::home()
    };
    let home = home.to_str().context("The SSH home must be UTF-8")?;
    ensure!(
        home.starts_with('/')
            && home.len() > 1
            && !home.contains(['"', '\\', '%', '$'])
            && !home.chars().any(char::is_control),
        "Unsupported SSH home directory."
    );
    Ok(format!("{home}/.config/{}/ssh", brand::DIR))
}

// Key material never crosses the guest boundary. The only file read here is the public half.
const KEY: &str = r#"
set -eu
umask 077
d=$1
k="$d/id_ed25519"
if [ "$2" = create ]; then
  mkdir -p "$d"
  if [ ! -e "$k" ] && [ ! -L "$k" ] && [ ! -e "$k.pub" ] && [ ! -L "$k.pub" ]; then
    tmp=$(mktemp -d "$d/.key.XXXXXX")
    trap 'rm -f "$tmp/id" "$tmp/id.pub"; rmdir "$tmp"' EXIT
    ssh-keygen -q -t ed25519 -N '' -C "$3" -f "$tmp/id" </dev/null
    ln "$tmp/id" "$k"
    ln "$tmp/id.pub" "$k.pub"
  fi
fi
if [ -e "$k" ] || [ -e "$k.pub" ] || [ -L "$k" ] || [ -L "$k.pub" ]; then
  [ -f "$k" ] && [ ! -L "$k" ] && [ -f "$k.pub" ] && [ ! -L "$k.pub" ] || exit 3
  ssh-keygen -l -f "$k.pub" >/dev/null
  head -c 4096 "$k.pub"
fi
"#;

fn script(code: &str, args: &[&str]) -> Result<(i32, String, String)> {
    let mut argv = vec!["-c".to_owned(), code.to_owned(), "sh".to_owned()];
    argv.extend(args.iter().map(|v| v.to_string()));
    execute("sh", &argv, 20)
}

pub(super) fn keys(create: bool) -> Result<Value> {
    let root = root()?;
    let (code, out, _) = script(KEY, &[&root, if create { "create" } else { "show" }, brand::DISPLAY])?;
    ensure!(
        code == 0,
        "Could not read a complete SSH key pair in {root}. Check the files and permissions. No existing key was replaced."
    );
    let public = out.trim();
    if !public.is_empty() {
        ensure!(
            public.starts_with("ssh-ed25519 ") && !public.contains(['\n', '\r']) && public.len() < 4096,
            "Unexpected public key format."
        );
    }
    Ok(json!({"public":public,"directory":root,"host":crate::wsl::active().unwrap_or("This computer")}))
}

const TRUST: &str = r#"
set -eu
umask 077
d="$1/hosts"
file="$d/$2"
if [ -e "$file" ] || [ -L "$file" ]; then
  [ -f "$file" ] && [ -s "$file" ] && [ ! -L "$file" ] || exit 3
  exit 0
fi
[ -n "$3" ] || exit 4
mkdir -p "$d"
tmp=$(mktemp "$d/.host.XXXXXX")
trap 'rm -f "$tmp"' EXIT
printf '%s %s\n' "$2" "$3" > "$tmp"
ln "$tmp" "$file"
"#;

fn scan_key(text: &str) -> Result<(String, String)> {
    for algo in ["ssh-ed25519", "ecdsa-sha2-nistp256", "ssh-rsa"] {
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            let mut fields = line.split_whitespace();
            if fields.nth(1) != Some(algo) {
                continue;
            }
            let Some(key) = fields.next().filter(|k| k.len() <= 8192) else { continue };
            let Ok(raw) = STANDARD.decode(key) else { continue };
            let prefix = (algo.len() as u32).to_be_bytes();
            if raw.len() <= algo.len() + 4 || raw[..4] != prefix || !raw[4..].starts_with(algo.as_bytes()) {
                continue;
            }
            let fp = STANDARD_NO_PAD.encode(Sha256::digest(&raw));
            return Ok((format!("{algo} {key}"), format!("SHA256:{fp}")));
        }
    }
    bail!("No SSH host key received. Check the address, SSH port and tailnet access rules.")
}

pub(super) fn test(endpoint: &Endpoint, approve: Option<&str>, files: bool) -> Result<Value> {
    let root = root()?;
    let alias = endpoint.alias();
    let (code, _, _) = script(TRUST, &[&root, &alias, ""])?;
    match code {
        0 => {}
        4 => {
            // Scan only the selected peer, after the user requested the test.
            let (_, out, _) = execute(
                "ssh-keyscan",
                &[
                    "-T".into(),
                    "6".into(),
                    "-p".into(),
                    endpoint.port.to_string(),
                    "-t".into(),
                    "ed25519,ecdsa,rsa".into(),
                    endpoint.ip.to_string(),
                ],
                15,
            )?;
            let (key, fp) = scan_key(&out)?;
            let Some(approve) = approve else {
                return Ok(json!({"kind":"trust","fingerprint":fp,"type":key.split_once(' ').unwrap().0}));
            };
            ensure!(approve == fp, "The host key changed during confirmation. Nothing was saved.");
            let (rc, _, _) = script(TRUST, &[&root, &alias, &key])?;
            ensure!(rc == 0, "Could not save this host key. Check permissions in {root}.");
        }
        _ => bail!("Invalid private host key record. Verify {root}/hosts/{alias} before connecting."),
    }
    if files {
        // An SFTP-only account need not have a login shell or a remote core.
        crate::transfer::probe(endpoint)?;
        return Ok(json!({"kind":"ready"}));
    }
    let mut args = endpoint.args(&root);
    args.push("printf '%s\\n' ssh-ready".into());
    let (code, out, err) = execute("ssh", &args, 25)?;
    if code != 0 {
        if err.contains("HOST IDENTIFICATION HAS CHANGED") || err.contains("Host key verification failed") {
            bail!("Host key mismatch. Connection blocked. Verify the server and its saved key in {root}/hosts/{alias}.");
        }
        if err.contains("Permission denied") {
            bail!(
                "SSH authentication failed. Check the account and add the public key to ~/.ssh/authorized_keys on the server."
            );
        }
        bail!("SSH failed. {}", err.trim().chars().take(300).collect::<String>());
    }
    ensure!(out.lines().any(|s| s.trim() == "ssh-ready"), "SSH did not run the test command. Check the account shell.");
    Ok(json!({"kind":"ready"}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> Endpoint {
        Endpoint {
            ip: "100.90.70.1".parse().unwrap(),
            peer: "stable".into(),
            user: "dev".into(),
            port: 2222,
            private_key: true,
        }
    }

    #[test]
    fn strict_ssh_options_do_not_read_another_hosts_config() {
        let p = profile();
        let args = p.args("/home/test's home/ssh");
        for flag in
            ["-oStrictHostKeyChecking=yes", "-oBatchMode=yes", "-oGlobalKnownHostsFile=/dev/null", "-oIdentitiesOnly=yes"]
        {
            assert!(args.iter().any(|a| a == flag));
        }
        assert!(args.windows(2).any(|v| v == ["-F", "/dev/null"]));
        assert_eq!(args.last().unwrap(), &p.ip.to_string());
        let via = p.via("/home/test's home/ssh");
        assert!(via.contains(r#"'/home/test'\''s home/ssh/id_ed25519'"#));
        assert!(!via.contains("-oStrictHostKeyChecking=no"));
        let mut other = p.clone();
        other.peer = "new-id".into();
        assert_ne!(other.alias(), p.alias());
        for user in ["", "-oProxyCommand", "joe@example", "user 2", "js;sh", "one\nother", "user's"] {
            assert!(!username(user));
        }
        assert!(username("deploy-user"));
    }

    #[test]
    fn fingerprint_matches_openssh_and_ignores_comments_and_malformed_lines() {
        // Public key only, pinned against the value shown by ssh-keygen -lf.
        let key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIBF8wkEIsPl8ODr6XpmysI/1MlDGb6ebM0hPAVEXAWnn";
        let input = format!("# example\nbad ssh-ed25519 !!!\n[100.90.70.1]:22 {key}\n");
        let (record, fp) = scan_key(&input).unwrap();
        assert_eq!(record, key);
        assert_eq!(fp, "SHA256:vxc99iukmFQCnmCeoEKXuMA/X/NMI7xVjyAKdPAu9XA");
        assert!(scan_key("example ssh-ed25519 Zm9v").is_err());
    }
}
