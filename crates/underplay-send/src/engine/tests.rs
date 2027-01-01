use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::Future;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use tokio::task::{spawn_local, JoinHandle, LocalSet};
use tokio::time::{sleep, sleep_until, Instant};
use tokio_util::sync::CancellationToken;
use underplay_storage::Storage;

use super::connect::{Connector, Progress};
use super::network::Network;
use super::target::Target;
use super::Engine;
use crate::airplay::audio::alac_frame;
use crate::airplay::discovery::Advertisement;
use crate::airplay::features::Features;
use crate::airplay::quirks::Latency;
use crate::error::{ErrorKind, Result};
use crate::fake::pairing::Config;
use crate::fake::receiver::{Behaviour, FakeReceiver, Recorded, VideoPacket, CLOCK_ID};
use crate::session::{channel, Sent, Session, Sound, Video};
use crate::system::random::Seeded;
use crate::testing::h264::{frame, keyframe, with_lengths};
use crate::testing::network::Memory;
use crate::types::{Code, Event, StopReason};
use crate::wire::h264::nal_units;
use crate::wire::plist::Plist;

const FRAME: Duration = Duration::from_millis(33);

fn simulate<T>(scenario: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    LocalSet::new().block_on(&runtime, scenario)
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[derive(Default)]
struct Person {
    seen: Vec<String>,
    answers: VecDeque<&'static str>,
    is_slow: bool,
}

impl Person {
    fn awaiting_approval(&mut self) {
        self.seen.push("approval".into());
    }

    fn enter_code(&mut self, code: Code) -> Option<String> {
        self.seen.push(format!("{code:?}"));
        self.answers.pop_front().map(str::to_owned)
    }
}

struct World {
    cancel: CancellationToken,
    volume: Option<f64>,
    delay: Option<Duration>,
    reconnect_for: Duration,
    network: Memory,
    fake: FakeReceiver,
    target: Target,
    storage: Arc<dyn Storage>,
}

struct Caster {
    begin: std::time::Instant,
    session: Session,
    video: RefCell<Video>,
    sound: RefCell<Sound>,
    engine: RefCell<JoinHandle<()>>,
}

impl World {
    fn new(change: impl FnOnce(&mut Behaviour)) -> World {
        let mut behaviour = Behaviour {
            nack_after: None,
            ..Behaviour::default()
        };
        change(&mut behaviour);
        let network = Memory::default();
        let fake = FakeReceiver::start(Rc::new(network.clone()), behaviour);
        World {
            cancel: CancellationToken::new(),
            volume: None,
            delay: None,
            reconnect_for: Duration::from_secs(60),
            target: Target {
                addr: fake.addr,
                advertised: None,
            },
            network,
            fake,
            storage: Arc::new(underplay_storage::Memory::default()),
        }
    }

    fn advertise(&mut self, change: impl FnOnce(&mut Advertisement)) {
        let mut advertised = Advertisement {
            name: "Fake TV".into(),
            addr: self.target.addr,
            model: None,
            device_id: None,
            public_key: None,
            features: None,
            status: 0,
            home_only: false,
            owner_only: false,
        };
        change(&mut advertised);
        self.target.advertised = Some(advertised);
    }

    async fn connect(&self) -> Result<Caster> {
        self.connect_as(&mut Person::default()).await
    }

    async fn connect_as(&self, person: &mut Person) -> Result<Caster> {
        let (parts, front, inbox) = channel(&self.cancel);
        let connector = Connector::new(
            self.target.clone(),
            "Test".into(),
            true,
            self.volume,
            self.delay,
            self.storage.clone(),
            Box::new(Seeded(1)),
        )?;
        let engine = Engine {
            connector,
            bitrate_kbps: 6000,
            reconnect_for: self.reconnect_for,
            inbox,
            front,
        };
        let (steps, waiting) = mpsc::channel();
        let network: Rc<dyn Network> = Rc::new(self.network.clone());
        let engine = spawn_local(engine.run(network, steps));
        let mut unanswered = None;
        loop {
            match waiting.try_recv() {
                Err(_) => sleep(ms(1)).await,
                Ok(Progress::AwaitingApproval) => person.awaiting_approval(),
                Ok(Progress::Code(code, answer)) if person.is_slow => {
                    person.enter_code(code);
                    unanswered = Some(answer);
                }
                Ok(Progress::Code(code, answer)) => answer.send(person.enter_code(code)).unwrap(),
                Ok(Progress::WrongCode) => person.seen.push("wrong".into()),
                Ok(Progress::Done(format)) => {
                    drop(unanswered);
                    let (session, video, sound) = parts.open(format?, true, None);
                    return Ok(Caster {
                        begin: Instant::now().into_std(),
                        session,
                        video: video.into(),
                        sound: sound.into(),
                        engine: engine.into(),
                    });
                }
            }
        }
    }

    fn pictures(&self) -> usize {
        self.fake.rec().video.iter().filter(|p| p.kind == 0).count()
    }

    fn timing(&self) -> Vec<String> {
        let protocol = |b: &Plist| b.get("timingProtocol")?.as_str().map(str::to_owned);
        let rec = self.fake.rec();
        rec.setup_bodies.iter().filter_map(protocol).collect()
    }

    fn count(&self, request: &str) -> usize {
        let rec = self.fake.rec();
        let requests = rec.requests.iter();
        requests.filter(|r| r.starts_with(request)).count()
    }
}

impl Caster {
    fn send(&self, h264: &[u8], time: Duration) -> Result<Sent> {
        self.video.borrow_mut().send(h264, self.begin + time)
    }

    fn events(&self) -> Vec<Event> {
        std::iter::from_fn(|| self.session.next_event(Duration::ZERO)).collect()
    }

    async fn stream(&self, frames: Range<u64>) {
        let start = Instant::now();
        let first = frames.start;
        let mut sound = first * 33 * 441 / 3520;
        for n in frames {
            sleep_until(start + FRAME * (n - first) as u32).await;
            let time = FRAME * n as u32;
            let picture = if n % 15 == 0 {
                keyframe()
            } else {
                frame(n as u8)
            };
            let _ = self.send(&picture, time);
            loop {
                let at = Duration::from_nanos(sound * 352 * 1_000_000_000 / 44_100);
                if at > time {
                    break;
                }
                let _ = self.sound.borrow_mut().send(&pcm(sound), self.begin + at);
                sound += 1;
            }
        }
        sleep(ms(20)).await;
    }

    async fn event(&self) -> Option<Event> {
        for _ in 0..100_000 {
            match self.session.next_event(Duration::ZERO) {
                None => sleep(ms(1)).await,
                Some(Event::Keyframe | Event::Bitrate { .. }) => {}
                event => return event,
            }
        }
        None
    }

    async fn stop(&self) -> Duration {
        let start = Instant::now();
        self.session.cancel.cancel();
        self.engine.replace(spawn_local(async {})).await.unwrap();
        start.elapsed()
    }
}

fn pcm(n: u64) -> Vec<[i16; 2]> {
    let value = |s: i16| s.wrapping_mul(n as i16 + 1);
    (0..352).map(|s| [value(2 * s), value(2 * s + 1)]).collect()
}

fn alac(n: u64) -> Vec<u8> {
    let pcm = pcm(n);
    let bytes: Vec<u8> = pcm.iter().flatten().flat_map(|s| s.to_le_bytes()).collect();
    alac_frame(&bytes)
}

fn slice() -> Vec<u8> {
    let keyframe = keyframe();
    let slice = nal_units(&keyframe).nth(2).unwrap();
    with_lengths([slice])
}

fn person(answer: &'static str) -> Person {
    Person {
        answers: [answer].into(),
        ..Person::default()
    }
}

#[test]
fn keeps_the_shape_of_the_receiver() {
    let limited = |size| super::within(size, super::MAX_SIZE);
    assert_eq!(limited((1920, 1080)), (1920, 1080));
    assert_eq!(limited((3840, 2160)), (1920, 1080));
    assert_eq!(limited((1280, 720)), (1280, 720));
    assert_eq!(limited((3024, 1964)), (1662, 1080));
    assert_eq!(limited((1080, 1920)), (608, 1080));
}

#[test]
fn streams_video_and_sound() {
    simulate(async {
        let world = World::new(|b| b.nack_after = Some(5));
        let caster = world.connect().await.unwrap();
        let format = caster.video.borrow().format();
        assert_eq!(
            (format.width, format.height, format.max_fps),
            (1280, 720, 60)
        );
        caster.stream(0..40).await;
        assert_eq!(world.pictures(), 40);
        assert_eq!(caster.event().await, Some(Event::Live));
        caster.stop().await;
        let last = Event::Stopped(StopReason::Requested);
        assert_eq!(caster.event().await, Some(last));
        check_recording(&world.fake.rec());
    });
}

fn check_recording(r: &Recorded) {
    let names = |r: &String| r.split("rtsp://").next().unwrap().trim().to_owned();
    let requests: Vec<String> = r.requests.iter().map(names).collect();
    let setup = ["POST /pair-setup", "POST /pair-setup", "GET /info", "SETUP"];
    let start = ["GET /info", "RECORD", "SETUP", "SETUP", "POST /feedback"];
    assert_eq!(requests, [&setup[..], &start, &["TEARDOWN"]].concat());
    let (content_type, body) = r.teardown_body.clone().unwrap();
    assert_eq!(content_type.unwrap(), "application/x-apple-binary-plist");
    assert_eq!(Plist::from_bytes(&body).unwrap(), Plist::dict());
    assert_eq!(r.event_replies, 1);

    let video = &r.video;
    let kinds: Vec<u8> = video.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, [&[1][..], &[0; 40]].concat());
    assert_eq!((video[1].idr, video[1].ts), (true, video[0].ts));
    assert_eq!((video[1].timeline, &video[1].payload), (CLOCK_ID, &slice()));
    assert_eq!(video[8].payload, with_lengths(nal_units(&frame(7))));
    let time = |p: &VideoPacket| p.ts as f64 / 2f64.powi(32);
    for (n, p) in video[1..].iter().enumerate() {
        let expected = time(&video[1]) + 0.033 * n as f64;
        assert!((time(p) - expected).abs() < 1e-6);
    }

    let audio = &r.audio;
    let first = (0..40).find(|&n| alac(n) == audio[0].2).unwrap();
    for (n, (sequence, time, payload)) in (0..).zip(audio) {
        assert_eq!((*sequence as u64, *time as u64), (n + 1, 352 * (n + 1)));
        assert_eq!(*payload, alac(first + n));
    }
    assert!(audio.len() > 150, "{}", audio.len());
    assert_eq!(r.sync[0][..4], [0x90, 0xd7, 0, 4]);
    assert_eq!(r.sync[1][..4], [0x80, 0xd7, 0, 4]);
    assert_eq!(r.retransmits.len(), 2);
}

