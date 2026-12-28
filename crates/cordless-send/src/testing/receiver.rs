use std::io::Read;
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::legacy::RawReceiver;
use super::net::Conn;
use super::pairing::{self, Config, ConnState, State};
use crate::airplay::keys::{self, ChannelKeys};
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
    pub(crate) strays: usize,
    pub(crate) event_replies: usize,
    pub(crate) teardown: bool,
    pub(crate) teardown_body: Option<(Option<String>, Vec<u8>)>,
}
#[derive(Debug, Clone)]
pub(crate) struct Behaviour {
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
    pub(crate) fairplay_bit: bool,
    pub(crate) manufacturer: Option<&'static str>,
    pub(crate) display: Display,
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
            fairplay_bit: false,
            manufacturer: None,
            display: Display::default(),
        }
    }
}

pub(crate) struct FakeReceiver {
    pub(crate) addr: SocketAddr,
    pub(crate) rec: Arc<Mutex<Recorded>>,
    ctx: Arc<Ctx>,
}

struct Ctx {
    rec: Arc<Mutex<Recorded>>,
    secret: Mutex<Vec<u8>>,
    pub(crate) peers: Mutex<State>,
    behaviour: Behaviour,
    audio_key: Mutex<Option<[u8; 32]>>,
    session: AtomicBool,
    close_data: Arc<AtomicBool>,
    raw: Mutex<Option<RawReceiver>>,
    generation: AtomicUsize,
    refusing: AtomicBool,
    deaf_until: Mutex<Option<Instant>>,
}

impl Ctx {
    fn gone(&self, generation: usize) -> bool {
        self.generation.load(Ordering::Acquire) != generation
    }
}

impl FakeReceiver {
    pub(crate) fn peers(&self) -> std::sync::MutexGuard<'_, State> {
        self.ctx.peers.lock().unwrap()
    }

    pub(crate) fn start(behaviour: Behaviour) -> FakeReceiver {
        let behaviour_raw = behaviour.raw_pairing;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let rec = Arc::new(Mutex::new(Recorded::default()));
        let ctx = Arc::new(Ctx {
            rec: rec.clone(),
            secret: Mutex::default(),
            peers: Mutex::default(),
            behaviour,
            audio_key: Mutex::new(None),
            session: AtomicBool::new(false),
            close_data: Arc::new(AtomicBool::new(false)),
            raw: Mutex::new(behaviour_raw.map(RawReceiver::new)),
            generation: AtomicUsize::new(0),
            refusing: AtomicBool::new(false),
            deaf_until: Mutex::new(None),
        });
        let accept = ctx.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                if accept.refusing.load(Ordering::Acquire) {
                    continue;
                }
                let ctx = accept.clone();
                thread::spawn(move || {
                    let _ = serve(stream, &ctx);
                });
            }
        });
        FakeReceiver { addr, rec, ctx }
    }
    pub(crate) fn vanish(&self) {
        self.ctx.generation.fetch_add(1, Ordering::AcqRel);
    }
    pub(crate) fn set_refusing(&self, refusing: bool) {
        self.ctx.refusing.store(refusing, Ordering::Release);
    }

    pub(crate) fn rec(&self) -> std::sync::MutexGuard<'_, Recorded> {
        self.rec.lock().unwrap()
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

fn serve(stream: TcpStream, ctx: &Arc<Ctx>) -> std::io::Result<()> {
    let generation = ctx.generation.load(Ordering::Acquire);
    let mut conn = Conn::new(stream);
    let mut state = ConnState::default();
    loop {
        let req = conn.read_request()?;
        if ctx.gone(generation) {
            return Ok(());
        }
        ctx.rec
            .lock()
            .unwrap()
            .requests
            .push(format!("{} {}", req.method, req.target));

        if ctx.behaviour.hang_feedback && req.target == "/feedback" {
            thread::sleep(Duration::from_secs(40));
            return Ok(());
        }
        if req.method == "TEARDOWN" {
            let mut rec = ctx.rec.lock().unwrap();
            rec.teardown = true;
            let ct = req.headers.get("content-type").map(str::to_owned);
            rec.teardown_body = Some((ct, req.body.clone()));
            drop(rec);
            ctx.close_data.store(true, Ordering::Release);
            if ctx.behaviour.teardown_eof {
                return Ok(());
            }
        }
        if ctx
            .deaf_until
            .lock()
            .unwrap()
            .is_some_and(|t| Instant::now() < t)
        {
            continue;
        }
        if req.target.starts_with("/pair-") && ctx.behaviour.raw_pairing.is_none() {
            let config = &ctx.behaviour.pairing;
            let (response, secret) = pairing::handle(&req, &mut state, &ctx.peers, config);
            conn.respond(&response)?;
            if let Some(secret) = secret {
                conn.encrypt(&ChannelKeys::control(&secret).swapped());
                *ctx.secret.lock().unwrap() = secret;
            }
            continue;
        }
        let mut resp = match req.headers.get("User-Agent") {
            Some(_) => handle(&req, ctx),
            None => reply(&req, 403, None),
        };
        if ctx.behaviour.no_timing_headers
            || (ctx.behaviour.no_setup_timing_headers && req.method == "SETUP")
        {
            resp.headers.remove("X-Apple-RequestReceivedTimestamp");
            resp.headers.remove("X-Apple-ProcessingTime");
        }
        conn.respond(&resp)?;
        if let Some(d) = ctx.behaviour.deaf_after_ptp {
            let ptp_session = req.method == "SETUP"
                && Plist::from_bytes(&req.body)
                    .is_ok_and(|b| b.get("timingProtocol").and_then(Plist::as_str) == Some("PTP"));
            if ptp_session {
                *ctx.deaf_until.lock().unwrap() = Some(Instant::now() + d);
            }
        }
    }
}

