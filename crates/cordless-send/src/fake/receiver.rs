use std::cell::{Cell, RefCell, RefMut};
use std::net::{IpAddr, SocketAddr};
use std::rc::Rc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;
use tokio::task::spawn_local;
use tokio::time::{sleep, Instant};

use super::legacy::RawReceiver;
use super::network::{Host, LOCALHOST};
use super::pairing::{self, Config, ConnState, State};
use crate::airplay::keys::{self, ChannelKeys};
use crate::engine::link::Link;
use crate::engine::network::Connection;
use crate::system::crypto::{AesCtr, ChaCha20Poly1305, Nonce};
use crate::wire::plist::Plist;
use crate::wire::rtsp::{Request, Response, Version};
pub(crate) const FEATURES: u64 = 0x3c17_7fde_4a7f_dfd5 & !(1 << 14);
pub(crate) const CLOCK_ID: u64 = 0xaabb_ccff_fe00_000a;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VideoPacket {
    pub(crate) kind: u8,
    pub(crate) idr: bool,
    pub(crate) ts: u64,
    pub(crate) timeline: u64,
    pub(crate) payload: Vec<u8>,
    pub(crate) arrived: Duration,
    pub(crate) session: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Recorded {
    pub(crate) requests: Vec<String>,
    pub(crate) setup_bodies: Vec<Plist>,
    pub(crate) video: Vec<VideoPacket>,
    pub(crate) audio: Vec<(u16, u32, Vec<u8>)>,
    pub(crate) sync: Vec<Vec<u8>>,
    pub(crate) retransmits: Vec<Vec<u8>>,
    pub(crate) event_replies: usize,
    pub(crate) teardown: bool,
    pub(crate) teardown_body: Option<(Option<String>, Vec<u8>)>,
}
#[derive(Debug, Clone)]
pub(crate) struct Behaviour {
    pub(crate) address: IpAddr,
    pub(crate) refuse_session_setup: Option<u16>,
    pub(crate) answer_after: Duration,
    pub(crate) close_after_packets: Option<usize>,
    pub(crate) nack_after: Option<usize>,
    pub(crate) teardown_eof: bool,
    pub(crate) force_keyframe: bool,
    pub(crate) no_timing_headers: bool,
    pub(crate) no_setup_timing_headers: bool,
    pub(crate) deaf_after_ptp: Option<Duration>,
    pub(crate) stall_data: bool,
    pub(crate) legacy: bool,
    pub(crate) raw_pairing: Option<[u8; 32]>,
    pub(crate) pairing: Config,
    pub(crate) hang_feedback: bool,
    pub(crate) hang_session_setup: bool,
    pub(crate) fairplay_bit: bool,
    pub(crate) manufacturer: Option<&'static str>,
    pub(crate) display: Display,
    pub(crate) ends_after: Option<Duration>,
    pub(crate) forgets: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Display {
    pub(crate) size: (u32, u32),
    pub(crate) max: (u32, u32),
    pub(crate) max_fps: u32,
}

impl Default for Display {
    fn default() -> Display {
        Display {
            size: (1280, 720),
            max: (3840, 2160),
            max_fps: 60,
        }
    }
}

impl Default for Behaviour {
    fn default() -> Behaviour {
        Behaviour {
            address: LOCALHOST,
            refuse_session_setup: None,
            answer_after: Duration::ZERO,
            pairing: Config::default(),
            close_after_packets: None,
            nack_after: Some(5),
            teardown_eof: false,
            force_keyframe: false,
            no_timing_headers: false,
            no_setup_timing_headers: false,
            deaf_after_ptp: None,
            stall_data: false,
            legacy: false,
            raw_pairing: None,
            hang_feedback: false,
            hang_session_setup: false,
            fairplay_bit: false,
            manufacturer: None,
            display: Display::default(),
            ends_after: None,
            forgets: false,
        }
    }
}

pub(crate) struct FakeReceiver {
    pub(crate) addr: SocketAddr,
    ctx: Rc<Ctx>,
}

struct Ctx {
    started: Instant,
    host: Rc<dyn Host>,
    rec: RefCell<Recorded>,
    secret: RefCell<Vec<u8>>,
    peers: RefCell<State>,
    behaviour: Behaviour,
    audio_key: Cell<Option<[u8; 32]>>,
    has_session: Cell<bool>,
    raw: RefCell<Option<RawReceiver>>,
    refusing: Cell<bool>,
    deaf_until: Cell<Option<Instant>>,
    generation: watch::Sender<usize>,
    torn_down: watch::Sender<usize>,
    video_arrived: watch::Sender<usize>,
}

impl Ctx {
    fn forget(&self) {
        if self.behaviour.forgets {
            *self.rec.borrow_mut() = Recorded::default();
        }
    }
}

impl FakeReceiver {
    pub(crate) fn start(host: Rc<dyn Host>, behaviour: Behaviour) -> FakeReceiver {
        let (port, mut accepted) = host.listen(behaviour.address);
        let address = behaviour.address;
        let ctx = Rc::new(Ctx {
            started: Instant::now(),
            host,
            rec: RefCell::default(),
            secret: RefCell::default(),
            peers: RefCell::default(),
            raw: RefCell::new(behaviour.raw_pairing.map(RawReceiver::new)),
            behaviour,
            audio_key: Cell::new(None),
            has_session: Cell::new(false),
            refusing: Cell::new(false),
            deaf_until: Cell::new(None),
            generation: watch::Sender::new(0),
            torn_down: watch::Sender::new(0),
            video_arrived: watch::Sender::new(0),
        });
        let serving = ctx.clone();
        spawn_local(async move {
            while let Some(connection) = accepted.recv().await {
                if !serving.refusing.get() {
                    let ctx = serving.clone();
                    let generation = *ctx.generation.borrow();
                    spawn_local(async move {
                        let mut vanished = ctx.generation.subscribe();
                        tokio::select! {
                            biased;
                            _ = vanished.wait_for(|g| *g != generation) => {}
                            _ = serve(connection, &ctx) => {}
                        }
                    });
                }
            }
        });
        FakeReceiver {
            addr: SocketAddr::new(address, port),
            ctx,
        }
    }

    pub(crate) fn peers(&self) -> RefMut<'_, State> {
        self.ctx.peers.borrow_mut()
    }

    pub(crate) fn rec(&self) -> RefMut<'_, Recorded> {
        self.ctx.rec.borrow_mut()
    }

    pub(crate) async fn video_arrives(&self) {
        let mut arrived = self.ctx.video_arrived.subscribe();
        let _ = arrived.changed().await;
    }

    pub(crate) async fn session_ends(&self) {
        let _ = self.ctx.torn_down.subscribe().changed().await;
    }

    pub(crate) fn vanish(&self) {
        self.ctx.generation.send_modify(|g| *g += 1);
    }

    pub(crate) fn set_refusing(&self, refusing: bool) {
        self.ctx.refusing.set(refusing);
    }
}