#[test]
fn identical_runs_send_identical_bytes() {
    let run = || {
        simulate(async {
            let world = World::new(|b| b.nack_after = Some(5));
            let caster = world.connect().await.unwrap();
            caster.stream(0..20).await;
            world.fake.vanish();
            sleep(ms(2000)).await;
            caster.stream(30..50).await;
            caster.stop().await;
            let recording = format!("{:?}", world.fake.rec());
            recording
        })
    };
    let (first, second) = (run(), run());
    assert!(first.len() > 100_000);
    assert!(first == second);
}

#[test]
fn sends_heartbeats_without_new_frames() {
    simulate(async {
        let world = World::new(|_| {});
        let caster = world.connect().await.unwrap();
        caster.stream(0..1).await;
        sleep(ms(3000)).await;
        let kinds: Vec<u8> = world.fake.rec().video.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [1, 0, 2, 2, 2]);
    });
}

#[test]
fn ends_when_the_receiver_closes_the_stream() {
    simulate(async {
        let world = World::new(|b| b.close_after_packets = Some(3));
        let caster = world.connect().await.unwrap();
        caster.stream(0..10).await;
        assert_eq!(caster.event().await, Some(Event::Live));
        let ended = Event::Stopped(StopReason::EndedByReceiver);
        assert_eq!(caster.event().await, Some(ended));
        let error = caster.send(&keyframe(), ms(5000)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Ended);
    });
}

