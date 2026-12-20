//! The subset of SFTP v3 used by the two file panes (draft-ietf-secsh-filexfer-02).
//! OpenSSH owns authentication, encryption and transport. Paths are length-prefixed
//! bytes, never interpolated into commands or extracted from the "ls -l" string.
use super::{Entry, Info, Kind};
use anyhow::{Context, Result, bail, ensure};
use std::io::Read;

pub const INIT: u8 = 1;
pub const VERSION: u8 = 2;
pub const OPEN: u8 = 3;
pub const CLOSE: u8 = 4;
pub const READ: u8 = 5;
pub const WRITE: u8 = 6;
pub const LSTAT: u8 = 7;
pub const FSTAT: u8 = 8;
pub const OPENDIR: u8 = 11;
pub const READDIR: u8 = 12;
pub const REMOVE: u8 = 13;
pub const MKDIR: u8 = 14;
pub const RMDIR: u8 = 15;
pub const REALPATH: u8 = 16;
pub const RENAME: u8 = 18;
pub const STATUS: u8 = 101;
pub const HANDLE: u8 = 102;
pub const DATA: u8 = 103;
pub const NAME: u8 = 104;
pub const ATTRS: u8 = 105;
pub const EXTENDED: u8 = 200;
pub const POSIX_RENAME: &str = "posix-rename@openssh.com";
pub const READ_ONLY: u32 = 1;
pub const CREATE_NEW: u32 = 2 | 8 | 32; // WRITE | CREAT | EXCL
pub const PERMISSIONS: u32 = 4;
pub const OK: u32 = 0;
pub const EOF: u32 = 1;
pub const MISSING: u32 = 2;
const MAX_FRAME: usize = 1024 * 1024;

#[derive(Debug)]
pub struct Packet(Vec<u8>);

impl Packet {
    pub fn new(kind: u8) -> Self {
        Self(vec![0, 0, 0, 0, kind, 0, 0, 0, 0])
    }

    pub fn int(mut self, n: u32) -> Self {
        self.0.extend(n.to_be_bytes());
        self
    }

    pub fn offset(mut self, n: u64) -> Self {
        self.0.extend(n.to_be_bytes());
        self
    }

    pub fn string(mut self, data: impl AsRef<[u8]>) -> Self {
        let data = data.as_ref();
        self.0.extend((data.len() as u32).to_be_bytes());
        self.0.extend(data);
        self
    }

    pub fn encode(mut self, id: u32) -> Result<Vec<u8>> {
        let len = self.0.len() - 4;
        ensure!(len <= MAX_FRAME, "SFTP request too large");
        self.0[..4].copy_from_slice(&(len as u32).to_be_bytes());
        self.0[5..9].copy_from_slice(&id.to_be_bytes());
        Ok(self.0)
    }
}

pub struct Reply {
    pub kind: u8,
    pub id: u32,
    raw: Vec<u8>,
}

impl Reply {
    pub fn read(input: &mut impl Read) -> Result<Self> {
        let mut size = [0; 4];
        input.read_exact(&mut size)?;
        let len = u32::from_be_bytes(size) as usize;
        ensure!((5..=MAX_FRAME).contains(&len), "Invalid SFTP frame length ({len}). Check the server's SFTP subsystem.");
        let mut raw = vec![0; len];
        input.read_exact(&mut raw)?;
        Ok(Self { kind: raw[0], id: u32::from_be_bytes(raw[1..5].try_into().unwrap()), raw })
    }

    pub fn extensions(&self) -> Result<bool> {
        ensure!(self.kind == VERSION && self.id == 3, "This server does not support SFTP v3.");
        let mut body = Reader(&self.raw[5..]);
        let mut rename = false;
        while !body.0.is_empty() {
            let (k, v) = (body.string()?, body.string()?);
            rename |= k == POSIX_RENAME.as_bytes() && v == b"1";
        }
        Ok(rename)
    }

    pub fn status(&self, allowed: u32) -> Result<bool> {
        if self.kind != STATUS {
            return Ok(false);
        }
        let mut body = Reader(&self.raw[5..]);
        let code = body.int()?;
        if code == allowed {
            return Ok(true);
        }
        let label = match code {
            1 => "Unexpected end of file",
            2 => "File or folder not found",
            3 => "Permission denied",
            4 => "The server refused the operation",
            8 => "Operation not supported by the server",
            _ => "Unexpected server response",
        };
        let message = String::from_utf8_lossy(body.string().unwrap_or_default())
            .chars()
            .filter(|c| !c.is_control())
            .take(170)
            .collect::<String>();
        if message.is_empty() {
            bail!("{label} (SFTP {code})")
        }
        bail!("{label} (SFTP {code}, {message})")
    }