fn reply(req: &Request, status: u16, body: Option<Plist>) -> Response {
    let mut r = Response::new(
        req.version,
        status,
        if status == 200 { "OK" } else { "Error" },
    );
    if let Some(c) = req.headers.get("cseq") {
        r.headers.set("CSeq", c);
    }
    r.headers.set("Server", "AirTunes/960.13.1");
    r.headers
        .set("X-Apple-RequestReceivedTimestamp", "1201707321");
    r.headers.set("X-Apple-ProcessingTime", "127");
    if let Some(b) = body {
        r.headers
            .set("Content-Type", "application/x-apple-binary-plist");
        r.body = b.to_bytes();
    }
    r
}

fn info(display: Option<Display>, behaviour: &Behaviour) -> Plist {
    let features = if behaviour.fairplay_bit {
        FEATURES | 1 << 14
    } else {
        FEATURES
    };
    let mut p = Plist::dict()
        .with("model", "AppleTV6,2")
        .with("name", "Fake TV")
        .with("deviceID", "AA:BB:CC:00:00:0A")
        .with("features", features as i64)
        .with("sourceVersion", "960.13.1")
        .with("statusFlags", behaviour.pairing.status_flags as i64)
        .with("initialVolume", 0.0)
        .with(
            "supportedFormats",
            Plist::dict().with("screenStream", 0x144_0800i64),
        );
    if let Some(m) = behaviour.manufacturer {
        p = p.with("manufacturer", m);
    }
    if let Some(d) = display {
        p = p.with(
            "displays",
            Plist::array([Plist::dict()
                .with("widthPixels", d.size.0 as i64)
                .with("heightPixels", d.size.1 as i64)
                .with("widthPixelsMax", d.max.0 as i64)
                .with("heightPixelsMax", d.max.1 as i64)
                .with("maxFPS", d.max_fps as i64)]),
        );
    }
    p
}