#[test]
fn reconnects_and_resumes_at_a_keyframe() {
    simulate(async {
        let world = World::new(|_| {});
        let caster = world.connect().await.unwrap();
        caster.stream(0..3).await;
        assert_eq!(caster.event().await, Some(Event::Live));
        world.fake.vanish();
        assert_eq!(caster.event().await, Some(Event::Reconnecting));
        sleep(ms(100)).await;
        assert_eq!(caster.events(), [Event::Keyframe]);
        let send = |data: &[u8], time| caster.send(data, ms(time)).unwrap();
        assert_eq!(send(&frame(1), 2000), Sent::Dropped);
        assert_eq!(send(&keyframe(), 2100), Sent::Queued);
        assert_eq!(caster.event().await, Some(Event::Live));
        let last = world.fake.rec().video.last().unwrap().clone();
        assert_eq!((last.session, last.kind), (1, 0));
    });
}

#[test]
fn gives_up_reconnecting_after_a_minute() {
    simulate(async {
        let world = World::new(|_| {});
        let caster = world.connect().await.unwrap();
        caster.stream(0..3).await;
        assert_eq!(caster.event().await, Some(Event::Live));
        world.fake.set_refusing(true);
        world.fake.vanish();
        assert_eq!(caster.event().await, Some(Event::Reconnecting));
        let start = Instant::now();
        let last = caster.event().await;
        assert!(
            matches!(last, Some(Event::Stopped(StopReason::Lost(_)))),
            "{last:?}"
        );
        assert!((57..61).contains(&start.elapsed().as_secs()));
    });
}