fn handle(req: &Request, ctx: &Arc<Ctx>) -> Response {
    match req.method.as_str() {
        "GET" if req.target == "/info" => reply(
            req,
            200,
            Some(info(
                ctx.session
                    .load(Ordering::Acquire)
                    .then_some(ctx.behaviour.display),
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
            let mut raw = ctx.raw.lock().unwrap();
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
                        *ctx.secret.lock().unwrap() = secret;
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
            ctx.rec.lock().unwrap().setup_bodies.push(body.clone());
            let stream = body
                .get("streams")
                .and_then(Plist::as_array)
                .and_then(|a| a.first())
                .cloned();
            let session_keys = body.get("sessionUUID").is_some();
            if session_keys && stream.is_none() {
                thread::sleep(ctx.behaviour.answer_after);
                if let Some(s) = ctx.behaviour.refuse_session_setup {
                    return reply(req, s, None);
                }
            }
            let mut out = Plist::dict();
            if session_keys {
                ctx.session.store(true, Ordering::Release);
                ctx.close_data.store(false, Ordering::Release);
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
                    *ctx.audio_key.lock().unwrap() = s
                        .get("shk")
                        .and_then(Plist::as_data)
                        .map(|k| k.try_into().unwrap());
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

fn event_server(ctx: &Arc<Ctx>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let ctx = ctx.clone();
    thread::spawn(move || {
        let Ok((s, _)) = l.accept() else { return };
        let mut conn = Conn::new(s);
        if !ctx.behaviour.legacy {
            let secret = ctx.secret.lock().unwrap().clone();
            conn.encrypt(&ChannelKeys::events(&secret).swapped());
        }
        run_events(&mut conn, &ctx);
    });
    port
}

fn run_events(conn: &mut Conn, ctx: &Ctx) {
    {
        let body = Plist::dict()
            .with("type", "updateInfo")
            .with("value", info(Some(ctx.behaviour.display), &ctx.behaviour))
            .to_bytes();
        let req = Request::new("POST", "/command", Version::Rtsp10)
            .header("CSeq", "1")
            .body("application/x-apple-binary-plist", body);
        if conn.request(&req).is_ok_and(|r| r.status == 200) {
            ctx.rec.lock().unwrap().event_replies += 1;
        }
        if ctx.behaviour.force_keyframe {
            while ctx.rec.lock().unwrap().video.is_empty() {
                thread::sleep(Duration::from_millis(5));
            }
            let body = Plist::dict().with("type", "forceKeyFrame").to_bytes();
            let req = Request::new("POST", "/command", Version::Rtsp10)
                .header("CSeq", "2")
                .body("application/x-apple-binary-plist", body);
            if conn.request(&req).is_ok_and(|r| r.status == 200) {
                ctx.rec.lock().unwrap().event_replies += 1;
            }
        }
        let _ = conn.read_request();
    }
}

fn data_server(ctx: &Arc<Ctx>, stream_id: u64, shk: [u8; 16]) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let ctx = ctx.clone();
    let generation = ctx.generation.load(Ordering::Acquire);
    thread::spawn(move || {
        let Ok((mut s, _)) = l.accept() else { return };
        if ctx.behaviour.stall_data {
            while !ctx.close_data.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(20));
            }
            return;
        }
        s.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let key = keys::video(&ctx.secret.lock().unwrap(), stream_id);
        let cipher = ChaCha20Poly1305::new(&key);
        let mut ctr = ctx.behaviour.legacy.then(|| {
            let (key, iv) = keys::legacy_video(&shk, stream_id);
            AesCtr::new(&key, &iv)
        });
        let mut counter = 0u64;
        let mut n = 0usize;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 65536];
        loop {
            if ctx.gone(generation) {
                let _ = s.set_read_timeout(Some(Duration::from_millis(100)));
                for _ in 0..200 {
                    thread::sleep(Duration::from_millis(100));
                    if s.peek(&mut [0u8; 1]).is_ok_and(|n| n == 0) {
                        break;
                    }
                }
                return;
            }
            if ctx.close_data.load(Ordering::Acquire)
                || ctx.behaviour.close_after_packets.is_some_and(|c| n >= c)
            {
                return;
            }
            match s.read(&mut chunk) {
                Ok(0) => return,
                Ok(k) => buf.extend_from_slice(&chunk[..k]),
                Err(_) => continue,
            }
            while buf.len() >= 128 {
                let len = u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize;
                if buf.len() < 128 + len {
                    break;
                }
                let header: Vec<u8> = buf[..128].to_vec();
                let mut payload = buf[128..128 + len].to_vec();
                buf.drain(..128 + len);
                if let (0, Some(ctr)) = (header[4], ctr.as_mut()) {
                    ctr.apply(&mut payload);
                } else if header[4] == 0 {
                    let pt = cipher
                        .open(Nonce::count(counter), &header, &mut payload)
                        .expect("video frame authenticates")
                        .to_vec();
                    counter += 1;
                    payload = pt;
                }
                ctx.rec.lock().unwrap().video.push(VideoPacket {
                    kind: header[4],
                    idr: header[5] == 0x10,
                    ts: u64::from_le_bytes(header[8..16].try_into().unwrap()),
                    timeline: u64::from_le_bytes(header[40..48].try_into().unwrap()),
                    payload,
                    session: generation,
                });
                n += 1;
            }
        }
    });
    port
}

fn audio_server(ctx: &Arc<Ctx>, sender_control: u16) -> (u16, u16) {
    let rtp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let rtcp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let ports = (
        rtp.local_addr().unwrap().port(),
        rtcp.local_addr().unwrap().port(),
    );
    let key = *ctx.audio_key.lock().unwrap();
    assert_eq!(key.is_none(), ctx.behaviour.legacy, "shk iff HAP");
    {
        let ctx = ctx.clone();
        let rtcp = rtcp.try_clone().unwrap();
        thread::spawn(move || {
            let cipher = key.map(|k| ChaCha20Poly1305::new(&k));
            let mut buf = [0u8; 2048];
            let mut n = 0usize;
            let mut sender = None;
            while let Ok((len, from)) = rtp.recv_from(&mut buf) {
                let p = &buf[..len];
                if sender.is_some_and(|s| s != from) || len < 21 {
                    ctx.rec.lock().unwrap().strays += 1;
                    continue;
                }
                let seq = u16::from_be_bytes([p[2], p[3]]);
                let ts = u32::from_be_bytes(p[4..8].try_into().unwrap());
                let clear = if p[1] == 97 { 1 } else { 0 };
                assert!(clear == 0 || p[12] == 0x60, "no redundant blocks expected");
                let body = &p[12 + clear..];
                let pt = match &cipher {
                    Some(c) => {
                        let opened = body.len().checked_sub(8).ok_or(()).and_then(|tag| {
                            let nonce = u64::from_le_bytes(body[tag..].try_into().unwrap());
                            c.open(Nonce::count(nonce), &p[4..12], &mut body[..tag].to_vec())
                                .map(|p| p.to_vec())
                                .map_err(|_| ())
                        });
                        match (opened, sender) {
                            (Ok(pt), _) => {
                                sender = Some(from);
                                pt
                            }
                            (Err(()), Some(_)) => panic!("audio packet does not authenticate"),
                            (Err(()), None) => {
                                ctx.rec.lock().unwrap().strays += 1;
                                continue;
                            }
                        }
                    }
                    None => body.to_vec(),
                };
                ctx.rec.lock().unwrap().audio.push((seq, ts, pt));
                n += 1;
                if ctx.behaviour.nack_after == Some(n) {
                    let req = [0x80, 0xd5, 0, 9, 0, 1, 0, 2];
                    let _ = rtcp.send_to(&req, ("127.0.0.1", sender_control));
                }
            }
        });
    }
    {
        let ctx = ctx.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 2048];
            while let Ok((len, from)) = rtcp.recv_from(&mut buf) {
                if from.port() != sender_control {
                    ctx.rec.lock().unwrap().strays += 1;
                    continue;
                }
                let p = buf[..len].to_vec();
                let mut r = ctx.rec.lock().unwrap();
                if p[1] == 0xd6 {
                    r.retransmits.push(p);
                } else {
                    r.sync.push(p);
                }
            }
        });
    }
    ports
}
