use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use super::driver::{failed, Event};
use super::existing_speaker::ExistingSpeaker;
use super::virtual_speaker::VirtualSpeaker;
use crate::speaker::{Pcm, Speaker};
use crate::{Error, Result};

pub(crate) struct OpenSpeaker {
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl OpenSpeaker {
    #[allow(clippy::disallowed_methods)]
    pub(crate) fn new(speaker: Speaker<'_>, output: Sender<Pcm>) -> Result<OpenSpeaker> {
        let stop = Arc::new(Event::new().map_err(failed)?);
        let (ready, started) = mpsc::channel();
        let stopped = stop.clone();
        let name = match speaker {
            Speaker::Virtual(name) => Some(name.to_owned()),
            Speaker::Existing => None,
        };
        let run = move || {
            let is_open = || drop(ready.send(Ok(())));
            let result = match name {
                Some(name) => VirtualSpeaker::new(&name).map(|speaker| {
                    is_open();
                    speaker.run(&output, &stopped)
                }),
                None => ExistingSpeaker::new().map_err(failed).map(|speaker| {
                    is_open();
                    speaker.run(&output, &stopped)
                }),
            };
            match result {
                Ok(Ok(())) => {}
                Ok(Err(e)) => warn!("speaker: {e}"),
                Err(e) => drop(ready.send(Err(e))),
            }
        };
        let thread = std::thread::Builder::new()
            .name("underplay-speaker".into())
            .spawn(run)
            .map_err(|e| Error::Failed(format!("cannot start a thread: {e}")))?;
        let open = OpenSpeaker {
            stop,
            thread: Some(thread),
        };
        let ended = |_| Err(Error::Failed("the speaker thread ended".into()));
        started.recv().unwrap_or_else(ended)?;
        Ok(open)
    }
}

impl Drop for OpenSpeaker {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