#[test]
fn ends_without_reconnecting_if_disabled() {
    simulate(async {
        let mut world = World::new(|_| {});
        world.reconnect_for = Duration::ZERO;
        let caster = world.connect().await.unwrap();
        caster.stream(0..3).await;
        assert_eq!(caster.event().await, Some(Event::Live));
        world.fake.vanish();
        let last = caster.event().await;
        assert!(
            matches!(last, Some(Event::Stopped(StopReason::Lost(_)))),
            "{last:?}"
        );
    });
}

#[test]
fn stopping_cancels_a_connection_attempt() {
    simulate(async {
        let world = World::new(|b| b.hang_session_setup = true);
        let start = Instant::now();
        let stop = async {
            sleep(ms(3000)).await;
            world.cancel.cancel();
        };
        let (result, ()) = tokio::join!(world.connect(), stop);
        assert_eq!(result.err().unwrap().kind(), ErrorKind::Cancelled);
        assert!(start.elapsed() <= ms(3001));
        assert_eq!(world.count("SETUP"), 1);
    });
}

#[test]
fn a_stopped_connection_attempt_sends_nothing() {
    simulate(async {
        let world = World::new(|_| {});
        world.cancel.cancel();
        let error = world.connect().await.err().unwrap();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
        assert!(world.fake.rec().requests.is_empty());
    });
}

#[test]
fn the_application_can_stop_a_session() {
    simulate(async {
        let world = World::new(|_| {});
        let caster = world.connect().await.unwrap();
        caster.stream(0..3).await;
        assert_eq!(caster.event().await, Some(Event::Live));
        world.cancel.clone().cancel();
        let ended = Event::Stopped(StopReason::Requested);
        assert_eq!(caster.event().await, Some(ended));
        assert_eq!(world.count("TEARDOWN"), 1);
        let error = caster.send(&keyframe(), ms(5000)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Ended);
    });
}

#[test]
fn ending_a_session_does_not_cancel_the_next_one() {
    simulate(async {
        let world = World::new(|_| {});
        world.connect().await.unwrap().stop().await;
        assert!(!world.cancel.is_cancelled());
        world.connect().await.unwrap();
    });
}

#[test]
fn stopping_ends_a_reconnect() {
    simulate(async {
        let world = World::new(|_| {});
        let caster = world.connect().await.unwrap();
        caster.stream(0..3).await;
        assert_eq!(caster.event().await, Some(Event::Live));
        world.fake.vanish();
        assert_eq!(caster.event().await, Some(Event::Reconnecting));
        world.cancel.cancel();
        let ended = Event::Stopped(StopReason::Requested);
        assert_eq!(caster.event().await, Some(ended));
    });
}

#[test]
fn stopping_ends_a_search() {
    let cancel = CancellationToken::new();
    std::thread::scope(|threads| {
        let search = threads.spawn(|| crate::discover(Duration::from_secs(60), &cancel));
        cancel.cancel();
        let error = search.join().unwrap().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
    });
}

#[test]
fn keeps_its_identity_without_a_pairing() {
    simulate(async {
        let world = World::new(|_| {});
        world.connect().await.unwrap();
        let first = world.storage.load("pairings").unwrap();
        assert!(first.is_some());
        world.connect().await.unwrap();
        assert_eq!(world.storage.load("pairings").unwrap(), first);
    });
}

#[test]
fn connects_if_the_identity_cannot_be_saved() {
    struct ReadOnly;

    impl Storage for ReadOnly {
        fn load(&self, _: &str) -> std::io::Result<Option<Vec<u8>>> {
            Ok(None)
        }
        fn save(&self, _: &str, _: &[u8]) -> std::io::Result<()> {
            Err(std::io::ErrorKind::PermissionDenied.into())
        }
        fn remove(&self, _: &str) -> std::io::Result<()> {
            Err(std::io::ErrorKind::PermissionDenied.into())
        }
    }

    simulate(async {
        let mut world = World::new(|_| {});
        world.storage = Arc::new(ReadOnly);
        world.connect().await.unwrap();
    });
}

