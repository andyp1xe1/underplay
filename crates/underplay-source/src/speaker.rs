use std::sync::mpsc;
use std::time::Instant;

use crate::{platform, Result};

/// Sample rate of all sound.
pub const SAMPLE_RATE: u32 = 44_100;

pub(crate) type Pcm = (Vec<[i16; 2]>, Instant);

/// Source of sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Speaker<'a> {
    /// Extra speaker with this name, which exists only for this process. It receives only what is
    /// played on it, after the volume of the speaker is applied.
    ///
    /// Windows selects it by itself. On Linux, the user or the application selects it, and the
    /// system remembers the choice and the volume by name.
    Virtual(&'a str),
    /// What is played on this computer, which keeps playing it. On Linux, only the selected speaker.
    Existing,
}

/// [`Speaker`] in use. Dropping it ends the sound and removes a virtual speaker.
pub struct OpenSpeaker {
    _platform: platform::speaker::OpenSpeaker,
}

/// Sound of a [`Speaker`]: samples at [`SAMPLE_RATE`], each a left and a right value, with the time
/// of the first one.
///
/// Waits for the next sound. Nothing arrives while nothing is played on a virtual speaker. Ends when
/// [`OpenSpeaker`] is dropped or the system removes it.
pub struct Sound(mpsc::Receiver<Pcm>);

impl Iterator for Sound {
    type Item = Pcm;

    fn next(&mut self) -> Option<Pcm> {
        self.0.recv().ok()
    }
}

/// Opens a speaker.
///
/// # Errors
///
/// [`Error::Unavailable`](crate::Error::Unavailable) if PipeWire does not run or the Windows driver
/// is not installed. [`Speaker::Existing`] requires no driver.
pub fn speaker(speaker: Speaker<'_>) -> Result<(OpenSpeaker, Sound)> {
    let (output, sound) = mpsc::channel();
    let platform = platform::speaker::OpenSpeaker::new(speaker, output)?;
    let open = OpenSpeaker {
        _platform: platform,
    };
    Ok((open, Sound(sound)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn sound_ends_with_the_speaker() {
        for kind in [Speaker::Virtual("Underplay test"), Speaker::Existing] {
            let (open, sound) = speaker(kind).unwrap();
            drop(open);
            sound.for_each(drop);
        }
    }
}
