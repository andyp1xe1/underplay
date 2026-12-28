use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::connect::{Connector, Retry};
use super::{Engine, Limits};
use crate::airplay::audio::alac_frame;
use crate::airplay::quirks::Latency;
use crate::connect::{run, Code, Prompts};
use crate::error::{ErrorKind, Result};
use crate::receiver::Target;
use crate::session::{Event, Request, Sent, Session, StopReason};
use crate::sound::SoundFormat;
use crate::system::random::Seeded;
use crate::testing::h264::{frame, keyframe};
use crate::testing::pairing::Config;
use crate::testing::receiver::{Behaviour, FakeReceiver, VideoPacket, CLOCK_ID};
use crate::tvpipe::airplay::discovery::AirPlayTxt;
use crate::tvpipe::net::device::{AirPlayEndpoint, Device, Endpoint};
use crate::tvpipe::storage::Storage;
use crate::wire::h264::{nal_units, with_lengths};
use crate::wire::plist::Plist;

const FRAME: Duration = Duration::from_millis(33);
const SOUND: SoundFormat = SoundFormat {
    sample_rate: 44_100,
    channels: 2,
};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[derive(Default)]
struct Person {
    seen: Vec<String>,
    answer: Option<&'static str>,
}

impl Prompts for Person {
    fn awaiting_approval(&mut self) {
        self.seen.push("approval".into());
    }

    fn enter_code(&mut self, code: Code) -> Option<String> {
        self.seen.push(format!("{code:?}"));
        self.answer.map(str::to_owned)
    }
}

struct Setup {
    target: Target,
    storage: Storage,
    sound: Option<SoundFormat>,
    retry: Retry,
}

impl Setup {
    fn new(addr: SocketAddr) -> Setup {
        Setup {
            target: Target { addr, device: None },
            storage: Storage::memory(),
            sound: Some(SOUND),
            retry: Retry {
                pauses: [ms(50), ms(300), ms(1000)],
                timeout: ms(400),
            },
        }
    }

    fn advertise(&mut self, txt: AirPlayTxt) {
        let endpoint = Endpoint {
            instance: "Fake TV".into(),
            host: String::new(),
            port: self.target.addr.port(),
            addrs: vec![self.target.addr.ip()],
        };
        self.target.device = Some(Device {
            name: "Fake TV".into(),
            airplay: Some(AirPlayEndpoint { endpoint, txt }),
            raop: None,
            cast: None,
        });
    }

    fn connect(&self, person: &mut Person) -> Result<Session> {
        let (queue, inbox) = tokio::sync::mpsc::channel(64);
        let engine = Engine {
            connector: Connector {
                target: self.target.clone(),
                name: "Cordless".into(),
                sound: self.sound.is_some(),
                storage: self.storage.clone(),
                random: Box::new(Seeded(1)),
                retry: self.retry,
            },
            sound: self.sound,
            bitrate_kbps: 6000,
            inbox,
            front: Arc::default(),
            limits: Limits {
                feedback_every: ms(300),
                feedback: ms(700),
                write: ms(1500),
                reconnect_every: ms(300),
                reconnect_for: ms(1500),
            },
        };
        run(engine, queue, person)
    }
}

fn fake(change: impl FnOnce(&mut Behaviour)) -> FakeReceiver {
    let mut behaviour = Behaviour {
        nack_after: None,
        ..Behaviour::default()
    };
    change(&mut behaviour);
    FakeReceiver::start(behaviour)
}

fn connect(fake: &FakeReceiver) -> Result<Session> {
    Setup::new(fake.addr).connect(&mut Person::default())
}

fn pcm(n: u64) -> Vec<i16> {
    (0..704)
        .map(|s: i16| s.wrapping_mul(n as i16 + 1))
        .collect()
}

fn alac(n: u64) -> Vec<u8> {
    let bytes: Vec<u8> = pcm(n).iter().flat_map(|s| s.to_le_bytes()).collect();
    alac_frame(&bytes)
}