#[test]
fn plays_after_the_requested_delay() {
    simulate(async {
        let shown_after = |delay| async move {
            let mut world = World::new(|_| {});
            world.delay = delay;
            let caster = world.connect().await.unwrap();
            caster.stream(0..3).await;
            let time = world.fake.rec().video[0].ts as f64 / 2f64.powi(32);
            (time * 1000.0).round() as i64
        };
        let usual = shown_after(None).await;
        assert_eq!(shown_after(Some(ms(400))).await - usual, 230);
        assert_eq!(shown_after(Some(ms(50))).await - usual, -120);
    });
}

#[test]
fn sets_the_volume_if_requested() {
    simulate(async {
        for (volume, sent) in [(None, 0), (Some(-12.5), 1)] {
            let mut world = World::new(|_| {});
            world.volume = volume;
            world.connect().await.unwrap().stream(0..3).await;
            assert_eq!(world.count("SET_PARAMETER"), sent);
        }
    });
}

#[test]
fn a_receiver_that_stops_answering_is_lost() {
    simulate(async {
        let world = World::new(|b| b.hang_feedback = true);
        let caster = world.connect().await.unwrap();
        caster.stream(0..3).await;
        assert_eq!(caster.event().await, Some(Event::Live));
        let start = Instant::now();
        assert_eq!(caster.event().await, Some(Event::Reconnecting));
        assert!((4..6).contains(&start.elapsed().as_secs()));
    });
}

#[test]
fn stopping_does_not_wait_for_a_pending_answer() {
    simulate(async {
        let world = World::new(|b| b.hang_feedback = true);
        let caster = world.connect().await.unwrap();
        caster.stream(0..3).await;
        assert_eq!(world.count("POST /feedback"), 1);
        assert!(caster.stop().await <= Duration::from_secs(2));
    });
}

#[test]
fn a_receiver_that_stops_reading_is_lost() {
    simulate(async {
        let world = World::new(|b| b.stall_data = true);
        let caster = world.connect().await.unwrap();
        let big = [keyframe(), vec![0, 0, 1, 0x65], vec![0x41; 200 << 10]].concat();
        let (mut events, mut bitrates) = (Vec::new(), Vec::new());
        for n in 0.. {
            let _ = caster.send(&big, FRAME * n);
            sleep(FRAME).await;
            for event in caster.events() {
                match event {
                    Event::Bitrate { kbps } => bitrates.push(kbps),
                    Event::Keyframe => {}
                    event => events.push(event),
                }
            }
            if events.len() == 2 {
                break;
            }
        }
        assert_eq!(events, [Event::Live, Event::Reconnecting]);
        assert_eq!(bitrates[..2], [4800, 2880]);
    });
}

#[test]
fn forwards_keyframe_requests() {
    simulate(async {
        let world = World::new(|b| b.force_keyframe = true);
        let caster = world.connect().await.unwrap();
        let send = |data: &[u8], time| caster.send(data, ms(time)).unwrap();
        assert_eq!(send(&keyframe(), 0), Sent::Queued);
        sleep(ms(10)).await;
        assert!(caster.events().contains(&Event::Keyframe));
        assert_eq!(send(&frame(1), 33), Sent::Dropped);
        assert_eq!(send(&keyframe(), 66), Sent::Queued);
    });
}

#[test]
fn rejects_invalid_input() {
    simulate(async {
        let world = World::new(|_| {});
        let caster = world.connect().await.unwrap();
        let video = |data: &[u8], time| caster.send(data, ms(time)).map_err(|e| e.kind());
        let invalid = Err(ErrorKind::InvalidInput);
        assert_eq!(video(&[1, 2, 3], 1), invalid);
        assert_eq!(video(&[], 1), invalid);
        assert_eq!(video(&[0, 0, 0, 1, 0x67, 1], 1), invalid);
        assert_eq!(video(&frame(1), 5), Ok(Sent::Dropped));
        assert_eq!(video(&keyframe(), 10), Ok(Sent::Queued));
        assert_eq!(video(&frame(1), 10), invalid);
    });
}

#[test]
fn uses_ntp_without_timing_headers() {
    simulate(async {
        let world = World::new(|b| b.no_timing_headers = true);
        let caster = world.connect().await.unwrap();
        caster.stream(0..10).await;
        assert_eq!(world.timing(), ["NTP"]);
        assert_eq!(world.fake.rec().sync[0][1], 0xd4);
        assert_eq!(world.fake.rec().video[1].timeline, 0);
    });
}