async fn serve(connection: Connection, ctx: &Rc<Ctx>) -> crate::Result<()> {
    let mut link = Link::new(connection.stream, None);
    let mut state = ConnState::default();
    while let Some(req) = link.read(Request::parse).await? {
        let name = format!("{} {}", req.method, req.target);
        ctx.rec.borrow_mut().requests.push(name);
        let is_setup = req.method == "SETUP";
        if ctx.behaviour.hang_feedback && req.target == "/feedback"
            || ctx.behaviour.hang_session_setup && is_setup
        {
            return std::future::pending().await;
        }
        if req.method == "TEARDOWN" {
            let content_type = req.headers.get("Content-Type").map(str::to_owned);
            let mut rec = ctx.rec.borrow_mut();
            rec.teardown = true;
            rec.teardown_body = Some((content_type, req.body.clone()));
            drop(rec);
            ctx.torn_down.send_modify(|n| *n += 1);
            if ctx.behaviour.teardown_eof {
                return Ok(());
            }
        }
        if ctx.deaf_until.get().is_some_and(|t| Instant::now() < t) {
            continue;
        }
        if req.target.starts_with("/pair-") && ctx.behaviour.raw_pairing.is_none() {
            let config = &ctx.behaviour.pairing;
            let (response, secret) = pairing::handle(&req, &mut state, &ctx.peers, config);
            link.write(&response.to_bytes()?).await?;
            if let Some(secret) = secret {
                link.encrypt(&ChannelKeys::control(&secret).swapped())?;
                *ctx.secret.borrow_mut() = secret;
            }
            continue;
        }
        let mut response = match req.headers.get("User-Agent") {
            Some(_) => handle(&req, ctx).await,
            None => reply(&req, 403, None),
        };
        let without_time = ctx.behaviour.no_timing_headers
            || ctx.behaviour.no_setup_timing_headers && req.method == "SETUP";
        if without_time {
            response.headers.remove("X-Apple-RequestReceivedTimestamp");
            response.headers.remove("X-Apple-ProcessingTime");
        }
        link.write(&response.to_bytes()?).await?;
        if let Some(time) = ctx.behaviour.deaf_after_ptp {
            let body = Plist::from_bytes(&req.body).unwrap_or(Plist::Null);
            if body.get("timingProtocol").and_then(Plist::as_str) == Some("PTP") {
                ctx.deaf_until.set(Some(Instant::now() + time));
            }
        }
    }
    Ok(())
}

async fn handle(req: &Request, ctx: &Rc<Ctx>) -> Response {
    match req.method.as_str() {
        "GET" if req.target == "/info" => reply(
            req,
            200,
            Some(info(
                ctx.has_session.get().then_some(ctx.behaviour.display),
                &ctx.behaviour,
            )),
        ),
        "RECORD" => {
            let mut r = reply(req, 200, None);
            r.headers.set("Audio-Latency", "0");
            r
        }
        "POST" if req.target == "/feedback" => reply(
            req,
            200,
            Some(Plist::dict().with("streams", Plist::array(Vec::<Plist>::new()))),
        ),
        "TEARDOWN" | "SET_PARAMETER" => reply(req, 200, None),
        "POST" if req.target == "/pair-setup" || req.target == "/pair-verify" => {
            let mut raw = ctx.raw.borrow_mut();
            let out = raw.as_mut().and_then(|r| {
                if req.target == "/pair-setup" {
                    r.setup(&req.body)
                } else {
                    r.verify(&req.body)
                }
            });
            match out {
                Some(body) => {
                    if let Some(secret) = raw.as_ref().and_then(|r| r.verified.clone()) {
                        *ctx.secret.borrow_mut() = secret;
                    }
                    let mut r = reply(req, 200, None);
                    r.body = body;
                    r
                }
                None => reply(req, 470, None),
            }
        }
        "SETUP" => {
            let body = Plist::from_bytes(&req.body).unwrap();
            ctx.rec.borrow_mut().setup_bodies.push(body.clone());
            let stream = body
                .get("streams")
                .and_then(Plist::as_array)
                .and_then(|a| a.first())
                .cloned();
            let session_keys = body.get("sessionUUID").is_some();
            if session_keys && stream.is_none() {
                sleep(ctx.behaviour.answer_after).await;
                if let Some(s) = ctx.behaviour.refuse_session_setup {
                    return reply(req, s, None);
                }
            }
            let mut out = Plist::dict();
            if session_keys {
                ctx.has_session.set(true);
                out = out.with("eventPort", event_server(ctx) as i64).with(
                    "timingPeerInfo",
                    Plist::dict().with("ClockID", CLOCK_ID as i64),
                );
            }
            match stream
                .as_ref()
                .and_then(|s| s.get("type"))
                .and_then(Plist::as_i128)
            {
                Some(96) => {
                    let s = stream.unwrap();
                    let key = s
                        .get("shk")
                        .and_then(Plist::as_data)
                        .map(|k| k.try_into().unwrap());
                    ctx.audio_key.set(key);
                    let ctl_port = s
                        .get("streamConnections")
                        .and_then(|c| c.get("streamConnectionTypeRTCP"))
                        .and_then(|c| c.get("streamConnectionKeyPort"))
                        .and_then(Plist::as_i128)
                        .unwrap() as u16;
                    let (rtp, rtcp) = audio_server(ctx, ctl_port);
                    out = out.with(
                        "streams",
                        Plist::array([Plist::dict()
                            .with("type", 96i64)
                            .with("streamID", -5i64)
                            .with(
                                "streamConnections",
                                Plist::dict()
                                    .with(
                                        "streamConnectionTypeRTP",
                                        Plist::dict().with("streamConnectionKeyPort", rtp as i64),
                                    )
                                    .with(
                                        "streamConnectionTypeRTCP",
                                        Plist::dict().with("streamConnectionKeyPort", rtcp as i64),
                                    ),
                            )]),
                    );
                }
                Some(110) => {
                    let s = stream.unwrap();
                    let id = s
                        .get("streamConnectionID")
                        .and_then(Plist::as_i128)
                        .unwrap() as u64;
                    let shk: [u8; 16] = s
                        .get("shk")
                        .and_then(Plist::as_data)
                        .and_then(|k| k.try_into().ok())
                        .unwrap();
                    let port = data_server(ctx, id, shk);
                    out = out.with(
                        "streams",
                        Plist::array([Plist::dict()
                            .with("type", 110i64)
                            .with("dataPort", port as i64)]),
                    );
                }
                _ => {}
            }
            reply(req, 200, Some(out))
        }
        _ => reply(req, 404, None),
    }
}

