//! Where pairings are kept: a text file in a directory, or in memory.
//!
//! Files are written to a temporary file and renamed (mode 0600 on unix).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::tvpipe::error::{Error, Result};

/// The item pairings are kept in.
pub const CREDENTIALS: &str = "credentials";

enum Kind {
    Dir(PathBuf),
    Memory(Mutex<BTreeMap<String, String>>),
}

/// Where pairings are kept. Cloning shares it.
#[derive(Clone)]
pub struct Storage(Arc<Kind>);

impl Storage {
    pub fn dir(path: impl Into<PathBuf>) -> Storage {
        Storage(Arc::new(Kind::Dir(path.into())))
    }

    /// Nothing on disk.
    pub fn memory() -> Storage {
        Storage(Arc::new(Kind::Memory(Mutex::new(BTreeMap::new()))))
    }

    /// The file an item is kept in, for directory storages.
    pub(crate) fn file(&self, item: &str) -> Option<PathBuf> {
        match &*self.0 {
            Kind::Dir(d) => Some(d.join(format!("{item}.txt"))),
            Kind::Memory(_) => None,
        }
    }

    /// Where an item is, for messages.
    pub(crate) fn describe(&self, item: &str) -> String {
        match self.file(item) {
            Some(f) => f.display().to_string(),
            None => format!("{item} (in memory)"),
        }
    }

    pub(crate) fn load(&self, item: &str) -> Result<Option<String>> {
        match &*self.0 {
            Kind::Dir(d) => match std::fs::read_to_string(d.join(format!("{item}.txt"))) {
                Ok(t) => Ok(Some(t)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(Error::io(
                    format!("storage: read {}", self.describe(item)),
                    e,
                )),
            },
            Kind::Memory(m) => Ok(m
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(item)
                .cloned()),
        }
    }

    pub(crate) fn save(&self, item: &str, text: &str) -> Result<()> {
        match &*self.0 {
            Kind::Dir(d) => write_private(&d.join(format!("{item}.txt")), text.as_bytes()),
            Kind::Memory(m) => {
                m.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(item.to_owned(), text.to_owned());
                Ok(())
            }
        }
    }
}

impl std::fmt::Debug for Storage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Storage({})", self.describe(CREDENTIALS))
    }
}

/// Writes `data` to `path` via a temporary file in the same directory and
/// a rename. The file is created with mode 0600 on unix.
pub(crate) fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)
        .map_err(|e| Error::io(format!("storage: create {}", dir.display()), e))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "item".to_owned());
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let ctx = |what: &str| format!("storage: {what} {}", tmp.display());
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let result = (|| {
        let mut f = opts.open(&tmp).map_err(|e| Error::io(ctx("create"), e))?;
        f.write_all(data).map_err(|e| Error::io(ctx("write"), e))?;
        f.sync_all().map_err(|e| Error::io(ctx("sync"), e))?;
        drop(f);
        std::fs::rename(&tmp, path)
            .map_err(|e| Error::io(format!("storage: rename to {}", path.display()), e))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A fresh directory for one test.
    pub(crate) fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cordless-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn dir_and_memory_round_trip() {
        let dir = temp_dir("storage");
        for s in [Storage::dir(dir.join("new")), Storage::memory()] {
            assert_eq!(s.load(CREDENTIALS).unwrap(), None);
            s.save(CREDENTIALS, "x").unwrap();
            assert_eq!(s.load(CREDENTIALS).unwrap().as_deref(), Some("x"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let f = dir.join("new").join("credentials.txt");
            assert_eq!(
                std::fs::metadata(f).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