fn stream(session: &Session, frames: std::ops::Range<u64>) {
    let start = Instant::now();
    let first = frames.start;
    let mut sound = first * 33 * 441 / 3520;
    for n in frames {
        let due = start + FRAME * (n - first) as u32;
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let time = FRAME * n as u32;
        let picture = if n % 15 == 0 {
            keyframe()
        } else {
            frame(n as u8)
        };
        let _ = session.send_h264(&picture, time);
        while Duration::from_nanos(sound * 352 * 1_000_000_000 / 44_100) <= time {
            let time = Duration::from_nanos(sound * 352 * 1_000_000_000 / 44_100);
            let _ = session.send_sound(&pcm(sound), time);
            sound += 1;
        }
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(ms(5));
    }
}

fn event(session: &Session) -> Option<Event> {
    session.next_event(Duration::from_secs(10))
}

fn pictures(fake: &FakeReceiver) -> usize {
    fake.rec().video.iter().filter(|p| p.kind == 0).count()
}

fn timing(fake: &FakeReceiver) -> Vec<String> {
    fake.rec()
        .setup_bodies
        .iter()
        .filter_map(|b| b.get("timingProtocol")?.as_str().map(str::to_owned))
        .collect()
}

fn count(fake: &FakeReceiver, request: &str) -> usize {
    let rec = fake.rec();
    rec.requests
        .iter()
        .filter(|r| r.starts_with(request))
        .count()
}

#[test]
fn streams_video_and_sound() {
    let fake = fake(|b| b.nack_after = Some(5));
    let session = connect(&fake).unwrap();
    let format = session.video_format();
    assert_eq!(
        (format.width, format.height, format.max_fps),
        (1280, 720, 60)
    );
    stream(&session, 0..40);
    wait_for("all frames", || {
        pictures(&fake) == 40 && !fake.rec().retransmits.is_empty()
    });
    assert_eq!(event(&session), Some(Event::Live));
    session.stop();
    session.stop();
    assert_eq!(event(&session), Some(Event::Stopped(StopReason::Requested)));

    let r = fake.rec();
    let names = |r: &String| r.split("rtsp://").next().unwrap().trim().to_owned();
    let requests: Vec<String> = r.requests.iter().map(names).collect();
    let setup = ["POST /pair-setup", "POST /pair-setup", "GET /info", "SETUP"];
    let start = ["GET /info", "RECORD", "SETUP", "SETUP", "POST /feedback"];
    assert_eq!(requests[..9], [&setup[..], &start].concat());
    assert_eq!(requests.last().unwrap(), "TEARDOWN");
    let (content_type, body) = r.teardown_body.clone().unwrap();
    assert_eq!(content_type.unwrap(), "application/x-apple-binary-plist");
    assert_eq!(Plist::from_bytes(&body).unwrap(), Plist::dict());
    assert_eq!(r.event_replies, 1);

    let video = &r.video;
    assert_eq!((video[0].kind, video[1].kind), (1, 0));
    assert_eq!((video[1].idr, video[1].ts), (true, video[0].ts));
    assert_eq!(video[1].timeline, CLOCK_ID);
    let slice = nal_units(&keyframe()).nth(2).unwrap().to_vec();
    assert_eq!(video[1].payload, with_lengths([&slice[..]].into_iter()));
    let frames: Vec<&VideoPacket> = video.iter().filter(|p| p.kind == 0).collect();
    assert_eq!(frames[7].payload, with_lengths(nal_units(&frame(7))));
    assert!(frames.windows(2).all(|w| w[1].ts > w[0].ts));
    assert_eq!(video.iter().filter(|p| p.kind == 1).count(), 1);

    let audio = &r.audio;
    assert!(audio.len() > 20, "{}", audio.len());
    assert_eq!((audio[0].0, audio[0].1), (1, 352));
    let first = (0..40).find(|&n| alac(n) == audio[0].2).unwrap();
    assert_eq!(audio[1].2, alac(first + 1));
    assert_eq!(r.sync[0][..4], [0x90, 0xd7, 0, 4]);
    assert_eq!(r.retransmits.len(), 2);
}

