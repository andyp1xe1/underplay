// Adapted from tvpipe (Apache-2.0), commit 22111c0: `airplay/session.rs`,
// `airplay/sink.rs`, `airplay/pair.rs`, `airplay/pairing.rs`, `airplay/legacy_pair.rs`.

pub(crate) mod connect;
mod control;
pub(crate) mod discovery;
pub(crate) mod front;
mod link;
pub(crate) mod media;
mod pairing;
pub(crate) mod setup;
#[cfg(test)]
mod tests;

use std::future::Future;
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tokio::runtime::Runtime;
use tokio::task::LocalSet;
use tokio::time::sleep;

use connect::{Connector, Prompt, Step};
use front::Front;
use media::Item;
use setup::Live;

use crate::airplay::bitrate::Bitrate;
use crate::error::{Error, Result};
use crate::session::{Event, StopReason, VideoFormat};
use crate::sound::SoundFormat;

const MIN_KBPS: u32 = 500;
const MAX_KBPS: u32 = 25_000;
const DEFAULT_FPS: u32 = 60;
const MAX_FPS: u32 = 60;
const KEYFRAME_EVERY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) feedback_every: Duration,
    pub(crate) feedback: Duration,
    pub(crate) write: Duration,
    pub(crate) reconnect_every: Duration,
    pub(crate) reconnect_for: Duration,
}

pub(crate) const LIMITS: Limits = Limits {
    feedback_every: Duration::from_secs(2),
    feedback: Duration::from_secs(5),
    write: Duration::from_secs(2),
    reconnect_every: Duration::from_secs(2),
    reconnect_for: Duration::from_secs(60),
};

#[allow(clippy::disallowed_methods)]
fn now() -> Instant {
    tokio::time::Instant::now().into_std()
}

fn runtime() -> std::io::Result<Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

pub(crate) fn block_on<F>(future: F) -> Result<F::Output>
where
    F: Future + Send,
    F::Output: Send,
{
    let runtime = runtime()?;
    let result = std::thread::scope(|s| s.spawn(|| runtime.block_on(future)).join());
    result.map_err(|_| Error::protocol("network thread panicked"))
}

pub(crate) struct Engine {
    pub(crate) connector: Connector,
    pub(crate) sound: Option<SoundFormat>,
    pub(crate) bitrate_kbps: u32,
    pub(crate) inbox: tokio::sync::mpsc::Receiver<Item>,
    pub(crate) front: Arc<Front>,
    pub(crate) limits: Limits,
}

impl Engine {
    #[allow(clippy::disallowed_methods)]
    pub(crate) fn start(self, steps: mpsc::Sender<Step>) -> Result<JoinHandle<()>> {
        let runtime = runtime()?;
        let thread = std::thread::Builder::new().name("cordless-send".into());
        Ok(thread.spawn(move || {
            LocalSet::new().block_on(&runtime, self.run(steps));
        })?)
    }

    async fn run(mut self, steps: mpsc::Sender<Step>) {
        let prompt = Prompt::new(steps);
        let mut live = match self.connector.connect(Some(&prompt)).await {
            Ok(live) => live,
            Err(e) => {
                let _ = prompt.steps.send(Step::Done(Err(e)));
                return;
            }
        };
        let format = video_format(&live, self.bitrate_kbps);
        let _ = prompt.steps.send(Step::Done(Ok(format)));
        drop(prompt);
        let front = self.front.clone();
        let mut bitrate = Bitrate::new(format.bitrate_kbps, now());
        let reason = loop {
            let result = tokio::select! {
                biased;
                () = front.stop.notified() => Ok(StopReason::Requested),
                r = live.serve(&mut self.inbox, &front, &mut bitrate, self.sound, &self.limits) => r,
            };
            let lost = result.as_ref().err().map(Error::to_string);
            if let Some(e) = &lost {
                warn!("connection lost: {e}");
                front.events.put(Event::Reconnecting);
            } else {
                front.end();
            }
            live.teardown().await;
            drop(live);
            if let Ok(reason) = result {
                break reason;
            }
            let reconnected = tokio::select! {
                biased;
                () = front.stop.notified() => Err(StopReason::Requested),
                r = self.reconnect() => r,
            };
            match reconnected {
                Ok(new) => live = new,
                Err(reason) => break reason,
            }
            media::drain(&mut self.inbox, &front);
        };
        front.end();
        front.events.put(Event::Stopped(reason));
    }

    async fn reconnect(&mut self) -> std::result::Result<Live, StopReason> {
        let give_up = now() + self.limits.reconnect_for;
        loop {
            let error = match self.connector.connect(None).await {
                Ok(live) => return Ok(live),
                Err(e) => e,
            };
            debug!("reconnecting: {error}");
            if now() + self.limits.reconnect_every >= give_up {
                return Err(StopReason::Lost(error.to_string()));
            }
            sleep(self.limits.reconnect_every).await;
        }
    }
}

fn video_format(live: &Live, bitrate_kbps: u32) -> VideoFormat {
    let screen = live.info.screen;
    info!("connected: {screen:?}, latency {:?}", live.latency);
    VideoFormat {
        width: screen.width,
        height: screen.height,
        max_fps: screen.max_fps.unwrap_or(DEFAULT_FPS).clamp(1, MAX_FPS),
        bitrate_kbps: bitrate_kbps.clamp(MIN_KBPS, MAX_KBPS),
        keyframe_every: KEYFRAME_EVERY,
    }
}
