//! Build a checked manifest before making any changes. Individual files are
//! committed from an exclusive sibling temporary, never written in place.
use super::{
    Info, Kind,
    jobs::Job,
    local,
    paths::Syntax,
    store::{Node, Store},
};
use crate::{brand, remote::ssh::Endpoint};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Upload,
    Download,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Conflict {
    Skip,
    Keep,
    Replace,
}

#[derive(Clone, Deserialize)]
pub struct Transfer {
    pub direction: Direction,
    pub endpoint: Endpoint,
    pub sources: Vec<String>,
    pub destination: String,
    conflict: Conflict,
    #[serde(default)]
    pub allow_relay: bool,
}

fn part(syntax: Syntax, dir: &str) -> Result<String> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let id = COUNT.fetch_add(1, Ordering::Relaxed);
    syntax.child(dir, &format!(".{}-{:x}-{stamp:x}-{id:x}.part", brand::DIR, std::process::id()))
}

fn alternate(name: &str, folder: bool, i: u32) -> String {
    let (stem, ext) = if !folder
        && let Some((stem, _)) = name.rsplit_once('.')
        && !stem.is_empty()
    {
        (stem, &name[stem.len()..])
    } else {
        (name, "")
    };
    format!("{stem} ({i}){ext}")
}

struct Target {
    path: String,
    previous: Option<Info>,
}

fn target(dir: &mut Store, parent: &str, node: &Node, conflict: Conflict) -> Result<Option<Target>> {
    let syntax = dir.syntax();
    let path = syntax.child(parent, &node.name)?;
    let Some(existing) = dir.stat(&path)? else { return Ok(Some(Target { path, previous: None })) };
    if conflict == Conflict::Keep {
        for i in 2..=1000 {
            let next = syntax.child(parent, &alternate(&node.name, node.info.kind == Kind::Folder, i))?;
            if dir.stat(&next)?.is_none() {
                return Ok(Some(Target { path: next, previous: None }));
            }
        }
        bail!("Cannot choose a free name for {path}.");
    }
    if node.info.kind == Kind::Folder && existing.kind == Kind::Folder {
        return Ok(Some(Target { path, previous: Some(existing) }));
    }
    if conflict == Conflict::Skip {
        return Ok(None);
    }
    ensure!(
        node.info.kind == Kind::File && existing.kind == Kind::File,
        "Cannot replace a folder, link or special file: {path}"
    );
    Ok(Some(Target { path, previous: Some(existing) }))
}

fn copy_file(job: &Job, src: &mut Store, dst: &mut Store, node: &Node, dir: &str, target: &Target) -> Result<()> {
    let to = &target.path;
    ensure!(src.stat(&node.path)?.as_ref() == Some(&node.info), "Source has changed. Refresh before retrying.");
    let temp = part(dst.syntax(), dir)?;
    let mut created = false;
    let result = (|| -> Result<()> {
        match (&mut *src, &mut *dst) {
            (Store::Local, Store::Remote(s)) => {
                let mut from = local::open(&node.path, &node.info)?;
                s.upload(&temp, &mut from, &node.info, &mut created, |n| job.bytes(n))?;
                ensure!(local::metadata(&from.metadata()?) == node.info, "Local file changed during upload");
            }
            (Store::Remote(s), Store::Local) => {
                let mut out = local::create(&temp, node.info.executable)?;
                created = true;
                s.download(&node.path, &mut out, &node.info, |n| job.bytes(n))?;
                out.sync_all()?;
                ensure!(Some(out.metadata()?.len()) == node.info.size, "Downloaded file size differs from source");
            }
            _ => bail!("Choose one local and one remote folder."),
        }
        job.check()?;
        ensure!(dst.stat(to)? == target.previous, "Destination changed during transfer: {to}");
        dst.rename(&temp, to, target.previous.is_some())
    })();
    if let Err(e) = result {
        if created && let Err(cleanup) = dst.remove(&temp, false) {
            return Err(e.context(format!("Could not remove partial file {temp} ({cleanup:#})")));
        }
        return Err(e);
    }
    Ok(())
}

pub fn run(job: &Job) -> Result<()> {
    let spec = &job.spec;
    let (remote, peer) = Store::connect(&spec.endpoint)?;
    job.scanning(peer)?;
    let (mut src, mut dst) = match spec.direction {
        Direction::Upload => (Store::Local, remote),
        Direction::Download => (remote, Store::Local),
    };
    let syntax = dst.syntax();
    let destination = syntax.path(&spec.destination)?;
    dst.directory(&destination)?;
    let nodes = src.tree(&spec.sources, || job.check())?;
    let mut total = 0u64;
    let mut names = std::collections::HashSet::new();
    for node in &nodes {
        if matches!(node.info.kind, Kind::Link | Kind::Other) {
            continue;
        }
        syntax.leaf(&node.name)?;
        if spec.conflict == Conflict::Replace {
            let name = if syntax == Syntax::Windows || cfg!(target_os = "macos") {
                node.name.to_lowercase()
            } else {
                node.name.clone()
            };
            ensure!(
                names.insert((node.parent, name)),
                "Two selected items have the same destination name. Choose Keep both."
            );
        }
        if node.info.kind == Kind::File {
            total = total.checked_add(node.info.size.context("File size unavailable")?).context("Transfer too large")?;
        }
    }
    job.begin(nodes.len(), total);
    let mut targets: Vec<Option<String>> = Vec::with_capacity(nodes.len());
    let mut checked = None;
    for node in &nodes {
        job.item(&node.path)?;
        let parent = match node.parent {
            Some(i) => targets[i].as_deref(),
            None => Some(destination.as_str()),
        };
        let chosen = match (parent, node.info.kind) {
            (Some(dir), Kind::File | Kind::Folder) => {
                let from = src.syntax().split(&node.path).context("A root cannot be copied")?.0;
                if checked != Some((from, node.parent)) {
                    dst.directory(dir)?;
                    src.directory(from)?;
                    checked = Some((from, node.parent));
                }
                if let Some(to) = target(&mut dst, dir, node, spec.conflict)? {
                    if node.info.kind == Kind::Folder {
                        if to.previous.is_none() {
                            dst.mkdir(&to.path).with_context(|| format!("Cannot create {}", to.path))?;
                        }
                    } else {
                        copy_file(job, &mut src, &mut dst, node, dir, &to)
                            .with_context(|| format!("Could not transfer {}", node.path))?;
                    }
                    Some(to.path)
                } else {
                    None
                }
            }
            _ => None,
        };
        let size = if node.info.kind == Kind::File { node.info.size.unwrap_or(0) } else { 0 };
        job.complete(chosen.is_none().then_some(size));
        targets.push(chosen);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keep_both_keeps_extensions_and_hidden_file_names() {
        assert_eq!(alternate("log.tar.gz", false, 2), "log.tar (2).gz");
        assert_eq!(alternate(".config", false, 3), ".config (3)");
        assert_eq!(alternate("repo.v1", true, 2), "repo.v1 (2)");
        assert_ne!(part(Syntax::Posix, "/tmp").unwrap(), part(Syntax::Posix, "/tmp").unwrap());
    }
}