#[test]
fn sends_heartbeats_without_new_frames() {
    let fake = fake(|_| {});
    let session = connect(&fake).unwrap();
    stream(&session, 0..1);
    let heartbeats = || fake.rec().video.iter().filter(|p| p.kind == 2).count();
    wait_for("a heartbeat", || heartbeats() > 0);
}

#[test]
fn ends_when_the_receiver_closes_the_stream() {
    let fake = fake(|b| b.close_after_packets = Some(3));
    let session = connect(&fake).unwrap();
    stream(&session, 0..10);
    assert_eq!(event(&session), Some(Event::Live));
    let ended = Event::Stopped(StopReason::EndedByReceiver);
    assert_eq!(event(&session), Some(ended));
    let error = session.send_h264(&keyframe(), ms(5000)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Ended);
}

#[test]
fn reconnects_and_resumes_at_a_keyframe() {
    let fake = fake(|_| {});
    let session = connect(&fake).unwrap();
    stream(&session, 0..3);
    assert_eq!(event(&session), Some(Event::Live));
    fake.vanish();
    assert_eq!(event(&session), Some(Event::Reconnecting));
    let request = session.next_request(Duration::from_secs(10));
    assert_eq!(request, Some(Request::Keyframe));
    let sent = session.send_h264(&frame(1), ms(2000)).unwrap();
    assert_eq!(sent, Sent::Dropped);
    let sent = session.send_h264(&keyframe(), ms(2100)).unwrap();
    assert_eq!(sent, Sent::Queued);
    assert_eq!(event(&session), Some(Event::Live));
    let second = |p: &VideoPacket| p.session == 1 && p.kind == 0;
    wait_for("the new session", || fake.rec().video.iter().any(second));
}

#[test]
fn stops_when_reconnecting_fails() {
    let fake = fake(|_| {});
    let session = connect(&fake).unwrap();
    stream(&session, 0..3);
    assert_eq!(event(&session), Some(Event::Live));
    fake.set_refusing(true);
    fake.vanish();
    assert_eq!(event(&session), Some(Event::Reconnecting));
    let last = event(&session);
    assert!(
        matches!(last, Some(Event::Stopped(StopReason::Lost(_)))),
        "{last:?}"
    );
}

#[test]
fn a_receiver_that_stops_answering_is_lost() {
    let fake = fake(|b| b.hang_feedback = true);
    let session = connect(&fake).unwrap();
    stream(&session, 0..3);
    assert_eq!(event(&session), Some(Event::Live));
    assert_eq!(event(&session), Some(Event::Reconnecting));
    let stopping = Instant::now();
    session.stop();
    assert!(stopping.elapsed() < Duration::from_secs(3));
}

#[test]
fn stopping_does_not_wait_for_a_pending_answer() {
    let fake = fake(|b| b.hang_feedback = true);
    let session = connect(&fake).unwrap();
    stream(&session, 0..3);
    wait_for("feedback", || count(&fake, "POST /feedback") > 0);
    let stopping = Instant::now();
    session.stop();
    assert!(stopping.elapsed() < Duration::from_secs(3));
}

#[test]
fn a_receiver_that_stops_reading_is_lost() {
    let fake = fake(|b| b.stall_data = true);
    let session = connect(&fake).unwrap();
    let start = Instant::now();
    let big = [keyframe(), vec![0, 0, 1, 0x65], vec![0x41; 256 << 10]].concat();
    let (mut lowest, mut events) = (6000, Vec::new());
    while events.len() < 2 {
        assert!(start.elapsed() < Duration::from_secs(10));
        let _ = session.send_h264(&big, start.elapsed());
        events.extend(session.next_event(ms(5)));
        while let Some(request) = session.next_request(Duration::ZERO) {
            if let Request::Bitrate { kbps } = request {
                lowest = kbps;
            }
        }
    }
    assert_eq!(events, [Event::Live, Event::Reconnecting]);
    assert!(lowest < 6000);
}

