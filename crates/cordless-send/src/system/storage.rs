use std::io::{ErrorKind, Result, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const FILE: &str = "pairings.plist";

#[derive(Clone)]
pub(crate) enum Storage {
    Directory(PathBuf),
    Memory(Arc<Mutex<Option<Vec<u8>>>>),
}

impl Storage {
    #[allow(clippy::disallowed_methods)]
    pub(crate) fn load(&self) -> Result<Option<Vec<u8>>> {
        match self {
            Storage::Memory(data) => Ok(data.lock().unwrap_or_else(|e| e.into_inner()).clone()),
            Storage::Directory(dir) => match std::fs::read(dir.join(FILE)) {
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                result => result.map(Some),
            },
        }
    }

    pub(crate) fn save(&self, new: &[u8]) -> Result<()> {
        let dir = match self {
            Storage::Directory(dir) => dir,
            Storage::Memory(data) => {
                *data.lock().unwrap_or_else(|e| e.into_inner()) = Some(new.to_vec());
                return Ok(());
            }
        };
        std::fs::create_dir_all(dir)?;
        let temporary = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let write = || {
            let mut file = options.open(&temporary)?;
            file.write_all(new)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temporary, dir.join(FILE))
        };
        write().inspect_err(|_| {
            let _ = std::fs::remove_file(&temporary);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads() {
        let dir = std::env::temp_dir().join(format!("cordless-storage-{}", std::process::id()));
        let storages = [
            Storage::Directory(dir.join("new")),
            Storage::Memory(Arc::default()),
        ];
        for storage in storages {
            assert_eq!(storage.load().unwrap(), None);
            for content in [b"first".as_slice(), b"second"] {
                storage.save(content).unwrap();
                assert_eq!(storage.load().unwrap().unwrap(), content);
            }
        }
        let files: Vec<_> = std::fs::read_dir(dir.join("new")).unwrap().collect();
        assert_eq!(files.len(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = files[0].as_ref().unwrap().metadata().unwrap().permissions();
            assert_eq!(mode.mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