#[test]
fn falls_back_to_ntp_and_remembers_it() {
    simulate(async {
        let world = World::new(|b| b.no_setup_timing_headers = true);
        world.connect().await.unwrap().stop().await;
        assert_eq!(world.timing(), ["PTP", "NTP"]);
        let requests = world.fake.rec().requests.clone();
        let teardown = requests.iter().position(|r| r.starts_with("TEARDOWN"));
        let second = requests.iter().rposition(|r| r == "POST /pair-setup");
        assert!(teardown < second, "{requests:?}");
        world.connect().await.unwrap().stop().await;
        assert_eq!(world.timing(), ["PTP", "NTP", "NTP"]);
    });
}

#[test]
fn waits_for_a_busy_receiver_after_a_failed_ptp_setup() {
    simulate(async {
        let busy = |seconds| {
            World::new(|b| {
                b.no_setup_timing_headers = true;
                b.deaf_after_ptp = Some(Duration::from_secs(seconds));
            })
        };
        let world = busy(15);
        world.connect().await.unwrap().stop().await;
        assert_eq!(world.timing(), ["PTP", "NTP"]);
        let error = busy(60).connect().await.err().unwrap();
        assert_eq!(error.kind(), ErrorKind::Unreachable);
        assert!(error.to_string().contains("new connection"), "{error}");
    });
}

#[test]
fn unaccepted_sessions_are_not_retried() {
    simulate(async {
        let world = World::new(|b| {
            b.refuse_session_setup = Some(400);
            b.answer_after = Duration::from_secs(15);
        });
        let mut person = Person::default();
        let error = world.connect_as(&mut person).await.err().unwrap();
        assert_eq!(error.kind(), ErrorKind::NotAccepted);
        assert_eq!(person.seen, ["approval"]);
        assert_eq!(world.timing(), ["PTP"]);
    });
}

#[test]
fn prompts_for_approval_only_when_waiting() {
    simulate(async {
        for (delay, seen) in [(1499, &[][..]), (1501, &["approval"])] {
            let world = World::new(|b| b.answer_after = ms(delay));
            let mut person = Person::default();
            world.connect_as(&mut person).await.unwrap();
            assert_eq!(person.seen, seen);
        }
    });
}

#[test]
fn refused_sessions() {
    simulate(async {
        for (status, kind) in [
            (403, ErrorKind::NotAllowed),
            (401, ErrorKind::PasswordUnsupported),
            (500, ErrorKind::Other),
        ] {
            let world = World::new(|b| b.refuse_session_setup = Some(status));
            assert_eq!(world.connect().await.err().unwrap().kind(), kind);
            assert_eq!(world.fake.rec().setup_bodies.len(), 1);
        }
    });
}

#[test]
fn sends_the_session_with_the_audio_stream_if_required() {
    simulate(async {
        let world = World::new(|b| b.refuse_session_setup = Some(455));
        let caster = world.connect().await.unwrap();
        caster.stream(0..3).await;
        assert_eq!(world.pictures(), 3);
        let r = world.fake.rec();
        let both = &r.setup_bodies[1];
        assert!(both.get("sessionUUID").is_some() && both.get("streams").is_some());
        assert!(both.get("updateSessionRequest").is_none());
        let position = |name: &str| r.requests.iter().rposition(|q| q.starts_with(name));
        assert!(position("RECORD") > position("SETUP"));
    });
}

#[test]
fn a_closed_connection_ends_the_teardown() {
    simulate(async {
        let world = World::new(|b| b.teardown_eof = true);
        let caster = world.connect().await.unwrap();
        caster.stream(0..3).await;
        assert_eq!(caster.stop().await, Duration::ZERO);
        assert!(world.fake.rec().teardown);
    });
}

#[test]
fn continues_without_fairplay_if_it_is_not_found() {
    simulate(async {
        let world = World::new(|b| b.fairplay_bit = true);
        world.connect().await.unwrap().stream(0..3).await;
        assert_eq!((world.pictures(), world.count("POST /fp-setup")), (3, 1));
    });
}