#[test]
fn forwards_keyframe_requests() {
    let fake = fake(|b| b.force_keyframe = true);
    let session = connect(&fake).unwrap();
    let _ = session.send_h264(&keyframe(), ms(0));
    let request = session.next_request(Duration::from_secs(5));
    assert_eq!(request, Some(Request::Keyframe));
    let sent = [frame(1), keyframe()].map(|f| f.len() as u64).map(|n| {
        let picture = if n > 10 { keyframe() } else { frame(1) };
        session.send_h264(&picture, ms(n)).unwrap()
    });
    assert_eq!(sent, [Sent::Dropped, Sent::Queued]);
}

#[test]
fn rejects_invalid_input() {
    let fake = fake(|_| {});
    let session = connect(&fake).unwrap();
    let video = |data: &[u8], time| session.send_h264(data, ms(time)).map_err(|e| e.kind());
    let invalid = Err(ErrorKind::InvalidInput);
    assert_eq!(video(&[1, 2, 3], 1), invalid);
    assert_eq!(video(&[], 1), invalid);
    assert_eq!(video(&[0, 0, 0, 1, 0x67, 1], 1), invalid);
    assert_eq!(video(&frame(1), 5), Ok(Sent::Dropped));
    assert_eq!(video(&keyframe(), 10), Ok(Sent::Queued));
    assert_eq!(video(&frame(1), 10), invalid);
    assert!(session.send_sound(&[0; 3], ms(1)).is_err());
}

#[test]
fn uses_ntp_without_timing_headers() {
    let fake = fake(|b| b.no_timing_headers = true);
    let session = connect(&fake).unwrap();
    stream(&session, 0..10);
    wait_for("sync", || !fake.rec().sync.is_empty());
    session.stop();
    assert_eq!(timing(&fake), ["NTP"]);
    assert_eq!(fake.rec().sync[0][1], 0xd4);
    assert_eq!(fake.rec().video[1].timeline, 0);
}

#[test]
fn falls_back_to_ntp_and_remembers_it() {
    let fake = fake(|b| b.no_setup_timing_headers = true);
    let setup = Setup::new(fake.addr);
    setup.connect(&mut Person::default()).unwrap().stop();
    assert_eq!(timing(&fake), ["PTP", "NTP"]);
    let requests = fake.rec().requests.clone();
    let teardown = requests.iter().position(|r| r.starts_with("TEARDOWN"));
    let second = requests.iter().rposition(|r| r == "POST /pair-setup");
    assert!(teardown < second, "{requests:?}");
    setup.connect(&mut Person::default()).unwrap().stop();
    assert_eq!(timing(&fake), ["PTP", "NTP", "NTP"]);
}

fn busy_after_ptp(time: u64) -> FakeReceiver {
    fake(|b| {
        b.no_setup_timing_headers = true;
        b.deaf_after_ptp = Some(ms(time));
    })
}

#[test]
fn waits_for_a_busy_receiver_after_a_failed_ptp_setup() {
    let fake = busy_after_ptp(2600);
    connect(&fake).unwrap().stop();
    assert_eq!(timing(&fake), ["PTP", "NTP"]);
}

#[test]
fn gives_up_on_a_receiver_that_stays_busy() {
    let error = connect(&busy_after_ptp(30_000)).err().unwrap();
    assert_eq!(error.kind(), ErrorKind::Unreachable);
    assert!(error.to_string().contains("try again"), "{error}");
}

#[test]
fn unaccepted_sessions_are_not_retried() {
    let fake = fake(|b| {
        b.refuse_session_setup = Some(400);
        b.answer_after = ms(1600);
    });
    let mut person = Person::default();
    let error = Setup::new(fake.addr).connect(&mut person).err().unwrap();
    assert_eq!(error.kind(), ErrorKind::NotAccepted);
    assert_eq!(person.seen, ["approval"]);
    assert_eq!(timing(&fake), ["PTP"]);
}

