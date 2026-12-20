//! Shared path validation, directory operations and recursive enumeration.
//! The browser and queue use the same filesystem rules on each side.
use super::{Entry, Info, Kind, local, paths::Syntax, sftp::Sftp};
use crate::remote::{
    ssh::Endpoint,
    tailnet::{self, Peer},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MAX_ITEMS: usize = 100_000;
const MAX_DEPTH: usize = 128;

pub enum Store {
    Local,
    Remote(Box<Sftp>),
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "side", rename_all = "lowercase")]
enum Location {
    Local { path: String },
    Remote { path: String, endpoint: Endpoint },
}

#[derive(Serialize)]
pub struct Node {
    pub path: String,
    pub name: String,
    pub info: Info,
    pub parent: Option<usize>,
}

impl Store {
    pub fn connect(ep: &Endpoint) -> Result<(Self, Peer)> {
        let peer = ep.resolve(&tailnet::list()?)?;
        let client = Sftp::connect(ep)?;
        // A dormant peer often acquires its first route only after SSH connects.
        let peer = if peer.route == tailnet::Route::Unknown { ep.resolve(&tailnet::list()?)? } else { peer };
        Ok((Self::Remote(Box::new(client)), peer))
    }

    pub fn syntax(&self) -> Syntax {
        match self {
            Self::Local => Syntax::HOST,
            Self::Remote(_) => Syntax::Posix,
        }
    }

    fn home(&mut self) -> Result<String> {
        match self {
            Self::Local => std::env::home_dir()
                .and_then(|p| p.into_os_string().into_string().ok())
                .context("Desktop home directory unavailable"),
            Self::Remote(s) => s.home(),
        }
    }

    pub fn stat(&mut self, path: &str) -> Result<Option<Info>> {
        match self {
            Self::Local => local::stat(path),
            Self::Remote(s) => s.stat(path),
        }
        .with_context(|| format!("Cannot inspect {path}"))
    }

    /// Check ancestors as well as the last component. In particular, never accept a
    /// symlink or Windows junction as a directory entered via the location field.
    pub fn directory(&mut self, path: &str) -> Result<()> {
        let syntax = self.syntax();
        if matches!(self, Self::Local) {
            local::check_drive(path)?;
        }
        let mut chain = vec![path];
        let mut dir = path;
        while let Some((parent, _)) = syntax.split(dir) {
            ensure!(chain.len() < MAX_DEPTH, "Folder nesting is too deep.");
            chain.push(parent);
            dir = parent;
        }
        chain.reverse();
        if let Self::Remote(s) = self {
            return s.check_directories(&chain);
        }
        for folder in chain {
            let info = self.stat(folder)?.with_context(|| format!("Folder not found: {folder}"))?;
            ensure!(info.kind == Kind::Folder, "Not a regular folder: {folder}. Links and junctions are not followed.");
        }
        Ok(())
    }

    fn entries(&mut self, dir: &str, limit: usize) -> Result<Vec<Entry>> {
        let mut entries = Vec::new();
        let mut add = |e: Entry| -> Result<()> {
            ensure!(entries.len() < limit, "More than {MAX_ITEMS} items. Choose a smaller folder.");
            entries.push(e);
            Ok(())
        };
        match self {
            Self::Local => local::entries(dir, &mut add)?,
            Self::Remote(s) => s.entries(dir, &mut add)?,
        }
        entries.sort_by_cached_key(|entry| (entry.info.kind != Kind::Folder, entry.name.to_lowercase(), entry.name.clone()));
        Ok(entries)
    }

    pub fn mkdir(&mut self, path: &str) -> Result<()> {
        match self {
            Self::Local => Ok(std::fs::create_dir(path)?),
            Self::Remote(s) => s.mkdir(path),
        }
    }

    fn touch(&mut self, path: &str) -> Result<()> {
        match self {
            Self::Local => local::create(path, false).map(drop),
            Self::Remote(s) => s.touch(path),
        }
    }

    pub fn rename(&mut self, old: &str, new: &str, replace: bool) -> Result<()> {
        match self {
            Self::Local => local::rename(old, new, replace),
            Self::Remote(s) => s.rename(old, new, replace),
        }
    }

