use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{mpsc, Notify};
use tokio::time::{interval, sleep, sleep_until, timeout, MissedTickBehavior};

use super::control::{request, Control};
use super::front::Front;
use super::setup::{Live, Shared, Sockets, Streams};
use super::{now, Limits};
use crate::airplay::bitrate::{Backlog, Bitrate};
use crate::airplay::stream::{samples_to_duration, AudioStream, Schedule, VideoStream};
use crate::airplay::time::Timestamp;
use crate::airplay::video::{heartbeat, AccessUnit};
use crate::error::{Error, ErrorKind, Result};
use crate::session::{Event, Request, StopReason};
use crate::sound::{Converter, SoundFormat};

const HEARTBEAT_EVERY: Duration = Duration::from_secs(1);
const MEASURE_EVERY: Duration = Duration::from_millis(100);
const MIN_BACKLOG_LIMIT: Duration = Duration::from_millis(100);

// A receiver that closes the connection also makes writes fail. The read side reports
// which of the two happened.
const CLOSE_GRACE: Duration = Duration::from_millis(250);

const MAX_QUEUED: usize = 32;
const MAX_QUEUED_BYTES: usize = 8 << 20;

const BURST: u32 = 12;
const BURST_EVERY: Duration = Duration::from_millis(5);

pub(crate) enum Item {
    Video(AccessUnit, Duration),
    Sound(Vec<i16>, Duration),
}

#[derive(Default)]
struct Queue {
    packets: RefCell<VecDeque<(Vec<u8>, Instant)>>,
    bytes: Cell<usize>,
    writing: Cell<Option<Instant>>,
    dropped: Cell<u64>,
    added: Notify,
}

impl Queue {
    fn has_room(&self, bytes: usize) -> bool {
        self.packets.borrow().len() < MAX_QUEUED && self.bytes.get() + bytes <= MAX_QUEUED_BYTES
    }

    fn push(&self, packet: Vec<u8>, now: Instant) {
        self.bytes.set(self.bytes.get() + packet.len());
        self.packets.borrow_mut().push_back((packet, now));
        self.added.notify_one();
    }

    fn pop(&self) -> Option<Vec<u8>> {
        let (packet, at) = self.packets.borrow_mut().pop_front()?;
        self.bytes.set(self.bytes.get() - packet.len());
        self.writing.set(Some(at));
        Some(packet)
    }

    fn delay(&self, now: Instant) -> Duration {
        let first = self.packets.borrow().front().map(|(_, at)| *at);
        let oldest = self.writing.get().or(first);
        oldest.map_or(Duration::ZERO, |at| now - at)
    }
}

struct Pace {
    start: Instant,
    sent: u32,
}

impl Pace {
    async fn packet(&mut self) {
        if now() - self.start >= BURST_EVERY {
            (self.start, self.sent) = (now(), 0);
        } else if self.sent >= BURST {
            sleep_until((self.start + BURST_EVERY).into()).await;
            (self.start, self.sent) = (now(), 0);
        }
        self.sent += 1;
    }
}

struct Sender<'a> {
    queue: &'a Queue,
    video: VideoStream,
    schedule: Schedule,
    audio: Option<(&'a RefCell<AudioStream>, SocketAddr, Converter)>,
    pace: Pace,
    live: &'a Cell<bool>,
    shared: &'a Shared,
    sockets: &'a Sockets,
    front: &'a Front,
}

impl Sender<'_> {
    fn send_video(&mut self, unit: AccessUnit, time: Duration) {
        let now = now();
        let captured = self.schedule.captured(time, now);
        if !self.queue.has_room(unit.payload.len()) {
            self.queue.dropped.set(self.queue.dropped.get() + 1);
            self.video.skip_to_keyframe();
            return self.front.require_keyframe();
        }
        let timeline = self.shared.timeline.get();
        match self.video.packets(unit, captured, &timeline) {
            Some(packets) => packets.into_iter().for_each(|p| self.queue.push(p, now)),
            None => self.front.require_keyframe(),
        }
    }

    async fn send_sound(&mut self, pcm: &[i16], time: Duration) {
        let Some((stream, control, converter)) = self.audio.as_mut().filter(|_| self.live.get())
        else {
            return;
        };
        for frame in converter.push(pcm, time) {
            let now = now();
            let captured = self.schedule.captured(samples_to_duration(frame.pts), now);
            let timeline = self.shared.timeline.get();
            let packets =
                stream
                    .borrow_mut()
                    .packets(frame.pts, &frame.data, captured, now, &timeline);
            let packets = packets.unwrap_or_default();
            if let Some(sync) = packets.sync {
                let _ = self.sockets.control.send_to(&sync, *control).await;
            }
            for packet in packets.data {
                self.pace.packet().await;
                let _ = self.sockets.data.send(&packet).await;
            }
        }
    }
}

