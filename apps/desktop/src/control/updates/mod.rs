// New versions of the application. A release contains an installer and its signature in the format of
// minisign. The trusted comment of the signature names the file and the version, so that neither can
// be exchanged for another one with a valid signature.
//
// The installer is locked from the check of its signature until it ends. A file that is still open for
// writing cannot be locked, so `Copy` closes it with the last part.
//
// Nothing is offered without `repository` in `Cargo.toml`, or without a key.

#[cfg(feature = "fake")]
mod simulated;
mod version;

use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::path::PathBuf;

use minisign_verify::{PublicKey, Signature};
use underplay::CancellationToken;

use super::Problem;
use crate::platform::{self, Download, Outcome};

pub use version::Version;

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const KEY: &str = include_str!("key.pub");
const VERSION: &str = env!("CARGO_PKG_VERSION");
const SIGNATURE_LIMIT: u64 = 16 * 1024;
const PART: usize = 64 * 1024;

const NOT_DOWNLOADED: Problem = Problem::new("Not downloaded", "Check your internet connection.");
const DAMAGED: Problem = Problem::new("Not installed", "The download was damaged. Try again.");
const NOT_INSTALLED: Problem =
    Problem::new("Not installed", "Restart the computer, then try again.");

#[derive(Debug)]
pub enum Step {
    Percent(u8),
    Fetched,
    /// Without a problem if the user ended it.
    Ended(Option<Problem>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    Newer(Version),
    Newest,
    Failed,
}

/// Whether the application updates itself.
pub fn are_offered() -> bool {
    #[cfg(feature = "fake")]
    if simulated::is_wanted() {
        return true;
    }
    platform::INSTALLER.is_some() && !REPOSITORY.is_empty() && !KEY.is_empty()
}

/// The signature of a newer version is checked by `install`. Without a newer one, what an earlier
/// update has downloaded is removed.
#[allow(clippy::disallowed_methods)]
pub fn check() -> Check {
    #[cfg(feature = "fake")]
    if simulated::is_wanted() {
        return simulated::check();
    }
    let (Some(newest), Some(this)) = (newest(), Version::named(VERSION)) else {
        return Check::Failed;
    };
    if newest > this {
        return Check::Newer(newest);
    }
    let _ = std::fs::remove_dir_all(folder());
    Check::Newest
}

fn newest() -> Option<Version> {
    let file = platform::INSTALLER?;
    let url = format!("{REPOSITORY}/releases/latest/download/{file}.minisig");
    let signature = platform::download(&url).and_then(read);
    let signature = signature.inspect_err(|e| log::warn!("{url}: {e}")).ok()?;
    named_version(file, &Signature::decode(&signature).ok()?)
}

/// Ends with `Fetched` or `Ended`.
pub fn fetch(version: Version, cancel: CancellationToken) -> Box<dyn Iterator<Item = Step> + Send> {
    #[cfg(feature = "fake")]
    if simulated::is_wanted() {
        return Box::new(simulated::fetch(cancel));
    }
    Box::new(Fetch {
        version,
        cancel,
        copy: None,
        has_ended: false,
    })
}

/// Installs what `fetch` has downloaded, if its signature is valid. The installer ends the
/// application and opens the new version.
pub fn install(version: Version) -> Step {
    #[cfg(feature = "fake")]
    if simulated::is_wanted() {
        return simulated::install();
    }
    let outcome = checked(version).map(|_file| platform::update(&installer()));
    Step::Ended(match outcome {
        Ok(Outcome::Installed | Outcome::Declined) => None,
        Ok(Outcome::Failed) => Some(NOT_INSTALLED),
        Err(error) => {
            log::warn!("{error}");
            let is_damaged = error.kind() == ErrorKind::InvalidData;
            Some(if is_damaged { DAMAGED } else { NOT_INSTALLED })
        }
    })
}

struct Fetch {
    version: Version,
    cancel: CancellationToken,
    copy: Option<Copy>,
    has_ended: bool,
}

struct Copy {
    from: Download,
    to: File,
    done: u64,
    percent: u8,
}

impl Iterator for Fetch {
    type Item = Step;

