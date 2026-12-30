use std::cell::RefCell;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use tokio::io::{split, AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::{mpsc, Notify};
use tokio::time::{interval, sleep, sleep_until, timeout, MissedTickBehavior};

use super::control::{request, Control};
use super::front::Front;
use super::network::Stream;
use super::now;
use super::setup::{Live, Shared, Sockets, Streams};
use crate::airplay::bitrate::Bitrate;
use crate::airplay::sending::{Datagram, Notice, Sending};
use crate::airplay::time::Timestamp;
use crate::airplay::video::AccessUnit;
use crate::error::{Error, ErrorKind, Result};
use crate::types::{Event, StopReason};

const FEEDBACK_EVERY: Duration = Duration::from_secs(2);
const FEEDBACK_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

// A receiver that closes the connection also makes writes fail. The read side reports
// which of the two happened.
const CLOSE_GRACE: Duration = Duration::from_millis(250);

pub(crate) type Picture = (AccessUnit, Instant);
pub(crate) type Pcm = (Vec<[i16; 2]>, Instant);

enum Item {
    Video(Picture),
    Sound(Pcm),
}

pub(crate) struct Inbox {
    pub(crate) video: mpsc::Receiver<Picture>,
    pub(crate) sound: mpsc::Receiver<Pcm>,
}

impl Inbox {
    async fn next(&mut self) -> Option<Item> {
        tokio::select! {
            biased;
            Some(pcm) = self.sound.recv() => Some(Item::Sound(pcm)),
            Some(picture) = self.video.recv() => Some(Item::Video(picture)),
            else => None,
        }
    }

    pub(crate) fn close(&mut self) {
        self.video.close();
        self.sound.close();
    }

    pub(crate) fn drain(&mut self) {
        while self.video.try_recv().is_ok() {}
        while self.sound.try_recv().is_ok() {}
    }
}

struct Output<'a> {
    sending: RefCell<Sending<'a>>,
    packets: Notify,
    datagrams: Notify,
    front: &'a Front,
}