#[test]
fn lg_latency() {
    simulate(async {
        let lg = Latency::LG.audio_samples();
        let default = Latency::DEFAULT.audio_samples();
        for (manufacturer, expected) in [(Some("LG"), [lg, lg]), (None, [0, default])] {
            let world = World::new(|b| b.manufacturer = manufacturer);
            world.connect().await.unwrap();
            let r = world.fake.rec();
            let stream = r.setup_bodies[1].get("streams").unwrap();
            let stream = &stream.as_array().unwrap()[0];
            let latency = ["latencyMin", "latencyMax"].map(|k| stream.get(k).unwrap().as_i128());
            assert_eq!(latency, expected.map(|n| Some(n.into())));
        }
    });
}

#[test]
fn legacy_receivers() {
    simulate(async {
        let mut world = World::new(|b| {
            b.legacy = true;
            b.raw_pairing = Some([3; 32]);
        });
        world.advertise(|a| a.features = Some(Features(1 << 7)));
        for sessions in 1..=2 {
            let caster = world.connect().await.unwrap();
            caster.stream(0..10).await;
            assert_eq!(world.pictures(), 10 * sessions);
            caster.stop().await;
        }
        assert_eq!(world.count("POST /pair-setup"), 1);
        assert_eq!(world.count("POST /pair-verify"), 4);
        assert_eq!(world.timing(), ["NTP", "NTP"]);
        let r = world.fake.rec();
        assert_eq!(r.video[1].payload, slice());
        assert!((0..40).any(|n| alac(n) == r.audio[0].2));
    });
}

fn needs_pairing(change: impl FnOnce(&mut Config)) -> World {
    World::new(|b| {
        b.pairing.allow_transient = false;
        change(&mut b.pairing);
    })
}

#[test]
fn pairs_with_a_pin_once() {
    simulate(async {
        let world = needs_pairing(|_| {});
        let mut first = person(" 1234\n");
        world.connect_as(&mut first).await.unwrap().stop().await;
        assert_eq!(
            (first.seen, world.fake.peers().pin_starts),
            (vec!["Pin".into()], 1)
        );
        let mut second = Person::default();
        world.connect_as(&mut second).await.unwrap();
        assert!(second.seen.is_empty());
    });
}

#[test]
fn pairs_again_if_the_receiver_forgot_the_pairing() {
    simulate(async {
        let world = needs_pairing(|_| {});
        for _ in 0..2 {
            let mut person = person("1234");
            world.connect_as(&mut person).await.unwrap().stop().await;
            assert_eq!(person.seen, ["Pin"]);
            world.fake.peers().pairings.clear();
        }
    });
}

#[test]
fn asks_for_the_password_if_it_is_the_pin() {
    simulate(async {
        let world = needs_pairing(|c| {
            c.status_flags = 0x4c4;
            c.pin = " secret ".into();
        });
        let mut person = person(" secret \r\n");
        world.connect_as(&mut person).await.unwrap();
        let asked = (person.seen, world.fake.peers().pin_starts);
        assert_eq!(asked, (vec!["Password".into()], 0));
    });
}

#[test]
fn asks_again_after_a_wrong_code() {
    simulate(async {
        let world = needs_pairing(|_| {});
        let mut person = Person {
            answers: ["0000", "4321", "1234"].into(),
            ..Person::default()
        };
        world.connect_as(&mut person).await.unwrap();
        assert_eq!(person.seen, ["Pin", "wrong", "Pin", "wrong", "Pin"]);
        assert_eq!(world.fake.peers().pin_starts, 3);
    });
}

#[test]
fn cancelled_codes() {
    simulate(async {
        for answers in [vec![], vec![" "], vec!["0000"]] {
            let mut person = Person {
                answers: answers.into(),
                ..Person::default()
            };
            let result = needs_pairing(|_| {}).connect_as(&mut person).await;
            assert_eq!(result.err().unwrap().kind(), ErrorKind::Cancelled);
        }
    });
}

fn slow() -> Person {
    Person {
        is_slow: true,
        ..Person::default()
    }
}

#[test]
fn stopping_ends_the_wait_for_a_code() {
    simulate(async {
        let world = needs_pairing(|_| {});
        let start = Instant::now();
        let stop = async {
            sleep(ms(60_000)).await;
            world.cancel.cancel();
        };
        let mut person = slow();
        let (result, ()) = tokio::join!(world.connect_as(&mut person), stop);
        assert_eq!(result.err().unwrap().kind(), ErrorKind::Cancelled);
        assert_eq!(person.seen, ["Pin"]);
        assert!(start.elapsed() <= ms(60_002));
    });
}

