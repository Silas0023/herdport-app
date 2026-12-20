//! Private file manager services for the bundled transfer frame.
mod copy;
mod jobs;
mod local;
mod paths;
mod protocol;
mod sftp;
mod store;
mod targets;

use anyhow::{Result, bail, ensure};
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    File,
    Folder,
    Link,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Info {
    kind: Kind,
    size: Option<u64>,
    modified: Option<u64>,
    executable: bool,
}

#[derive(Clone, Debug, Serialize)]
struct Entry {
    name: String,
    #[serde(flatten)]
    info: Info,
}

pub(crate) fn probe(ep: &crate::remote::ssh::Endpoint) -> Result<()> {
    sftp::Sftp::connect(ep)?.home()?;
    Ok(())
}

pub(crate) fn request(action: &str, data: Value) -> Result<Value> {
    match action {
        "targets" => targets::list(),
        "jobs" | "start" | "continue" | "cancel" | "retry" | "clear" => jobs::handle(action, data),
        "list" | "previewDelete" => store::browse(action, data),
        "newFolder" | "newFile" | "rename" | "delete" => {
            ensure!(!jobs::busy(), "Wait for the transfer queue to finish before changing files.");
            store::browse(action, data)
        }
        _ => bail!("Unknown transfer request"),
    }
}
