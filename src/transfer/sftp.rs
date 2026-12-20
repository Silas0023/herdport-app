//! One SSH subsystem per operation, reused for every file in a tree. No user
//! paths enter the SSH argument list. Keep both pipe directions moving even on
//! high-latency links, and bound the memory of a slow or misbehaving peer.
use super::{Entry, Info, Kind, protocol::*};
use crate::remote::ssh;
use anyhow::{Context, Result, bail, ensure};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const BLOCK: usize = 32 * 1024;
const WINDOW: usize = 32;
const TIMEOUT: Duration = Duration::from_secs(40);

pub struct Sftp {
    process: Child,
    input: Option<mpsc::SyncSender<Vec<u8>>>,
    replies: mpsc::Receiver<Result<Reply>>,
    error: Arc<Mutex<String>>,
    serial: u32,
    pending: HashSet<u32>,
    posix_rename: bool,
}

impl Drop for Sftp {
    fn drop(&mut self) {
        // Closing stdin normally ends ssh. Only reap the child this operation spawned.
        self.input.take();
        for _ in 0..25 {
            if self.process.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Sftp {
    pub fn connect(endpoint: &ssh::Endpoint) -> Result<Self> {
        let mut command = if crate::wsl::active().is_some() {
            crate::wsl::command("ssh", None)
        } else {
            crate::spawn::detached_command("ssh")
        };
        command.arg("-s").args(endpoint.args(&ssh::root()?)).arg("sftp");
        Self::start(command)
    }

    fn start(mut command: Command) -> Result<Self> {
        let mut process = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Cannot start OpenSSH")?;
        let mut writer = process.stdin.take().unwrap();
        let mut reader = process.stdout.take().unwrap();
        let mut stderr = process.stderr.take().unwrap();
        let error = Arc::new(Mutex::new(String::new()));
        let log = error.clone();
        std::thread::spawn(move || {
            let mut buf = [0; 1024];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut text = log.lock().unwrap();
                if text.len() < 4096 {
                    text.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
            }
        });
        let (input, requests) = mpsc::sync_channel::<Vec<u8>>(WINDOW);
        let (send, replies) = mpsc::sync_channel(WINDOW);
        let failed = send.clone();
        std::thread::spawn(move || {
            for packet in requests {
                if let Err(e) = writer.write_all(&packet) {
                    let _ = failed.send(Err(e.into()));
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            loop {
                let response = Reply::read(&mut reader);
                let stop = response.is_err();
                if send.send(response).is_err() || stop {
                    break;
                }
            }
        });
        let mut client =
            Self { process, input: Some(input), replies, error, serial: 3, pending: HashSet::new(), posix_rename: false };
        client.send(Packet::new(INIT))?;
        client.posix_rename = client.receive()?.extensions()?;
        Ok(client)
    }

    fn send(&mut self, packet: Packet) -> Result<u32> {
        let id = self.serial;
        self.serial = self.serial.wrapping_add(1);
        ensure!(self.pending.len() < WINDOW && !self.pending.contains(&id), "SFTP request window exceeded");
        self.input.as_ref().unwrap().try_send(packet.encode(id)?).map_err(|_| anyhow::anyhow!("SFTP connection closed"))?;
        self.pending.insert(id);
        Ok(id)
    }

    fn receive(&mut self) -> Result<Reply> {
        let reply = match self.replies.recv_timeout(TIMEOUT) {
            Ok(Ok(reply)) => reply,
            err => {
                self.pending.clear();
                let msg = self.error.lock().unwrap().trim().chars().take(420).collect::<String>();
                if !msg.is_empty() {
                    bail!("SSH · {msg}")
                }
                match err {
                    Ok(Err(e)) => return Err(e.context("SFTP connection lost. Check the SSH key and server subsystem")),
                    _ => bail!("SFTP did not answer. Check the network and retry."),
                }
            }
        };
        ensure!(self.pending.remove(&reply.id), "Unexpected SFTP response ID");
        Ok(reply)
    }

    fn request(&mut self, packet: Packet) -> Result<Reply> {
        ensure!(self.pending.is_empty(), "Unfinished SFTP request");
        self.send(packet)?;
        self.receive()
    }

    fn with_handle<T>(&mut self, open: Packet, work: impl FnOnce(&mut Self, &[u8]) -> Result<T>) -> Result<T> {
        let handle = self.request(open)?.handle()?;
        let result = work(self, &handle);
        // On cancellation/errors, drain in-flight requests before removing the partial file.
        while !self.pending.is_empty() {
            self.receive()?;
        }
        let close = self.request(Packet::new(CLOSE).string(handle)).and_then(|v| v.ok());
        let value = result?;
        close?;
        Ok(value)
    }

    pub fn home(&mut self) -> Result<String> {
        let mut names = self.request(Packet::new(REALPATH).string("."))?.names()?;
        ensure!(names.len() == 1, "Unexpected SFTP home response");
        Ok(names.pop().unwrap().name)
    }

    pub fn stat(&mut self, path: &str) -> Result<Option<Info>> {
        let reply = self.request(Packet::new(LSTAT).string(path))?;
        if reply.status(MISSING)? {
            return Ok(None);
        }
        Ok(Some(reply.expect(ATTRS)?.info()?))
    }

    // Validate even deep absolute paths in one round trip per window. LSTAT
    // inspects the path component itself, including links to directories.
    pub fn check_directories(&mut self, paths: &[&str]) -> Result<()> {
        for chunk in paths.chunks(WINDOW) {
            let mut pending = HashMap::new();
            for &path in chunk {
                pending.insert(self.send(Packet::new(LSTAT).string(path))?, path);
            }
            for _ in chunk {
                let reply = self.receive()?;
                let path = pending.remove(&reply.id).context("Unknown folder response")?;
                let info = reply.expect(ATTRS).with_context(|| format!("Cannot inspect {path}"))?.info()?;
                ensure!(info.kind == Kind::Folder, "Not a regular folder: {path}. Links are not followed.");
            }
        }
        Ok(())
    }

    pub fn entries(&mut self, path: &str, mut visit: impl FnMut(Entry) -> Result<()>) -> Result<()> {
        self.with_handle(Packet::new(OPENDIR).string(path), |s, h| {
            loop {
                let reply = s.request(Packet::new(READDIR).string(h))?;
                if reply.status(EOF)? {
                    break;
                }
                for entry in reply.names()? {
                    if !matches!(entry.name.as_str(), "." | "..") {
                        visit(entry)?;
                    }
                }
            }
            Ok(())
        })
    }

    pub fn mkdir(&mut self, path: &str) -> Result<()> {
        self.request(Packet::new(MKDIR).string(path).int(PERMISSIONS).int(0o700))?.ok()
    }

    pub fn rename(&mut self, old: &str, new: &str, replace: bool) -> Result<()> {
        let packet = if replace {
            ensure!(self.posix_rename, "The server cannot replace files atomically. Choose Keep both.");
            Packet::new(EXTENDED).string(POSIX_RENAME)
        } else {
            Packet::new(RENAME)
        };
        self.request(packet.string(old).string(new))?.ok()
    }

    pub fn remove(&mut self, path: &str, folder: bool) -> Result<()> {
        self.request(Packet::new(if folder { RMDIR } else { REMOVE }).string(path))?.ok()
    }

    fn create(path: &str, executable: bool) -> Packet {
        Packet::new(OPEN).string(path).int(CREATE_NEW).int(PERMISSIONS).int(if executable { 0o700 } else { 0o600 })
    }

    pub fn touch(&mut self, path: &str) -> Result<()> {
        self.with_handle(Self::create(path, false), |_, _| Ok(()))
    }

    /// Report only acknowledged bytes. At most 1 MiB can still be in flight.
    pub fn upload(
        &mut self,
        path: &str,
        source: &mut impl Read,
        info: &Info,
        created: &mut bool,
        mut progress: impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        let size = info.size.context("Missing file size")?;
        self.with_handle(Self::create(path, info.executable), |s, h| {
            *created = true;
            let mut writes = HashMap::new();
            let mut offset = 0;
            let mut buf = vec![0; BLOCK];
            while offset < size || !writes.is_empty() {
                while offset < size && writes.len() < WINDOW {
                    let n = (size - offset).min(BLOCK as u64) as usize;
                    source.read_exact(&mut buf[..n]).context("Local file changed during upload")?;
                    let id = s.send(Packet::new(WRITE).string(h).offset(offset).string(&buf[..n]))?;
                    writes.insert(id, n as u64);
                    offset += n as u64;
                }
                let reply = s.receive()?;
                reply.ok()?;
                progress(writes.remove(&reply.id).context("Unknown write response")?)?;
            }
            ensure!(source.read(&mut buf[..1])? == 0, "Local file grew during upload");
            let actual = s.request(Packet::new(FSTAT).string(h))?.expect(ATTRS)?.info()?;
            ensure!(actual.size == Some(size), "Uploaded file size differs from source");
            Ok(())
        })
    }

    pub fn download(
        &mut self,
        path: &str,
        dest: &mut (impl Write + Seek),
        info: &Info,
        mut progress: impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        let size = info.size.context("Missing remote file size")?;
        self.with_handle(Packet::new(OPEN).string(path).int(READ_ONLY).int(0), |s, h| {
            let check = |s: &mut Self| -> Result<()> {
                let current = s.request(Packet::new(FSTAT).string(h))?.expect(ATTRS)?.info()?;
                ensure!(
                    current.kind == Kind::File && current.size == info.size && current.modified == info.modified,
                    "Remote file changed during download"
                );
                Ok(())
            };
            check(s)?;
            let mut reads = HashMap::new();
            let (mut offset, mut position) = (0, 0);
            let request = |at, n| Packet::new(READ).string(h).offset(at).int(n);
            while offset < size || !reads.is_empty() {
                while offset < size && reads.len() < WINDOW {
                    let n = (size - offset).min(BLOCK as u64) as u32;
                    let id = s.send(request(offset, n))?;
                    reads.insert(id, (offset, n));
                    offset += n as u64;
                }
                let reply = s.receive()?;
                let (at, n) = reads.remove(&reply.id).context("Unknown read response")?;
                let data = reply.expect(DATA)?.string()?;
                ensure!(!data.is_empty() && data.len() <= n as usize, "Invalid SFTP read size");
                if at != position {
                    dest.seek(SeekFrom::Start(at))?;
                }
                dest.write_all(data)?;
                position = at + data.len() as u64;
                progress(data.len() as u64)?;
                // Short reads are legal, including when a server advertises a smaller block size.
                if data.len() < n as usize {
                    let left = n - data.len() as u32;
                    let id = s.send(request(position, left))?;
                    reads.insert(id, (position, left));
                }
            }
            check(s)
        })
    }
}