    pub fn ok(&self) -> Result<()> {
        ensure!(self.status(OK)?, "Expected an SFTP status");
        Ok(())
    }

    pub fn expect(&self, kind: u8) -> Result<Reader<'_>> {
        if self.kind == STATUS {
            self.ok()?;
        }
        ensure!(self.kind == kind, "Unexpected SFTP response {} (expected {kind})", self.kind);
        Ok(Reader(&self.raw[5..]))
    }

    pub fn handle(&self) -> Result<Vec<u8>> {
        let data = self.expect(HANDLE)?.string()?;
        ensure!(data.len() <= 256, "Invalid SFTP file handle");
        Ok(data.to_vec())
    }

    pub fn names(&self) -> Result<Vec<Entry>> {
        let mut body = self.expect(NAME)?;
        let n = body.int()?;
        ensure!(n > 0 && (n as usize) <= body.0.len() / 12, "Invalid SFTP name count");
        let mut entries = Vec::new();
        for _ in 0..n {
            // An empty name cannot be a path component. Preserve that distinction
            // rather than replacing undecodable bytes with a real file's name.
            let name = std::str::from_utf8(body.string()?).unwrap_or_default().to_owned();
            let _longname = body.string()?;
            let info = body.info()?;
            entries.push(Entry { name, info });
        }
        Ok(entries)
    }
}

pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (v, rest) = self.0.split_at_checked(n).context("Incomplete SFTP message")?;
        self.0 = rest;
        Ok(v)
    }

    fn int(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    pub fn string(&mut self) -> Result<&'a [u8]> {
        let n = self.int()?;
        self.take(n as usize)
    }

    pub fn info(&mut self) -> Result<Info> {
        let flags = self.int()?;
        ensure!(flags & !0x8000_000f == 0, "Invalid SFTP attributes");
        let size = if flags & 1 != 0 { Some(u64::from_be_bytes(self.take(8)?.try_into().unwrap())) } else { None };
        if flags & 2 != 0 {
            self.take(8)?;
        }
        let mode = if flags & PERMISSIONS != 0 { self.int()? } else { 0 };
        let modified = if flags & 8 != 0 {
            self.take(4)?;
            Some(self.int()? as u64)
        } else {
            None
        };
        if flags & 0x8000_0000 != 0 {
            let n = self.int()?;
            for _ in 0..n {
                self.string()?;
                self.string()?;
            }
        }
        let kind = match mode & 0o170000 {
            0o100000 => Kind::File,
            0o040000 => Kind::Folder,
            0o120000 => Kind::Link,
            _ => Kind::Other,
        };
        Ok(Info { kind, size, modified, executable: mode & 0o111 != 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn reply(packet: Packet) -> Reply {
        Reply::read(&mut &packet.encode(7).unwrap()[..]).unwrap()
    }

    #[test]
    fn lengths_and_counts_are_bounded_before_allocation() {
        for bad in [&[0, 0, 0, 1, 101][..], &[255, 255, 255, 255], &[0, 0, 0, 9, 1, 2, 3, 4, 5]] {
            assert!(Reply::read(&mut &*bad).is_err());
        }
        assert!(reply(Packet::new(NAME).int(u32::MAX)).names().is_err());
        assert!(reply(Packet::new(HANDLE).int(u32::MAX)).handle().is_err());
        assert!(reply(Packet::new(HANDLE).string([0; 257])).handle().is_err());
        assert!(reply(Packet::new(STATUS).int(3)).status(MISSING).is_err());
        assert!(reply(Packet::new(STATUS).int(MISSING)).status(MISSING).unwrap());
        assert!(reply(Packet::new(STATUS).int(OK)).expect(DATA).is_err());
    }

    #[test]
    fn directory_entries_are_not_parsed_from_shell_output() {
        let p = Packet::new(NAME)
            .int(2)
            .string("a $'中文'.txt")
            .string("ignored text")
            .int(0x8000_000f)
            .offset(9_000_000_000)
            .int(23)
            .int(42)
            .int(0o100600)
            .int(3)
            .int(4)
            .int(1)
            .string("x")
            .string("y")
            .string("folder")
            .string("")
            .int(PERMISSIONS)
            .int(0o040755);
        let names = reply(p).names().unwrap();
        assert_eq!(names[0].name, "a $'中文'.txt");
        assert_eq!(names[0].info.size, Some(9_000_000_000));
        assert_eq!(names[0].info.modified, Some(4));
        assert_eq!(names[1].info.kind, Kind::Folder);
        let unrepresentable = Packet::new(NAME).int(1).string([0xff]).string("").int(0);
        assert!(reply(unrepresentable).names().unwrap()[0].name.is_empty());
    }
}