fn event_server(ctx: &Rc<Ctx>) -> u16 {
    let (port, mut accepted) = ctx.host.listen(ctx.behaviour.address);
    let ctx = ctx.clone();
    spawn_local(async move {
        let Some(connection) = accepted.recv().await else {
            return;
        };
        let keys = ChannelKeys::events(&ctx.secret.borrow()).swapped();
        let keys = (!ctx.behaviour.legacy).then_some(&keys);
        let _ = send_events(&mut Link::new(connection.stream, keys), &ctx).await;
    });
    port
}

async fn send_events(link: &mut Link, ctx: &Ctx) -> crate::Result<()> {
    let update = info(Some(ctx.behaviour.display), &ctx.behaviour);
    let update = Plist::dict()
        .with("type", "updateInfo")
        .with("value", update);
    send_event(link, ctx, update, "1").await?;
    if ctx.behaviour.force_keyframe {
        let _ = ctx.video_arrived.subscribe().wait_for(|n| *n > 0).await;
        let keyframe = Plist::dict().with("type", "forceKeyFrame");
        send_event(link, ctx, keyframe, "2").await?;
    }
    link.read(Response::parse).await.map(drop)
}

async fn send_event(link: &mut Link, ctx: &Ctx, event: Plist, sequence: &str) -> crate::Result<()> {
    let request = Request::new("POST", "/command", Version::Rtsp10)
        .header("CSeq", sequence)
        .body("application/x-apple-binary-plist", event.to_bytes());
    link.write(&request.to_bytes()?).await?;
    let response = link.read(Response::parse).await?.unwrap();
    assert_eq!(
        (response.status, response.headers.get("CSeq")),
        (200, Some(sequence))
    );
    ctx.rec.borrow_mut().event_replies += 1;
    Ok(())
}

fn data_server(ctx: &Rc<Ctx>, stream_id: u64, shk: [u8; 16]) -> u16 {
    let (port, mut accepted) = ctx.host.listen(ctx.behaviour.address);
    let ctx = ctx.clone();
    spawn_local(async move {
        let Some(mut connection) = accepted.recv().await else {
            return;
        };
        let session = *ctx.generation.borrow();
        let (torn_down, mut vanished) = (*ctx.torn_down.borrow(), ctx.generation.subscribe());
        let mut teardown = ctx.torn_down.subscribe();
        tokio::select! {
            biased;
            _ = teardown.wait_for(|n| *n != torn_down) => {}
            _ = vanished.wait_for(|g| *g != session) => std::future::pending().await,
            () = receive_video(&mut connection, &ctx, stream_id, shk, session) => {}
            () = ended(ctx.behaviour.ends_after) => {}
        }
        let _ = connection.stream.shutdown().await;
    });
    port
}