#[test]
fn the_receiver_can_end_the_wait_for_a_code() {
    simulate(async {
        let world = needs_pairing(|_| {});
        let start = Instant::now();
        let close = async {
            sleep(ms(5000)).await;
            world.fake.vanish();
        };
        let mut person = slow();
        let (result, ()) = tokio::join!(world.connect_as(&mut person), close);
        assert_eq!(result.err().unwrap().kind(), ErrorKind::NotAccepted);
        assert!(start.elapsed() <= ms(5002));
    });
}

#[test]
fn asks_for_the_pin_first_if_advertised() {
    simulate(async {
        let mut world = needs_pairing(|_| {});
        world.advertise(|a| {
            a.features = Some(Features(1 << 7 | 1 << 48));
            a.status = 0x8;
        });
        world.connect_as(&mut person("1234")).await.unwrap();
        assert_eq!(world.count("POST /pair-setup"), 3);
    });
}

#[test]
fn transient_pairing_variants() {
    simulate(async {
        for (hkp, code, attempts) in [("4", "3939", 2), ("3", "3939", 3), ("4", "", 4)] {
            let world = World::new(|b| {
                b.pairing.transient_hkp = hkp.into();
                b.pairing.transient_pin = code.into();
            });
            world.connect().await.unwrap();
            assert_eq!(world.count("POST /pair-setup"), attempts);
        }
    });
}

#[test]
fn checks_access_before_connecting() {
    simulate(async {
        let mut world = World::new(|_| {});
        type Change = fn(&mut Advertisement);
        let restrict: [(Change, ErrorKind); 2] = [
            (|a| a.home_only = true, ErrorKind::HomeMembersOnly),
            (|a| a.owner_only = true, ErrorKind::OwnerOnly),
        ];
        for (change, kind) in restrict {
            world.advertise(change);
            let error = world.connect().await.err().unwrap();
            assert_eq!(error.kind(), kind);
        }
        assert!(world.fake.rec().requests.is_empty());
        world.target.addr.set_port(9);
        world.advertise(|_| {});
        let error = world.connect().await.err().unwrap();
        assert_eq!(error.kind(), ErrorKind::Unreachable);
    });
}

#[test]
fn unreadable_pairings_are_an_error() {
    simulate(async {
        let world = World::new(|_| {});
        world.storage.save("pairings", b"damaged").unwrap();
        let error = world.connect().await.err().unwrap();
        assert_eq!(error.kind(), ErrorKind::Other);
        assert!(world.fake.rec().requests.is_empty());
    });
}

#[test]
fn works_over_real_sockets() {
    let (ready, started) = mpsc::channel();
    let (finish, finished) = tokio::sync::oneshot::channel::<()>();
    let receiver = std::thread::spawn(move || {
        let runtime = super::runtime().unwrap();
        LocalSet::new().block_on(&runtime, async {
            let host = Rc::new(super::network::SystemNetwork);
            let fake = FakeReceiver::start(host, Behaviour::default());
            ready.send(fake.addr).unwrap();
            let _ = finished.await;
            let rec = fake.rec();
            (
                rec.video.len(),
                rec.audio.len(),
                rec.retransmits.len(),
                rec.teardown,
            )
        })
    });
    let address = started.recv().unwrap().to_string();
    let receiver_address = crate::Receiver::at(&address).unwrap();
    let options = crate::Options {
        storage: Arc::new(underplay_storage::Memory::default()),
        ..crate::Options::default()
    };
    let mut steps = crate::connect(&receiver_address, options).unwrap();
    let connected = steps.find_map(|step| match step {
        crate::Step::Connected(session, video, sound) => Some((session, video, sound)),
        _ => None,
    });
    assert!(steps.next().is_none());
    let (session, mut video, mut sound) = connected.unwrap();
    let start = std::time::Instant::now();
    for n in 0..20 {
        let time = FRAME * n;
        std::thread::sleep(time.saturating_sub(start.elapsed()));
        let picture = if n == 0 { keyframe() } else { frame(1) };
        let _ = video.send(&picture, start + time).unwrap();
        let _ = sound.send(&[[1; 2]; 1455], start + time).unwrap();
    }
    assert_eq!(
        session.next_event(Duration::from_secs(5)),
        Some(Event::Live)
    );
    std::thread::sleep(ms(200));
    session.stop();
    finish.send(()).unwrap();
    let (video, audio, retransmitted, teardown) = receiver.join().unwrap();
    assert_eq!((video, retransmitted, teardown), (21, 2, true));
    assert!(audio > 30, "{audio}");
}