    pub fn remove(&mut self, path: &str, folder: bool) -> Result<()> {
        match self {
            Self::Local if folder => Ok(std::fs::remove_dir(path)?),
            Self::Local => Ok(std::fs::remove_file(path)?),
            Self::Remote(s) => s.remove(path, folder),
        }
    }

    /// Breadth first. A parent index also lets a renamed or skipped folder control
    /// its entire subtree without ever doing string-prefix substitution.
    pub fn tree(&mut self, paths: &[String], mut check: impl FnMut() -> Result<()>) -> Result<Vec<Node>> {
        ensure!(!paths.is_empty() && paths.len() <= MAX_ITEMS, "Select files or folders first.");
        let syntax = self.syntax();
        let mut nodes = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut checked = std::collections::HashSet::new();
        for raw in paths {
            check()?;
            let path = syntax.path(raw)?;
            let (parent, name) = syntax.split(&path).context("A filesystem root cannot be selected.")?;
            if !seen.insert(path.clone()) {
                continue;
            }
            if checked.insert(parent.to_owned()) {
                self.directory(parent)?;
            }
            let info = self.stat(&path)?.with_context(|| format!("Not found: {path}"))?;
            nodes.push(Node { info, name: name.into(), path, parent: None });
        }
        let mut i = 0;
        let mut depth = 0;
        let mut end = nodes.len();
        while i < nodes.len() {
            check()?;
            if i == end {
                end = nodes.len();
                depth += 1;
                ensure!(depth < MAX_DEPTH, "Folder nesting is too deep.");
            }
            if nodes[i].info.kind == Kind::Folder {
                let path = nodes[i].path.clone();
                // Do not descend through a folder replaced after its parent was listed.
                self.directory(&path)?;
                let entries = self.entries(&path, MAX_ITEMS - nodes.len()).with_context(|| format!("Cannot read {path}"))?;
                for e in entries {
                    let child = syntax
                        .child(&path, &e.name)
                        .with_context(|| format!("Cannot represent a name in {path}. Select individual files."))?;
                    ensure!(seen.insert(child.clone()), "Duplicate file or overlapping selections: {child}");
                    nodes.push(Node { path: child, name: e.name, info: e.info, parent: Some(i) });
                }
            }
            i += 1;
        }
        Ok(nodes)
    }
}