async fn ended(after: Option<Duration>) {
    match after {
        Some(after) => sleep(after).await,
        None => std::future::pending().await,
    }
}

async fn receive_video(
    connection: &mut Connection,
    ctx: &Ctx,
    stream_id: u64,
    shk: [u8; 16],
    session: usize,
) {
    if ctx.behaviour.stall_data {
        return std::future::pending().await;
    }
    let cipher = ChaCha20Poly1305::new(&keys::video(&ctx.secret.borrow(), stream_id));
    let mut stream_cipher = ctx.behaviour.legacy.then(|| {
        let (key, iv) = keys::legacy_video(&shk, stream_id);
        AesCtr::new(&key, &iv)
    });
    let (mut frames, mut packets) = (0, 0);
    while ctx.behaviour.close_after_packets != Some(packets) {
        let mut header = [0; 128];
        if connection.stream.read_exact(&mut header).await.is_err() {
            return;
        }
        let len = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let mut payload = vec![0; len];
        if connection.stream.read_exact(&mut payload).await.is_err() {
            return;
        }
        if header[4] == 0 {
            match &mut stream_cipher {
                Some(cipher) => cipher.apply(&mut payload),
                None => {
                    let nonce = Nonce::count(frames);
                    payload = cipher.open(nonce, &header, &mut payload).unwrap().to_vec();
                }
            }
            frames += 1;
        }
        packets += 1;
        ctx.forget();
        ctx.rec.borrow_mut().video.push(VideoPacket {
            kind: header[4],
            idr: header[5] == 0x10,
            ts: u64::from_le_bytes(header[8..16].try_into().unwrap()),
            timeline: u64::from_le_bytes(header[40..48].try_into().unwrap()),
            payload,
            arrived: ctx.started.elapsed(),
            session,
        });
        ctx.video_arrived.send_modify(|n| *n += 1);
    }
}

fn audio_server(ctx: &Rc<Ctx>, sender_control: u16) -> (u16, u16) {
    let bind = || ctx.host.bind(ctx.behaviour.address, 0).unwrap();
    let (rtp, rtcp) = (bind(), bind());
    let ports = (rtp.port(), rtcp.port());
    let key = ctx.audio_key.get();
    assert_eq!(key.is_none(), ctx.behaviour.legacy);
    let cipher = key.map(|k| ChaCha20Poly1305::new(&k));
    let (ctx, control) = (ctx.clone(), ctx.clone());
    let requests = rtcp.clone();
    spawn_local(async move {
        let mut buffer = [0; 2048];
        while let Ok((len, from)) = rtp.receive(&mut buffer).await {
            let (header, body) = buffer[..len].split_at(12);
            let sequence = u16::from_be_bytes([header[2], header[3]]);
            let time = u32::from_be_bytes(header[4..8].try_into().unwrap());
            let redundant = header[1] == 97;
            assert!(!redundant || body[0] == 0x60);
            let body = &body[redundant as usize..];
            let payload = match &cipher {
                None => body.to_vec(),
                Some(cipher) => {
                    let (sealed, nonce) = body.split_at(body.len() - 8);
                    let nonce = Nonce::count(u64::from_le_bytes(nonce.try_into().unwrap()));
                    let mut sealed = sealed.to_vec();
                    cipher
                        .open(nonce, &header[4..], &mut sealed)
                        .unwrap()
                        .to_vec()
                }
            };
            let received = {
                ctx.forget();
                let mut rec = ctx.rec.borrow_mut();
                rec.audio.push((sequence, time, payload));
                rec.audio.len()
            };
            if ctx.behaviour.nack_after == Some(received) {
                let request = [0x80, 0xd5, 0, 9, 0, 1, 0, 2];
                let sender = SocketAddr::new(from.ip(), sender_control);
                requests.send(&request, sender).await.unwrap();
            }
        }
    });
    spawn_local(async move {
        let mut buffer = [0; 2048];
        while let Ok((len, _)) = rtcp.receive(&mut buffer).await {
            let packet = buffer[..len].to_vec();
            let mut rec = control.rec.borrow_mut();
            if packet[1] == 0xd6 {
                rec.retransmits.push(packet);
            } else {
                rec.sync.push(packet);
            }
        }
    });
    ports
}
