use std::sync::mpsc;
use std::time::Instant;

use crate::{platform, Result};

pub(crate) type Pcm = (Vec<[i16; 2]>, Instant);

/// Virtual speaker. Dropping it removes the speaker from the system.
pub struct Speaker {
    _platform: platform::Speaker,
}

/// Sound played on a [`Speaker`]: samples at [`SAMPLE_RATE`](crate::SAMPLE_RATE), each a left and
/// a right value, with the time of the first one.
///
/// Waits for the next sound; nothing arrives while nothing is played. Ends when the speaker is
/// dropped or the system removes it.
pub struct Sound(mpsc::Receiver<Pcm>);

impl Iterator for Sound {
    type Item = Pcm;

    fn next(&mut self) -> Option<Pcm> {
        self.0.recv().ok()
    }
}

/// Adds a speaker to the system. `name` is shown to the user.
///
/// The system applies the volume of the speaker to the sound, and remembers it by `name`.
///
/// Windows selects the new speaker by itself. On Linux, the user or the application selects it.
///
/// # Errors
///
/// [`Error::Unavailable`](crate::Error::Unavailable) if PipeWire does not run or the Windows
/// driver is not installed.
pub fn speaker(name: &str) -> Result<(Speaker, Sound)> {
    let (output, sound) = mpsc::channel();
    let platform = platform::Speaker::new(name, output)?;
    Ok((
        Speaker {
            _platform: platform,
        },
        Sound(sound),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn sound_ends_with_the_speaker() {
        let (speaker, mut sound) = speaker("Cordless test").unwrap();
        drop(speaker);
        assert_eq!(sound.next(), None);
    }
}