    fn next(&mut self) -> Option<Step> {
        if self.has_ended {
            return None;
        }
        let step = match self.step() {
            _ if self.cancel.is_cancelled() => Step::Ended(None),
            Ok(step) => step,
            Err(error) => {
                log::warn!("{error}");
                Step::Ended(Some(NOT_DOWNLOADED))
            }
        };
        self.has_ended = !matches!(step, Step::Percent(_));
        Some(step)
    }
}

impl Fetch {
    fn step(&mut self) -> io::Result<Step> {
        let (percent, copy) = match self.copy.take() {
            Some(copy) => match copy.next_percent(&self.cancel)? {
                Some(next) => next,
                None => return Ok(Step::Fetched),
            },
            None if checked(self.version).is_ok() => return Ok(Step::Fetched),
            None => (0, start(self.version)?),
        };
        self.copy = Some(copy);
        Ok(Step::Percent(percent))
    }
}

#[allow(clippy::disallowed_methods)]
fn start(version: Version) -> io::Result<Copy> {
    let name = platform::INSTALLER.unwrap_or_default();
    let url = format!("{REPOSITORY}/releases/download/v{version}/{name}");
    std::fs::create_dir_all(folder())?;
    let signature = read(platform::download(&format!("{url}.minisig"))?)?;
    std::fs::write(signature_file(), signature)?;
    Ok(Copy {
        from: platform::download(&url)?,
        to: File::create(installer())?,
        done: 0,
        percent: 0,
    })
}

impl Copy {
    fn next_percent(mut self, cancel: &CancellationToken) -> io::Result<Option<(u8, Copy)>> {
        let mut part = vec![0; PART];
        while !cancel.is_cancelled() {
            let length = self.from.read(&mut part)?;
            if length == 0 {
                let is_whole = self.done >= self.from.size();
                return is_whole
                    .then_some(None)
                    .ok_or(ErrorKind::UnexpectedEof.into());
            }
            self.to.write_all(part.get(..length).unwrap_or_default())?;
            self.done += length as u64;
            let percent = percent(self.done, self.from.size());
            if percent > self.percent {
                self.percent = percent;
                return Ok(Some((percent, self)));
            }
        }
        Ok(None)
    }
}

fn percent(done: u64, size: u64) -> u8 {
    let percent = (done * 100).checked_div(size).unwrap_or_default();
    percent.min(100) as u8
}

#[allow(clippy::disallowed_methods)]
fn checked(version: Version) -> io::Result<File> {
    let signature = std::fs::read_to_string(signature_file())?;
    let mut file = platform::lock(&installer())?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    let name = platform::INSTALLER.unwrap_or_default();
    let is_valid = is_valid(KEY, &signature, name, version, &data);
    is_valid
        .then_some(file)
        .ok_or(ErrorKind::InvalidData.into())
}

fn is_valid(key: &str, signature: &str, file: &str, version: Version, data: &[u8]) -> bool {
    let (Ok(key), Ok(signature)) = (PublicKey::decode(key), Signature::decode(signature)) else {
        return false;
    };
    named_version(file, &signature) == Some(version) && key.verify(data, &signature, false).is_ok()
}

fn named_version(file: &str, signature: &Signature) -> Option<Version> {
    let version = signature.trusted_comment().strip_prefix(file)?;
    Version::named(version.strip_prefix(' ')?)
}

fn read(download: Download) -> io::Result<String> {
    let mut text = String::new();
    download.take(SIGNATURE_LIMIT).read_to_string(&mut text)?;
    Ok(text)
}

fn installer() -> PathBuf {
    folder().join(platform::INSTALLER.unwrap_or_default())
}

fn signature_file() -> PathBuf {
    folder().join("signature")
}

fn folder() -> PathBuf {
    std::env::temp_dir().join("underplay-update")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "Underplay-setup.exe";
    const DATA: &[u8] = b"installer";
    // Made with minisign for these tests.
    const TEST_KEY: &str = "untrusted comment: minisign public key 6C0C3A903DE70C36\n\
RWQ2DOc9kDoMbPDcw6rnghQexrwzzpls3m1Nfw3Z5SqhifFoaRfkdjXx";
    const SIGNATURE: &str = "untrusted comment: signature\n\
RUQ2DOc9kDoMbHQTj/UYLJH3QHvAacdSgAarLqPC+PwD2CcMoQxl84QGP4Z1vSBjEvhRg7/MNioXpfqXIt9aWwpw4Y2SjgTVFwc=\n\
trusted comment: Underplay-setup.exe 0.2.0\n\
VkEucMltPB3ibeWP6Nmaxr++bOQHsSdmr7iZeJA5+inc6ImcJIDbztJNRfQ1akK9J4lAd5WpYOqpOl5IUX9CCw==";

    fn check(key: &str, signature: &str, file: &str, version: [u32; 3], data: &[u8]) -> bool {
        let [major, minor, patch] = version;
        let version = Version::new(major, minor, patch);
        is_valid(key, signature, file, version, data)
    }

    #[test]
    fn a_signature_is_for_one_file_and_version() {
        assert!(check(TEST_KEY, SIGNATURE, FILE, [0, 2, 0], DATA));
        assert!(!check(TEST_KEY, SIGNATURE, FILE, [0, 2, 0], b"other"));
        assert!(!check(TEST_KEY, SIGNATURE, FILE, [0, 3, 0], DATA));
        assert!(!check(TEST_KEY, SIGNATURE, "Other", [0, 2, 0], DATA));
        let renamed = SIGNATURE.replace("0.2.0", "0.3.0");
        assert!(!check(TEST_KEY, &renamed, FILE, [0, 3, 0], DATA));
        assert!(!check("", SIGNATURE, FILE, [0, 2, 0], DATA));
        assert!(!check(TEST_KEY, "", FILE, [0, 2, 0], DATA));
    }

    #[test]
    fn the_key_is_missing_or_valid() {
        assert!(KEY.is_empty() || PublicKey::decode(KEY).is_ok());
    }

    #[test]
    fn counts_percent() {
        assert_eq!(percent(50, 200), 25);
        assert_eq!(percent(300, 200), 100);
        assert_eq!(percent(50, 0), 0);
    }
}
