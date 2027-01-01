//! Storage for named pieces of data.
//!
//! ```no_run
//! use underplay_storage::{Directory, Storage};
//!
//! let storage = Directory::new("/var/lib/my-app");
//! storage.save("window", b"1280x720")?;
//! assert_eq!(storage.load("window")?.as_deref(), Some(&b"1280x720"[..]));
//! # Ok::<(), std::io::Error>(())
//! ```

#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Error, ErrorKind, Result, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// Keeps data under names.
pub trait Storage: Send + Sync {
    /// Returns what was last saved as `name`.
    fn load(&self, name: &str) -> Result<Option<Vec<u8>>>;

    /// Saves `data` as `name`. A failure leaves the old data intact.
    fn save(&self, name: &str, data: &[u8]) -> Result<()>;

    /// Removes what is saved as `name`, if there is anything.
    fn remove(&self, name: &str) -> Result<()>;
}

/// Keeps data until it is dropped.
#[derive(Debug, Default)]
pub struct Memory(Mutex<BTreeMap<String, Vec<u8>>>);

impl Memory {
    fn data(&self) -> MutexGuard<'_, BTreeMap<String, Vec<u8>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Storage for Memory {
    fn load(&self, name: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.data().get(name).cloned())
    }

    fn save(&self, name: &str, data: &[u8]) -> Result<()> {
        self.data().insert(name.to_owned(), data.to_vec());
        Ok(())
    }

    fn remove(&self, name: &str) -> Result<()> {
        self.data().remove(name);
        Ok(())
    }
}

/// Keeps one file per name. On Unix only the owner can read the files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directory {
    path: PathBuf,
}

impl Directory {
    /// Uses the directory at `path`, which is created by the first save.
    pub fn new(path: impl Into<PathBuf>) -> Directory {
        Directory { path: path.into() }
    }

    /// Uses the directory for `app` in the user's configuration directory, if there is one.
    #[allow(clippy::disallowed_methods)]
    pub fn for_app(app: &str) -> Option<Directory> {
        let directory = config_directory(|name| std::env::var_os(name))?;
        Some(Directory::new(directory.join(app)))
    }

    /// Returns the path, e.g. for files that the application writes itself.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn file(&self, name: &str) -> Result<PathBuf> {
        let valid = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        if name.is_empty() || name.starts_with('.') || !name.chars().all(valid) {
            let message = format!("invalid storage name {name:?}");
            return Err(Error::new(ErrorKind::InvalidInput, message));
        }
        Ok(self.path.join(name))
    }
}

impl Storage for Directory {
    #[allow(clippy::disallowed_methods)]
    fn load(&self, name: &str) -> Result<Option<Vec<u8>>> {
        match std::fs::read(self.file(name)?) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            result => result.map(Some),
        }
    }

    fn save(&self, name: &str, data: &[u8]) -> Result<()> {
        let path = self.file(name)?;
        std::fs::create_dir_all(&self.path)?;
        let temporary = format!(".{name}.{}", std::process::id());
        let temporary = self.path.join(temporary);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let write = || {
            let mut file = options.open(&temporary)?;
            file.write_all(data)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temporary, path)
        };
        write().inspect_err(|_| {
            let _ = std::fs::remove_file(&temporary);
        })
    }

    #[allow(clippy::disallowed_methods)]
    fn remove(&self, name: &str) -> Result<()> {
        match std::fs::remove_file(self.file(name)?) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

fn config_directory(variable: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let path = |name| {
        let path = variable(name).map(PathBuf::from);
        path.filter(|p| p.is_absolute())
    };
    if cfg!(windows) {
        path("APPDATA")
    } else if cfg!(target_os = "macos") {
        path("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        path("XDG_CONFIG_HOME").or_else(|| path("HOME").map(|h| h.join(".config")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(storage: &dyn Storage) {
        assert_eq!(storage.load("a").unwrap(), None);
        storage.save("a", b"first").unwrap();
        storage.save("a", b"second").unwrap();
        storage.save("b.plist", b"").unwrap();
        assert_eq!(storage.load("a").unwrap().unwrap(), b"second");
        assert_eq!(storage.load("b.plist").unwrap().unwrap(), b"");
        storage.save("c", b"third").unwrap();
        storage.remove("c").unwrap();
        storage.remove("c").unwrap();
        assert_eq!(storage.load("c").unwrap(), None);
    }

    #[test]
    fn memory() {
        check(&Memory::default());
    }

    #[test]
    fn directory() {
        let directory = format!("underplay-storage-{}", std::process::id());
        let storage = Directory::new(std::env::temp_dir().join(directory).join("new"));
        check(&storage);
        let files = std::fs::read_dir(&storage.path).unwrap();
        assert_eq!(files.count(), 2);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = std::fs::metadata(storage.path.join("a")).unwrap();
            assert_eq!(file.permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(storage.path.parent().unwrap()).unwrap();
    }

    #[test]
    fn names_stay_inside_the_directory() {
        let storage = Directory::new("/nowhere");
        for name in ["", ".", "..", "../a", "a/b", "a\\b", "c:a"] {
            let error = storage.load(name).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{name}");
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn configuration_directory() {
        let directory = |xdg: Option<&str>, home: Option<&str>| {
            config_directory(|name| match name {
                "XDG_CONFIG_HOME" => xdg.map(OsString::from),
                "HOME" => home.map(OsString::from),
                _ => None,
            })
        };
        assert_eq!(directory(Some("/x"), Some("/h")), Some("/x".into()));
        let default = Some("/h/.config".into());
        assert_eq!(directory(Some("relative"), Some("/h")), default);
        assert_eq!(directory(None, None), None);
    }
}