impl<'a> Output<'a> {
    fn update<T>(&self, change: impl FnOnce(&mut Sending<'a>) -> T) -> T {
        let mut sending = self.sending.borrow_mut();
        let result = change(&mut sending);
        while let Some(notice) = sending.next_notice() {
            match notice {
                Notice::Live => self.front.put(Event::Live),
                Notice::NeedsKeyframe => self.front.require_keyframe(),
                Notice::Bitrate(kbps) => {
                    info!("bitrate {kbps} kbit/s");
                    self.front.put(Event::Bitrate { kbps });
                }
            }
        }
        result
    }
}

async fn wait(changed: &Notify, deadline: Option<Instant>) {
    match deadline {
        None => changed.notified().await,
        Some(at) => tokio::select! {
            biased;
            () = changed.notified() => {}
            () = sleep_until(at.into()) => {}
        },
    }
}

async fn take_input(
    output: &Output<'_>,
    first: Picture,
    inbox: &mut Inbox,
    shared: &Shared,
) -> StopReason {
    let mut next = Some(Item::Video(first));
    loop {
        if let Some(item) = next.take() {
            let (timeline, now) = (shared.timeline.get(), now());
            output.update(|s| match item {
                Item::Video((unit, time)) => s.video(unit, time, &timeline, now),
                Item::Sound((pcm, time)) => s.sound(&pcm, time, &timeline, now),
            });
            output.packets.notify_one();
            output.datagrams.notify_one();
        }
        let measure = output.update(|s| s.measure_deadline());
        tokio::select! {
            biased;
            () = sleep_until(measure.into()) => output.update(|s| s.measure(now())),
            () = shared.keyframe_requested.notified() => output.front.require_keyframe(),
            item = inbox.next() => match item {
                None => return StopReason::Requested,
                item => next = item,
            },
        }
    }
}

async fn write_packets(output: &Output<'_>, mut stream: WriteHalf<Box<dyn Stream>>) -> Error {
    loop {
        let Some(packet) = output.update(|s| s.next_packet(now())) else {
            let deadline = output.update(|s| s.packet_deadline());
            wait(&output.packets, deadline).await;
            continue;
        };
        let error = match timeout(WRITE_TIMEOUT, stream.write_all(&packet)).await {
            Ok(Ok(())) => {
                output.update(|s| s.packet_written(now()));
                continue;
            }
            Ok(Err(e)) => e.into(),
            Err(_) => Error::new(ErrorKind::Unreachable, "the receiver stopped reading video"),
        };
        sleep(CLOSE_GRACE).await;
        return error;
    }
}

async fn write_datagrams(
    output: &Output<'_>,
    sockets: &Sockets,
    addresses: Option<(SocketAddr, SocketAddr)>,
) -> Result<StopReason> {
    let Some((data, control)) = addresses else {
        return std::future::pending().await;
    };
    loop {
        let sent = match output.update(|s| s.next_datagram(now())) {
            Some(Datagram::Audio(packet)) => sockets.data.send(&packet, data).await,
            Some(Datagram::Sync(packet)) => sockets.control.send(&packet, control).await,
            None => {
                let deadline = output.update(|s| s.datagram_deadline());
                wait(&output.datagrams, deadline).await;
                continue;
            }
        };
        if let Err(e) = sent {
            debug!("audio: {e}");
        }
    }
}

async fn retransmit(
    output: &Output<'_>,
    sockets: &Sockets,
    peer: SocketAddr,
) -> Result<StopReason> {
    let mut buffer = [0; 2048];
    loop {
        let Ok((len, from)) = sockets.control.receive(&mut buffer).await else {
            continue;
        };
        if from.ip() != peer.ip() {
            continue;
        }
        for packet in output.update(|s| s.retransmit(&buffer[..len])) {
            let _ = sockets.control.send(&packet, from).await;
        }
    }
}

async fn watch(mut stream: ReadHalf<Box<dyn Stream>>) -> Result<StopReason> {
    let mut buffer = [0; 1024];
    loop {
        match stream.read(&mut buffer).await {
            Ok(0) => return Ok(StopReason::EndedByReceiver),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {
                return Ok(StopReason::EndedByReceiver)
            }
            Ok(_) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

async fn feedback(control: &mut Control, shared: &Shared) -> Error {
    let mut timer = interval(FEEDBACK_EVERY);
    timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        timer.tick().await;
        let request = request("POST", "/feedback");
        let response = match control.send(request, FEEDBACK_TIMEOUT).await {
            Ok(response) => response,
            Err(e) => return e,
        };
        let mut timeline = shared.timeline.get();
        if let Some(time) = Timestamp::from_headers(&response.headers) {
            if timeline.is_ptp() {
                timeline.advance_to(now(), time);
                shared.timeline.set(timeline);
            }
        }
    }
}

impl Live {
    pub(crate) async fn serve(
        &mut self,
        inbox: &mut Inbox,
        front: &Front,
        bitrate: &mut Bitrate,
    ) -> Result<StopReason> {
        let first = loop {
            match inbox.next().await {
                None => return Ok(StopReason::Requested),
                Some(Item::Sound(_)) => {}
                Some(Item::Video(picture)) if picture.0.keyframe => break picture,
                Some(Item::Video(_)) => front.require_keyframe(),
            }
        };
        let Streams {
            video,
            connection,
            audio,
        } = self.start_streams().await?;
        let (read, write) = split(connection.stream);
        let (audio, ports) = audio.unzip();
        let address = |port| SocketAddr::new(self.peer.ip(), port);
        let addresses = ports.map(|p| (address(p.rtp), address(p.rtcp)));
        let output = Output {
            sending: RefCell::new(Sending::new(video, audio, self.latency, bitrate, now())),
            packets: Notify::new(),
            datagrams: Notify::new(),
            front,
        };
        tokio::select! {
            biased;
            result = watch(read) => result,
            reason = take_input(&output, first, inbox, &self.shared) => Ok(reason),
            error = write_packets(&output, write) => Err(error),
            result = write_datagrams(&output, &self.sockets, addresses) => result,
            error = feedback(&mut self.control, &self.shared) => Err(error),
            result = retransmit(&output, &self.sockets, self.peer) => result,
        }
    }
}