#[test]
fn prompts_for_approval_only_when_waiting() {
    for (delay, seen) in [(0, &[][..]), (1700, &["approval"])] {
        let fake = fake(|b| b.answer_after = ms(delay));
        let mut person = Person::default();
        Setup::new(fake.addr).connect(&mut person).unwrap().stop();
        assert_eq!(person.seen, seen);
    }
}

#[test]
fn refused_sessions() {
    let refused = |status| {
        let fake = fake(|b| b.refuse_session_setup = Some(status));
        let error = connect(&fake).err().unwrap();
        assert_eq!(fake.rec().setup_bodies.len(), 1);
        error.kind()
    };
    assert_eq!(refused(403), ErrorKind::NotAllowed);
    assert_eq!(refused(401), ErrorKind::Unsupported);
    assert_eq!(refused(500), ErrorKind::Other);
}

#[test]
fn sends_the_session_with_the_audio_stream_if_required() {
    let fake = fake(|b| b.refuse_session_setup = Some(455));
    let session = connect(&fake).unwrap();
    stream(&session, 0..3);
    wait_for("video", || pictures(&fake) == 3);
    session.stop();
    let r = fake.rec();
    let both = &r.setup_bodies[1];
    assert!(both.get("sessionUUID").is_some() && both.get("streams").is_some());
    assert!(both.get("updateSessionRequest").is_none());
    let position = |name: &str| r.requests.iter().rposition(|q| q.starts_with(name));
    assert!(position("RECORD") > position("SETUP"));
}

#[test]
fn a_closed_connection_ends_the_teardown() {
    let fake = fake(|b| b.teardown_eof = true);
    let session = connect(&fake).unwrap();
    stream(&session, 0..3);
    session.stop();
    assert!(fake.rec().teardown);
}

#[test]
fn continues_without_fairplay_if_it_is_not_found() {
    let fake = fake(|b| b.fairplay_bit = true);
    let session = connect(&fake).unwrap();
    stream(&session, 0..3);
    wait_for("video", || pictures(&fake) == 3);
    assert_eq!(count(&fake, "POST /fp-setup"), 1);
}

#[test]
fn lg_latency() {
    let latency = |manufacturer| {
        let fake = fake(|b| b.manufacturer = manufacturer);
        connect(&fake).unwrap().stop();
        let r = fake.rec();
        let stream = r.setup_bodies[1].get("streams").unwrap();
        let stream = stream.as_array().unwrap()[0].clone();
        ["latencyMin", "latencyMax"].map(|k| stream.get(k).unwrap().as_i128().unwrap() as u32)
    };
    let lg = Latency::LG.audio_samples();
    assert_eq!(latency(Some("LG")), [lg, lg]);
    assert_eq!(latency(None), [0, Latency::DEFAULT.audio_samples()]);
}

#[test]
fn legacy_receivers() {
    let fake = fake(|b| {
        b.legacy = true;
        b.raw_pairing = Some([3; 32]);
    });
    let mut setup = Setup::new(fake.addr);
    setup.advertise(AirPlayTxt {
        features: Some(1 << 7),
        ..AirPlayTxt::default()
    });
    for sessions in 1..=2 {
        let session = setup.connect(&mut Person::default()).unwrap();
        stream(&session, 0..10);
        wait_for("media", || {
            pictures(&fake) == 10 * sessions && fake.rec().audio.len() > 3
        });
        session.stop();
    }
    assert_eq!(count(&fake, "POST /pair-setup"), 1);
    assert_eq!(count(&fake, "POST /pair-verify"), 4);
    assert_eq!(timing(&fake), ["NTP", "NTP"]);
    let r = fake.rec();
    let slice = nal_units(&keyframe()).nth(2).unwrap().to_vec();
    assert_eq!(r.video[1].payload, with_lengths([&slice[..]].into_iter()));
    assert!((0..40).any(|n| alac(n) == r.audio[0].2));
}

