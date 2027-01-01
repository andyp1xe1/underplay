use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::Instant;

use underplay_encode::{Encoder, Format, Frame, Gpu, GpuPicture};

use crate::{Error, Result};

/// Pictures and sound of the application, for [`Source::App`](crate::Source::App). Made by
/// [`from_app`].
pub struct App {
    video: Arc<Mutex<VideoOutlet>>,
    sound: Arc<Mutex<SoundOutlet>>,
}

pub(crate) type Pcm = (Vec<[i16; 2]>, Instant);

pub(crate) enum Heard {
    Speaker(Pcm),
    App(Pcm),
}

enum VideoOutlet {
    Waiting(Picture),
    Connected(Encoder),
    Ended,
}

enum SoundOutlet {
    Waiting,
    Connected(mpsc::Sender<Heard>),
    Ended,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

struct Picture {
    data: Vec<u8>,
    width: u32,
    height: u32,
    stride: usize,
    format: Format,
}

impl Picture {
    fn copy(frame: &Frame<'_>) -> Picture {
        Picture {
            data: frame.data.to_vec(),
            width: frame.width,
            height: frame.height,
            stride: frame.stride,
            format: frame.format,
        }
    }

    fn frame(&self) -> Frame<'_> {
        let mut frame = Frame::new(&self.data, self.width, self.height, self.format);
        frame.stride = self.stride;
        frame
    }
}

impl App {
    pub(crate) fn connect(
        &self,
        mut encoder: Encoder,
        sound: mpsc::Sender<Heard>,
        now: Instant,
    ) -> Result<()> {
        let mut video = lock(&self.video);
        if let VideoOutlet::Waiting(picture) = &*video {
            encoder.push(&picture.frame(), now)?;
        }
        *video = VideoOutlet::Connected(encoder);
        drop(video);
        *lock(&self.sound) = SoundOutlet::Connected(sound);
        Ok(())
    }

    pub(crate) fn disconnect(&self) -> Option<Encoder> {
        *lock(&self.sound) = SoundOutlet::Ended;
        match std::mem::replace(&mut *lock(&self.video), VideoOutlet::Ended) {
            VideoOutlet::Connected(encoder) => Some(encoder),
            _ => None,
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// Takes the pictures of an application. Made by [`from_app`].
pub struct AppVideo(Arc<Mutex<VideoOutlet>>);

impl AppVideo {
    /// Shows a picture that was made at `time`. It stays until the next one.
    ///
    /// Before the receiver is connected, only the newest picture is kept.
    ///
    /// # Errors
    ///
    /// [`Error::NotShown`] if something else is shown now, or the show has ended.
    pub fn push(&mut self, frame: &Frame<'_>, time: Instant) -> Result<()> {
        match &mut *lock(&self.0) {
            VideoOutlet::Waiting(picture) => *picture = Picture::copy(frame),
            VideoOutlet::Connected(encoder) => encoder.push(frame, time)?,
            VideoOutlet::Ended => return Err(Error::NotShown),
        }
        Ok(())
    }

    /// Shows a picture in graphics memory without copying it.
    ///
    /// # Errors
    ///
    /// Like [`AppVideo::push`], and if the picture was not made for [`AppVideo::gpu`].
    pub fn push_gpu(&mut self, picture: GpuPicture) -> Result<()> {
        match &mut *lock(&self.0) {
            VideoOutlet::Connected(encoder) => Ok(encoder.push_gpu(picture)?),
            _ => Err(Error::NotShown),
        }
    }

    /// Returns what pictures for [`AppVideo::push_gpu`] must be made for.
    ///
    /// # Errors
    ///
    /// [`Error::NotShown`] until the receiver is connected.
    pub fn gpu(&self) -> Result<Gpu> {
        match &*lock(&self.0) {
            VideoOutlet::Connected(encoder) => Ok(encoder.gpu()?),
            _ => Err(Error::NotShown),
        }
    }
}

/// Takes the sound of an application. Made by [`from_app`].
pub struct AppSound(Arc<Mutex<SoundOutlet>>);

impl AppSound {
    /// Plays 44.1 kHz sound, each sample a left and a right value, that was made at `time`.
    ///
    /// While it is used, sound that is played on the receiver's virtual speaker is not heard. Sound is
    /// dropped until the receiver is connected.
    ///
    /// # Errors
    ///
    /// [`Error::NotShown`] if something else is shown now, or the show has ended.
    pub fn push(&mut self, samples: &[[i16; 2]], time: Instant) -> Result<()> {
        match &*lock(&self.0) {
            SoundOutlet::Waiting => Ok(()),
            SoundOutlet::Connected(sound) => {
                let sent = sound.send(Heard::App((samples.to_vec(), time)));
                sent.map_err(|_| Error::NotShown)
            }
            SoundOutlet::Ended => Err(Error::NotShown),
        }
    }
}

/// Makes a source of the application's own pictures and sound.
///
/// `first` is shown until [`AppVideo::push`] is used. [`AppSound`] can be dropped if the application
/// has no sound.
pub fn from_app(first: &Frame<'_>) -> (App, AppVideo, AppSound) {
    let video = Arc::new(Mutex::new(VideoOutlet::Waiting(Picture::copy(first))));
    let sound = Arc::new(Mutex::new(SoundOutlet::Waiting));
    let app = App {
        video: video.clone(),
        sound: sound.clone(),
    };
    (app, AppVideo(video), AppSound(sound))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_picture_until_it_is_connected() {
        let data = [7; 16 * 16 * 4];
        let frame = Frame::new(&data[..], 16, 16, Format::Bgra);
        let (app, mut video, mut sound) = from_app(&frame);
        let newer = [9; 16 * 16 * 4];
        let now = Instant::now();
        let pushed = video.push(&Frame::new(&newer, 16, 16, Format::Bgra), now);
        assert_eq!(pushed, Ok(()));
        assert!(matches!(
            &*lock(&video.0),
            VideoOutlet::Waiting(p) if p.data == newer
        ));
        assert!(matches!(video.gpu(), Err(Error::NotShown)));
        assert_eq!(sound.push(&[[0; 2]; 10], now), Ok(()));
        drop(app);
        assert_eq!(video.push(&frame, now), Err(Error::NotShown));
        assert_eq!(sound.push(&[[0; 2]; 10], now), Err(Error::NotShown));
    }
}
