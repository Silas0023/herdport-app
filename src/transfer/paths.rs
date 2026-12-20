//! Keep remote POSIX names and native paths distinct. Never use PathBuf::join
//! for a remote path on Windows. Validate every component before copying a tree.
use anyhow::{Result, ensure};

const MAX_PATH_BYTES: usize = 32768;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    Windows,
    Posix,
}

impl Syntax {
    pub const HOST: Self = if cfg!(windows) { Self::Windows } else { Self::Posix };

    fn separator(self) -> char {
        if self == Self::Windows { '\\' } else { '/' }
    }

    pub fn leaf(self, name: &str) -> Result<()> {
        ensure!(
            !matches!(name, "" | "." | "..") && !name.contains(['/', '\\']) && !name.chars().any(char::is_control),
            "Enter a single file or folder name without separators or control characters."
        );
        if self == Self::Windows {
            let stem = name.split('.').next().unwrap().trim_end().to_ascii_uppercase();
            let device = matches!(stem.as_str(), "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$")
                || stem
                    .strip_prefix("COM")
                    .or_else(|| stem.strip_prefix("LPT"))
                    .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s));
            ensure!(
                !device && !name.ends_with([' ', '.']) && !name.contains(['<', '>', ':', '"', '|', '?', '*']),
                "Windows cannot use the file name {name:?}."
            );
        }
        Ok(())
    }

    /// Canonical spelling only, including a trailing separator for drive roots.
    pub fn path(self, input: &str) -> Result<String> {
        ensure!(input.len() <= MAX_PATH_BYTES, "Path too long.");
        let path = match self {
            Self::Windows => input.replace('/', "\\"),
            Self::Posix => input.to_string(),
        };
        let tail = match self {
            Self::Windows => {
                ensure!(
                    matches!(path.as_bytes(),[letter,b':',b'\\',..] if letter.is_ascii_alphabetic()),
                    "Choose a local drive, for example C:\\Users. Network and device paths are unavailable."
                );
                &path[3..]
            }
            Self::Posix => path.strip_prefix('/').ok_or_else(|| anyhow::anyhow!("Use an absolute path starting with /."))?,
        };
        let sep = self.separator();
        let mut out = path[..path.len() - tail.len()].to_string();
        for (i, name) in tail.split(sep).filter(|p| !p.is_empty()).enumerate() {
            self.leaf(name)?;
            if i > 0 {
                out.push(sep)
            }
            out.push_str(name);
        }
        Ok(out)
    }

    pub fn child(self, parent: &str, name: &str) -> Result<String> {
        self.leaf(name)?;
        let sep = self.separator();
        let path = format!("{}{sep}{name}", parent.trim_end_matches(sep));
        ensure!(path.len() <= MAX_PATH_BYTES, "Path too long.");
        Ok(path)
    }

    pub fn split<'a>(self, path: &'a str) -> Option<(&'a str, &'a str)> {
        let (parent, name) = path.rsplit_once(self.separator())?;
        if name.is_empty() {
            return None;
        }
        let len = parent.len().max(if self == Self::Windows { 3 } else { 1 });
        Some((path.get(..len)?, name))
    }
}

#[cfg(test)]
mod tests {
    use super::Syntax::*;
    #[test]
    fn native_drive_roots_and_remote_roots_cannot_be_items() {
        assert_eq!(Windows.path("F:/Projects/文 件//").unwrap(), r"F:\Projects\文 件");
        assert_eq!(Windows.split(r"C:\a"), Some((r"C:\", "a")));
        assert_eq!(Windows.split(r"C:\"), None);
        assert_eq!(Posix.split("/a"), Some(("/", "a")));
        assert_eq!(Posix.split("/"), None);
        assert_eq!(Posix.child("/", "文 件").unwrap(), "/文 件");
        assert_eq!(Posix.path("/folder/it's $ok/").unwrap(), "/folder/it's $ok");
        for path in
            [r"\\share\a", r"\\?\D:\", r"\\.\pipe\x", r"C:file", r"F:\a\..\b", r"F:\NUL.txt", r"C:\file:stream", "C:/a./x"]
        {
            assert!(Windows.path(path).is_err(), "{path}");
        }
        for path in ["..", "relative", "/a/../b", "/a/./b", "/a\0b", "/a\\b"] {
            assert!(Posix.path(path).is_err(), "{path}");
        }
        for bad in ["", "..", ".", "../evil", "a/b", "a\\b", "x\0", "bad\nline"] {
            for syntax in [Posix, Windows] {
                assert!(syntax.child("/tmp", bad).is_err())
            }
        }
        for name in ["aux", "ConIn$.log", "nul .txt", "PRN", "lpt²", "COM1", "x:meta", "dir.", "x?", "a "] {
            assert!(Windows.leaf(name).is_err(), "{name}");
        }
        for name in ["ok.txt", "COM10", "CON-setup", "it's fine", "中文", "file.name.tar.gz"] {
            assert!(Windows.leaf(name).is_ok())
        }
    }
}