pub fn browse(action: &str, data: Value) -> Result<Value> {
    let location: Location = serde_json::from_value(data["location"].clone()).context("Choose a file pane")?;
    let (mut store, raw, peer) = match &location {
        Location::Local { path } => (Store::Local, path, None),
        Location::Remote { path, endpoint } => {
            let (s, peer) = Store::connect(endpoint)?;
            (s, path, Some(peer))
        }
    };
    let syntax = store.syntax();
    let path = if action == "list" && raw.is_empty() { syntax.path(&store.home()?)? } else { syntax.path(raw)? };
    store.directory(&path)?;
    let child = |k: &str| syntax.child(&path, data[k].as_str().context("Enter a file name.")?);
    match action {
        "list" => {
            // Unknown encodings and unsafe names must not hide every other entry.
            // Recursive operations instead fail closed in tree() before mutating anything.
            let mut entries = store.entries(&path, MAX_ITEMS)?;
            let count = entries.len();
            entries.retain(|e| syntax.leaf(&e.name).is_ok());
            let unsupported = count - entries.len();
            let parent = syntax.split(&path).map(|(parent, _)| parent);
            let drives = if peer.is_none() { local::drives() } else { vec![] };
            return Ok(
                json!({"path":path,"parent":parent,"entries":entries,"unsupported":unsupported,"drives":drives,"peer":peer,
                "separator":if syntax==Syntax::Windows {"\\"}else{"/"}}),
            );
        }
        "newFile" => store.touch(&child("name")?)?,
        "newFolder" => store.mkdir(&child("name")?)?,
        "rename" => {
            let (from, to) = (child("from")?, child("name")?);
            ensure!(
                store.stat(&from)?.is_some_and(|m| matches!(m.kind, Kind::File | Kind::Folder)),
                "The selection is no longer a regular file or folder."
            );
            ensure!(store.stat(&to)?.is_none(), "That name is already taken.");
            store.rename(&from, &to, false)?;
        }
        "previewDelete" | "delete" => {
            let names: Vec<String> = serde_json::from_value(data["names"].clone()).context("Select a file or folder.")?;
            let paths = names.iter().map(|n| syntax.child(&path, n)).collect::<Result<Vec<_>>>()?;
            let nodes = store.tree(&paths, || Ok(()))?;
            let home = syntax.path(&store.home()?)?;
            ensure!(
                !nodes.iter().any(|n| n.path == home
                    || (peer.is_none()
                        && cfg!(any(windows, target_os = "macos"))
                        && n.path.to_lowercase() == home.to_lowercase())),
                "The home directory cannot be deleted here."
            );
            ensure!(
                nodes.iter().all(|n| matches!(n.info.kind, Kind::File | Kind::Folder)),
                "This selection contains links or special files. Nothing was removed."
            );
            // Bind the confirmation to the machine, directory and complete selection.
            // Re-enumerating catches newly added children and changed file metadata.
            let mut hash = Sha256::new();
            serde_json::to_writer(&mut hash, &(&location, &nodes))?;
            let fingerprint = format!("{:x}", hash.finalize());
            if action == "previewDelete" {
                let size = nodes
                    .iter()
                    .filter(|n| n.info.kind == Kind::File)
                    .fold(0u64, |s, n| s.saturating_add(n.info.size.unwrap_or_default()));
                return Ok(json!({"fingerprint":fingerprint,"count":nodes.len(),"bytes":size}));
            }
            ensure!(data["confirm"].as_str() == Some(&fingerprint), "Selection changed. Review it again before deleting.");
            let mut previous = None;
            for n in nodes.iter().rev() {
                // Recheck each group of siblings before deletion. Never recursively remove
                // a directory, even if more files have appeared since the last scan.
                let parent = syntax.split(&n.path).context("Cannot delete a filesystem root")?.0;
                if previous != Some(parent) {
                    store.directory(parent)?;
                    previous = Some(parent);
                }
                let current = store.stat(&n.path)?.context("Selection changed during deletion.")?;
                ensure!(
                    current.kind == n.info.kind && (current.kind == Kind::Folder || current == n.info),
                    "Selection changed during deletion. Refresh before retrying."
                );
                store
                    .remove(&n.path, n.info.kind == Kind::Folder)
                    .with_context(|| format!("Could not delete {}. Refresh before retrying.", n.path))?;
            }
        }
        _ => bail!("Unknown file action"),
    }
    Ok(json!({"ok":true}))
}

#[cfg(test)]
mod tests {
    use super::browse;
    use serde_json::{Value, json};
    #[test]
    fn deletion_requires_a_matching_second_step_and_never_sweeps_new_files() {
        #[cfg(target_os = "macos")]
        let temp = std::env::temp_dir().canonicalize().unwrap();
        #[cfg(not(target_os = "macos"))]
        let temp = std::env::temp_dir();
        let dir = temp.join(format!("transfer-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let files = dir.join("nested");
        let mut request = json!({"location":{"side":"local","path":dir},"name":"nested","names":["nested"]});
        browse("newFolder", request.clone()).unwrap();
        assert!(browse("newFolder", request.clone()).is_err());
        let preview = browse("previewDelete", request.clone()).unwrap();
        assert!(browse("delete", request.clone()).is_err());
        request["confirm"] = preview["fingerprint"].clone();
        let child = files.join("keep");
        std::fs::write(&child, b"mine").unwrap();
        assert!(browse("delete", request.clone()).is_err());
        assert_eq!(std::fs::read(&child).unwrap(), b"mine");
        request["confirm"] = browse("previewDelete", request.clone()).unwrap()["fingerprint"].clone();
        browse("delete", request.clone()).unwrap();
        assert!(!files.exists());
        request["name"] = Value::from("../unsafe");
        assert!(browse("newFile", request).is_err());
        std::fs::remove_dir(dir).unwrap();
    }
}
