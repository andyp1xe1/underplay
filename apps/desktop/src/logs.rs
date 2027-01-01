// Writes the messages of the application and its libraries to a file, and to the terminal if there is
// one. A full file replaces the old one, so there are never more than two.
//
// `UNDERPLAY_LOG=debug` adds the protocol. A message must never contain a code or a key.

use std::fs::{create_dir_all, rename, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use log::{LevelFilter, Log, Metadata, Record};

use crate::control::devices;

const NAME: &str = "log.txt";
const OLD_NAME: &str = "log.old.txt";
const MAX_BYTES: u64 = 1_000_000;
const OWN: &str = "underplay";
const DAY: u64 = 24 * 60 * 60;

pub fn start() {
    let Some(folder) = devices::folder() else {
        return;
    };
    let level = level();
    match Output::open(folder, MAX_BYTES) {
        Ok(output) => {
            if log::set_boxed_logger(Box::new(Logs(Mutex::new(output)))).is_ok() {
                log::set_max_level(level);
            }
        }
        Err(e) => eprintln!("no log: {e}"),
    }
    std::panic::set_hook(Box::new(|panic| log::error!("{panic}")));
}

pub fn file() -> Option<PathBuf> {
    let file = devices::folder()?.join(NAME);
    file.is_file().then_some(file)
}

#[allow(clippy::disallowed_methods)]
fn level() -> LevelFilter {
    let wanted = std::env::var("UNDERPLAY_LOG").ok();
    let wanted = wanted.and_then(|level| level.parse().ok());
    wanted.unwrap_or(LevelFilter::Info)
}

#[allow(clippy::disallowed_methods)]
fn now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

struct Logs(Mutex<Output>);

impl Log for Logs {
    fn enabled(&self, about: &Metadata) -> bool {
        about.target().starts_with(OWN)
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let text = record.args().to_string().replace('\n', "\n    ");
        let (time, level, target) = (time(now()), record.level(), record.target());
        let line = format!("{time} {level:<5} {target}: {text}\n");
        let _ = io::stderr().write_all(line.as_bytes());
        let mut output = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let _ = output.write(line.as_bytes());
    }

    fn flush(&self) {}
}

struct Output {
    folder: PathBuf,
    file: File,
    bytes: u64,
    most: u64,
}

impl Output {
    fn open(folder: PathBuf, most: u64) -> io::Result<Output> {
        create_dir_all(&folder)?;
        let file = append(&folder)?;
        let bytes = file.metadata()?.len();
        Ok(Output {
            folder,
            file,
            bytes,
            most,
        })
    }

    fn write(&mut self, line: &[u8]) -> io::Result<()> {
        if self.bytes + line.len() as u64 > self.most {
            rename(self.folder.join(NAME), self.folder.join(OLD_NAME))?;
            self.file = append(&self.folder)?;
            self.bytes = 0;
        }
        self.bytes += line.len() as u64;
        self.file.write_all(line)
    }
}

fn append(folder: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.append(true).create(true).open(folder.join(NAME))
}

fn time(since_1970: Duration) -> String {
    let (days, seconds) = (since_1970.as_secs() / DAY, since_1970.as_secs() % DAY);
    let (year, month, day) = date(days);
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let ms = since_1970.subsec_millis();
    format!("{year}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{ms:03}Z")
}

fn date(days_since_1970: u64) -> (u64, u64, u64) {
    let is_leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let (mut year, mut days) = (1970, days_since_1970);
    while days >= 365 + u64::from(is_leap(year)) {
        days -= 365 + u64::from(is_leap(year));
        year += 1;
    }
    let february = 28 + u64::from(is_leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    (year, month, days + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_time_in_utc() {
        for (seconds, expected) in [
            (0, "1970-01-01 00:00:00.007Z"),
            (951_782_399, "2000-02-28 23:59:59.007Z"),
            (951_782_400, "2000-02-29 00:00:00.007Z"),
            (1_798_761_599, "2026-12-31 23:59:59.007Z"),
            (4_107_542_400, "2100-03-01 00:00:00.007Z"),
        ] {
            let at = Duration::from_secs(seconds) + Duration::from_millis(7);
            assert_eq!(time(at), expected);
        }
    }

    #[test]
    #[allow(clippy::disallowed_methods)]
    fn a_full_file_replaces_the_old_one() {
        let name = format!("underplay-logs-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let read = |name| std::fs::read_to_string(folder.join(name)).unwrap_or_default();
        for line in ["1111\n", "2222\n", "3333\n", "4444\n", "5555\n"] {
            let mut output = Output::open(folder.clone(), 10).unwrap();
            output.write(line.as_bytes()).unwrap();
        }
        assert_eq!(
            (read(OLD_NAME).as_str(), read(NAME).as_str()),
            ("3333\n4444\n", "5555\n")
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