async fn send(
    mut sender: Sender<'_>,
    first: (AccessUnit, Duration),
    inbox: &mut mpsc::Receiver<Item>,
    bitrate: &mut Bitrate,
    limit: Duration,
) -> StopReason {
    sender.send_video(first.0, first.1);
    let mut measure = interval(MEASURE_EVERY);
    bitrate.reset_counters(now());
    loop {
        tokio::select! {
            biased;
            _ = measure.tick() => {
                let backlog = Backlog {
                    delay: sender.queue.delay(now()),
                    limit,
                    dropped: sender.queue.dropped.get(),
                };
                if let Some(kbps) = bitrate.update(now(), backlog) {
                    info!("bitrate {kbps} kbit/s");
                    sender.front.requests.put(Request::Bitrate { kbps });
                }
            }
            () = sender.shared.keyframe_requested.notified() => sender.front.require_keyframe(),
            item = inbox.recv() => match item {
                None => return StopReason::Requested,
                Some(Item::Video(unit, time)) => sender.send_video(unit, time),
                Some(Item::Sound(pcm, time)) => sender.send_sound(&pcm, time).await,
            },
        }
    }
}

async fn write(
    mut data: OwnedWriteHalf,
    queue: &Queue,
    live: &Cell<bool>,
    front: &Front,
    limits: &Limits,
) -> Error {
    let mut next_heartbeat = None;
    loop {
        let packet = match (queue.pop(), next_heartbeat) {
            (Some(packet), _) => packet,
            (None, None) => {
                queue.added.notified().await;
                continue;
            }
            (None, Some(at)) => tokio::select! {
                () = queue.added.notified() => continue,
                () = sleep_until(at) => heartbeat().to_vec(),
            },
        };
        let written = timeout(limits.write, data.write_all(&packet)).await;
        queue.writing.set(None);
        let error = match written {
            Ok(Ok(())) => {
                if !live.replace(true) {
                    front.events.put(Event::Live);
                }
                next_heartbeat = Some(tokio::time::Instant::from_std(now() + HEARTBEAT_EVERY));
                continue;
            }
            Ok(Err(e)) => e.into(),
            Err(_) => Error::new(ErrorKind::Unreachable, "the receiver stopped reading video"),
        };
        sleep(CLOSE_GRACE).await;
        return error;
    }
}

async fn watch(mut data: OwnedReadHalf) -> Result<StopReason> {
    let mut buffer = [0; 1024];
    loop {
        match data.read(&mut buffer).await {
            Ok(0) => return Ok(StopReason::EndedByReceiver),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {
                return Ok(StopReason::EndedByReceiver)
            }
            Ok(_) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

async fn feedback(control: &mut Control, shared: &Shared, limits: &Limits) -> Error {
    let mut timer = interval(limits.feedback_every);
    timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        timer.tick().await;
        let response = match control
            .send(request("POST", "/feedback"), limits.feedback)
            .await
        {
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

async fn retransmit(
    sockets: &Sockets,
    audio: Option<&RefCell<AudioStream>>,
    peer: SocketAddr,
) -> Result<StopReason> {
    let Some(audio) = audio else {
        return std::future::pending().await;
    };
    let mut buffer = [0; 2048];
    loop {
        let Ok((len, from)) = sockets.control.recv_from(&mut buffer).await else {
            continue;
        };
        if from.ip() != peer.ip() {
            continue;
        }
        let packets = audio.borrow().retransmit(&buffer[..len]);
        for packet in packets {
            let _ = sockets.control.send_to(&packet, from).await;
        }
    }
}

impl Live {
    pub(crate) async fn serve(
        &mut self,
        inbox: &mut mpsc::Receiver<Item>,
        front: &Front,
        bitrate: &mut Bitrate,
        sound: Option<SoundFormat>,
        limits: &Limits,
    ) -> Result<StopReason> {
        let first = loop {
            match inbox.recv().await {
                None => return Ok(StopReason::Requested),
                Some(Item::Sound(..)) => {}
                Some(Item::Video(unit, time)) if unit.keyframe => break (unit, time),
                Some(Item::Video(..)) => front.require_keyframe(),
            }
        };
        let Streams { video, data, audio } = self.start_streams().await?;
        let (read, write_half) = data.into_split();
        let (queue, live) = (Queue::default(), Cell::new(false));
        let (stream, control) = match audio {
            Some((stream, ports)) => {
                let addr = SocketAddr::new(self.peer.ip(), ports.rtcp);
                (Some(RefCell::new(stream)), Some(addr))
            }
            None => (None, None),
        };
        let audio = stream.as_ref().zip(control).zip(sound);
        let sender = Sender {
            queue: &queue,
            video,
            schedule: Schedule::default(),
            audio: audio.map(|((s, to), format)| (s, to, Converter::new(format))),
            pace: Pace {
                start: now(),
                sent: 0,
            },
            live: &live,
            shared: &self.shared,
            sockets: &self.sockets,
            front,
        };
        let limit = Duration::from_millis(self.latency.video_ms.into()).max(MIN_BACKLOG_LIMIT);
        tokio::select! {
            result = watch(read) => result,
            reason = send(sender, first, inbox, bitrate, limit) => Ok(reason),
            error = write(write_half, &queue, &live, front, limits) => Err(error),
            error = feedback(&mut self.control, &self.shared, limits) => Err(error),
            result = retransmit(&self.sockets, stream.as_ref(), self.peer) => result,
        }
    }
}

pub(crate) fn drain(inbox: &mut mpsc::Receiver<Item>, front: &Front) {
    while inbox.try_recv().is_ok() {}
    front.restart();
}
