// Adapted from tvpipe (Apache-2.0), commit 22111c0: `airplay/session.rs`,
// `airplay/sink.rs`, `airplay/pair.rs`, `airplay/pairing.rs`, `airplay/legacy_pair.rs`.

pub(crate) mod connect;
mod control;
pub(crate) mod discovery;
pub(crate) mod front;
pub(crate) mod link;
pub(crate) mod media;
pub(crate) mod network;
mod pairing;
pub(crate) mod setup;
pub(crate) mod target;
#[cfg(test)]
mod tests;

use std::future::Future;
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tokio::runtime::Runtime;
use tokio::task::LocalSet;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

use connect::{Connector, Progress, Prompt};
use front::Front;
use media::Inbox;
use network::{Network, SystemNetwork};
use setup::Live;

use crate::airplay::bitrate::Bitrate;
use crate::airplay::discovery::Advertisement;
use crate::error::{Error, ErrorKind, Result};
use crate::types::{Event, StopReason, VideoFormat};

pub(crate) const BITRATES_KBPS: RangeInclusive<u32> = 500..=25_000;
const MAX_SIZE: (u32, u32) = (1920, 1080);
const DEFAULT_FPS: u32 = 60;
const MAX_FPS: u32 = 60;
const KEYFRAME_EVERY: Duration = Duration::from_millis(500);

const RECONNECT_EVERY: Duration = Duration::from_secs(2);

#[allow(clippy::disallowed_methods)]
fn now() -> Instant {
    tokio::time::Instant::now().into_std()
}

pub(crate) fn runtime() -> std::io::Result<Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

pub(crate) async fn cancellable<T>(
    cancel: &CancellationToken,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    let cancelled = || Error::new(ErrorKind::Cancelled, "cancelled");
    let result = cancel.run_until_cancelled(work).await;
    result.ok_or_else(cancelled)?
}

pub(crate) fn block_on<T: Send, F: Future<Output = T>>(
    start: impl FnOnce() -> F + Send,
) -> Result<T> {
    let runtime = runtime()?;
    let result = std::thread::scope(|s| s.spawn(|| runtime.block_on(start())).join());
    result.map_err(|_| Error::protocol("network thread panicked"))
}

#[allow(clippy::disallowed_methods)]
pub(crate) fn watch(
    cancel: CancellationToken,
    changed: impl FnMut(Vec<Advertisement>) + Send + 'static,
) -> Result<JoinHandle<()>> {
    let runtime = runtime()?;
    let thread = std::thread::Builder::new().name("underplay-watch".into());
    Ok(thread.spawn(move || {
        runtime.block_on(cancel.run_until_cancelled(discovery::watch(changed)));
    })?)
}

pub(crate) struct Engine {
    pub(crate) connector: Connector,
    pub(crate) bitrate_kbps: u32,
    pub(crate) reconnect_for: Duration,
    pub(crate) inbox: Inbox,
    pub(crate) front: Front,
}

impl Engine {
    #[allow(clippy::disallowed_methods)]
    pub(crate) fn start(self, steps: mpsc::Sender<Progress>) -> Result<JoinHandle<()>> {
        let runtime = runtime()?;
        let thread = std::thread::Builder::new().name("underplay-send".into());
        Ok(thread.spawn(move || {
            let network = Rc::new(SystemNetwork);
            LocalSet::new().block_on(&runtime, self.run(network, steps));
        })?)
    }

    async fn run(mut self, network: Rc<dyn Network>, steps: mpsc::Sender<Progress>) {
        let prompt = Prompt::new(steps);
        let connecting = self.connector.connect(&network, Some(&prompt));
        let mut live = match cancellable(&self.front.cancel, connecting).await {
            Ok(live) => live,
            Err(e) => {
                let _ = prompt.steps.send(Progress::Done(Err(e)));
                return;
            }
        };
        let format = video_format(&live, self.bitrate_kbps);
        let _ = prompt.steps.send(Progress::Done(Ok(format)));
        drop(prompt);
        let front = &self.front;
        let mut bitrate = Bitrate::new(format.bitrate_kbps, now());
        let reason = loop {
            let result = tokio::select! {
                biased;
                () = front.cancel.cancelled() => Ok(StopReason::Requested),
                r = live.serve(&mut self.inbox, front, &mut bitrate) => r,
            };
            let ended = match result {
                Ok(reason) => Some(reason),
                Err(e) => {
                    warn!("connection lost: {e}");
                    let give_up = self.reconnect_for.is_zero();
                    give_up.then(|| StopReason::Lost(e.to_string()))
                }
            };
            match &ended {
                Some(_) => self.inbox.close(),
                None => front.put(Event::Reconnecting),
            }
            live.teardown().await;
            drop(live);
            if let Some(reason) = ended {
                break reason;
            }
            let reconnected = tokio::select! {
                biased;
                () = front.cancel.cancelled() => Err(StopReason::Requested),
                r = reconnect(&mut self.connector, &network, self.reconnect_for) => r,
            };
            match reconnected {
                Ok(new) => live = new,
                Err(reason) => break reason,
            }
            self.inbox.drain();
            front.restart();
        };
        self.inbox.close();
        front.put(Event::Stopped(reason));
    }
}

async fn reconnect(
    connector: &mut Connector,
    network: &Rc<dyn Network>,
    limit: Duration,
) -> std::result::Result<Live, StopReason> {
    let give_up = now() + limit;
    loop {
        let error = match connector.connect(network, None).await {
            Ok(live) => return Ok(live),
            Err(e) => e,
        };
        debug!("reconnecting: {error}");
        if now() + RECONNECT_EVERY >= give_up {
            return Err(StopReason::Lost(error.to_string()));
        }
        sleep(RECONNECT_EVERY).await;
    }
}

fn video_format(live: &Live, bitrate_kbps: u32) -> VideoFormat {
    let screen = live.info.screen;
    info!("connected: {screen:?}, latency {:?}", live.latency);
    let (width, height) = within((screen.width, screen.height), MAX_SIZE);
    VideoFormat {
        width,
        height,
        max_fps: screen.max_fps.unwrap_or(DEFAULT_FPS).clamp(1, MAX_FPS),
        bitrate_kbps,
        keyframe_every: KEYFRAME_EVERY,
    }
}

fn within((width, height): (u32, u32), most: (u32, u32)) -> (u32, u32) {
    let (width, height) = (width.max(1), height.max(1));
    let across = f64::from(most.0) / f64::from(width);
    let down = f64::from(most.1) / f64::from(height);
    let scale = across.min(down).min(1.0);
    let even = |side: u32| ((f64::from(side) * scale / 2.0).round() as u32).max(1) * 2;
    (even(width), even(height))
}