fn needs_pairing(change: impl FnOnce(&mut Config)) -> FakeReceiver {
    fake(|b| {
        b.pairing.allow_transient = false;
        change(&mut b.pairing);
    })
}

#[test]
fn pairs_with_a_pin_once() {
    let fake = needs_pairing(|_| {});
    let setup = Setup::new(fake.addr);
    let mut person = Person {
        answer: Some(" 1234\n"),
        ..Person::default()
    };
    setup.connect(&mut person).unwrap().stop();
    assert_eq!(
        (person.seen, fake.peers().pin_starts),
        (vec!["Pin".into()], 1)
    );
    let mut person = Person::default();
    setup.connect(&mut person).unwrap().stop();
    assert!(person.seen.is_empty());
}

#[test]
fn pairs_again_if_the_receiver_forgot_the_pairing() {
    let fake = needs_pairing(|_| {});
    let setup = Setup::new(fake.addr);
    for _ in 0..2 {
        let mut person = Person {
            answer: Some("1234"),
            ..Person::default()
        };
        setup.connect(&mut person).unwrap().stop();
        assert_eq!(person.seen, ["Pin"]);
        fake.peers().pairings.clear();
    }
}

#[test]
fn asks_for_the_password_if_it_is_the_pin() {
    let fake = needs_pairing(|c| {
        c.status_flags = 0x4c4;
        c.pin = " secret ".into();
    });
    let mut person = Person {
        answer: Some(" secret \r\n"),
        ..Person::default()
    };
    Setup::new(fake.addr).connect(&mut person).unwrap().stop();
    assert_eq!(
        (person.seen, fake.peers().pin_starts),
        (vec!["Password".into()], 0)
    );
}

#[test]
fn wrong_and_cancelled_codes() {
    for (answer, kind) in [
        (Some("0000"), ErrorKind::WrongCode),
        (Some(" "), ErrorKind::Cancelled),
        (None, ErrorKind::Cancelled),
    ] {
        let fake = needs_pairing(|_| {});
        let mut person = Person {
            answer,
            ..Person::default()
        };
        let error = Setup::new(fake.addr).connect(&mut person).err().unwrap();
        assert_eq!(error.kind(), kind, "{error}");
    }
}

#[test]
fn asks_for_the_pin_first_if_advertised() {
    let fake = needs_pairing(|_| {});
    let mut setup = Setup::new(fake.addr);
    setup.advertise(AirPlayTxt {
        features: Some(1 << 7 | 1 << 48),
        flags: Some(0x8),
        ..AirPlayTxt::default()
    });
    let mut person = Person {
        answer: Some("1234"),
        ..Person::default()
    };
    setup.connect(&mut person).unwrap().stop();
    assert_eq!(count(&fake, "POST /pair-setup"), 3);
}

#[test]
fn transient_pairing_variants() {
    let attempts = |hkp: &str, code: &str| {
        let fake = fake(|b| {
            b.pairing.transient_hkp = hkp.into();
            b.pairing.transient_pin = code.into();
        });
        connect(&fake).unwrap().stop();
        count(&fake, "POST /pair-setup")
    };
    assert_eq!(attempts("4", "3939"), 2);
    assert_eq!(attempts("3", "3939"), 3);
    assert_eq!(attempts("4", ""), 4);
}

#[test]
fn checks_access_before_connecting() {
    let mut setup = Setup::new("127.0.0.1:9".parse().unwrap());
    for txt in [
        AirPlayTxt {
            acl: Some(1),
            ..AirPlayTxt::default()
        },
        AirPlayTxt {
            act: Some("2".into()),
            ..AirPlayTxt::default()
        },
    ] {
        setup.advertise(txt);
        let error = setup.connect(&mut Person::default()).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::NotAllowed);
    }
    setup.advertise(AirPlayTxt::default());
    let error = setup.connect(&mut Person::default()).err().unwrap();
    assert_eq!(error.kind(), ErrorKind::Unreachable);
}
