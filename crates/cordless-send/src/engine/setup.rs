use std::cell::Cell;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::rc::Rc;
use std::time::Duration;

use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::Notify;
use tokio::task::JoinSet;
use tokio::time::timeout;
use tvpipe_fairplay::FpSession;

use super::control::{check, request, Control, REQUEST_TIMEOUT};
use super::link::{self, Link};
use super::now;
use crate::airplay::audio::Redundancy;
use crate::airplay::events::Event;
use crate::airplay::features::Feature;
use crate::airplay::info::{Info, Version};
use crate::airplay::keys::{self, AesKey, ChannelKeys};
use crate::airplay::pairing::uuid;
use crate::airplay::quirks::{self, Latency};
use crate::airplay::reports::Report;
use crate::airplay::setup::{
    video_port, with_stream, AudioLayout, AudioPorts, AudioRequest, SessionRequest,
    SessionResponse, Timing, VideoRequest,
};
use crate::airplay::stream::{AudioStream, VideoStream};
use crate::airplay::time::{timing_reply, timing_request, Timeline, Timestamp};
use crate::airplay::{audio, video};
use crate::error::{Error, ErrorKind, Result};
use crate::system::crypto::Key;
use crate::system::random::Random;
use crate::wire::plist::Plist;
use crate::wire::rtsp::{Request, Response};

const PLIST: &str = "application/x-apple-binary-plist";
const PARAMETERS: &str = "text/parameters";

const SHORT_TIMEOUT: Duration = Duration::from_secs(3);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
// TEARDOWN has an empty dictionary as its body: LG TVs restart their AirPlay service
// without one.
const TEARDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const TIMELINE_TIMEOUT: Duration = Duration::from_secs(2);

// A receiver that refuses a session after this long was asking its user.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);
const MIN_APPROVAL: Duration = Duration::from_millis(1500);

// Statuses that mean the request order or layout is not supported.
const TRY_STREAM_FIRST: [u16; 6] = [400, 405, 406, 415, 455, 501];
const TRY_OTHER_LAYOUT: [u16; 5] = [400, 406, 415, 455, 501];
const RECORD_LATER: u16 = 455;

// Apple senders use consecutive ports for timing, control and audio data.
const PORT_ATTEMPTS: usize = 16;

const TIMING_REQUESTS: u16 = 3;
const TIMING_REQUEST_GAP: Duration = Duration::from_millis(100);

const HOME_ACCESS: &str = "in the Home app, under Home Settings > Speakers & TV, set Allow \
    Speaker & TV Access to \"Anyone On the Same Network\"";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReceiverKey {
    pub(crate) device_id: String,
    pub(crate) source_version: String,
}

#[derive(Debug)]
pub(crate) enum SetupError {
    Ptp {
        receiver: Option<ReceiverKey>,
        name: String,
    },
    Other(Error),
}

impl<E: Into<Error>> From<E> for SetupError {
    fn from(e: E) -> SetupError {
        SetupError::Other(e.into())
    }
}

#[derive(Clone, Copy)]
struct FairPlay {
    key: AesKey,
    iv: AesKey,
    wrapped: [u8; 72],
}

pub(crate) struct Sockets {
    timing: UdpSocket,
    pub(crate) control: UdpSocket,
    pub(crate) data: UdpSocket,
}

impl Sockets {
    async fn bind(local: IpAddr) -> Result<Sockets> {
        let any: IpAddr = match local {
            IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
            IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
        };
        for _ in 0..PORT_ATTEMPTS {
            let timing = UdpSocket::bind((any, 0)).await?;
            let Some(last) = timing.local_addr()?.port().checked_add(2) else {
                continue;
            };
            let control = UdpSocket::bind((any, last - 1)).await;
            let data = UdpSocket::bind((any, last)).await;
            if let (Ok(control), Ok(data)) = (control, data) {
                return Ok(Sockets {
                    timing,
                    control,
                    data,
                });
            }
        }
        Ok(Sockets {
            timing: UdpSocket::bind((any, 0)).await?,
            control: UdpSocket::bind((any, 0)).await?,
            data: UdpSocket::bind((any, 0)).await?,
        })
    }
}

pub(crate) struct Shared {
    pub(crate) timeline: Cell<Timeline>,
    timeline_changed: Notify,
    pub(crate) keyframe_requested: Notify,
}

pub(crate) struct Streams {
    pub(crate) video: VideoStream,
    pub(crate) data: TcpStream,
    pub(crate) audio: Option<(AudioStream, AudioPorts)>,
}

pub(crate) struct Offer<'a> {
    pub(crate) name: &'a str,
    pub(crate) sound: bool,
    pub(crate) ptp: bool,
    pub(crate) ptp_failed: &'a dyn Fn(&ReceiverKey) -> bool,
}

pub(crate) struct Live {
    pub(crate) control: Control,
    pub(crate) peer: SocketAddr,
    pub(crate) sockets: Rc<Sockets>,
    pub(crate) shared: Rc<Shared>,
    pub(crate) info: Info,
    pub(crate) latency: Latency,
    secret: Vec<u8>,
    hap: bool,
    fairplay: Option<FairPlay>,
    version: Option<Version>,
    session_id: String,
    audio_id: u64,
    video_id: u64,
    audio_key: Option<Key>,
    legacy_key: (AesKey, AesKey),
    media_data_seed: Option<u64>,
    audio_ports: Option<AudioPorts>,
    sound: bool,
    recording: bool,
    has_events: bool,
    background: JoinSet<()>,
}

fn stream_id(random: &mut dyn Random) -> Result<u64> {
    Ok(u64::from_le_bytes(random.bytes()?) >> 1 | 1)
}

fn device_id(random: &mut dyn Random) -> Result<String> {
    let [_, b, c, d, e, f] = random.bytes()?;
    Ok(format!("02:{b:02X}:{c:02X}:{d:02X}:{e:02X}:{f:02X}"))
}

fn plist(response: &Response) -> Result<Plist> {
    if response.body.is_empty() {
        return Ok(Plist::dict());
    }
    Ok(Plist::from_bytes(&response.body)?)
}

impl Live {
    pub(crate) async fn establish(
        mut control: Control,
        secret: Vec<u8>,
        hap: bool,
        offer: &Offer<'_>,
        random: &mut dyn Random,
    ) -> std::result::Result<Live, SetupError> {
        let (local, peer) = control.addresses()?;
        let response = control
            .send(request("GET", "/info"), REQUEST_TIMEOUT)
            .await?;
        let response = check(response, "receiver information")?;
        let info = Info::from_bytes(&response.body)?;
        let source_version = info.source_version_or(response.headers.get("Server"));
        let version = source_version.as_deref().and_then(Version::parse);
        debug!(
            "receiver {:?} {:?}, features {:#x}, version {source_version:?}",
            info.name, info.model, info.features.0
        );
        if offer.sound && !info.accepts_alac() {
            let message = "the receiver does not accept ALAC audio";
            return Err(Error::new(ErrorKind::Unsupported, message).into());
        }
        let fairplay = if info.features.has(Feature::FairPlay) {
            fairplay(&mut control, &secret, random).await?
        } else {
            None
        };
        let receiver = info.device_id.clone().map(|device_id| ReceiverKey {
            device_id,
            source_version: source_version.unwrap_or_default(),
        });
        let ptp = offer.ptp
            && hap
            && quirks::supports_ptp(&info, version)
            && Timestamp::from_headers(&response.headers).is_some()
            && !receiver.as_ref().is_some_and(offer.ptp_failed);
        let latency = Latency::of(&info, offer.sound);
        let media_data = hap
            && offer.sound
            && latency == Latency::DEFAULT
            && quirks::supports_media_data_control(&info, version);
        let mut live = Live {
            sockets: Rc::new(Sockets::bind(local.ip()).await?),
            shared: Rc::new(Shared {
                timeline: Cell::new(Timeline::ntp(now())),
                timeline_changed: Notify::new(),
                keyframe_requested: Notify::new(),
            }),
            session_id: uuid(random)?,
            audio_id: stream_id(random)?,
            video_id: stream_id(random)?,
            audio_key: if hap { Some(random.bytes()?) } else { None },
            legacy_key: (random.bytes()?, random.bytes()?),
            media_data_seed: if media_data {
                Some(u64::from_le_bytes(random.bytes()?))
            } else {
                None
            },
            audio_ports: None,
            sound: offer.sound,
            recording: false,
            has_events: false,
            background: JoinSet::new(),
            control,
            peer,
            info,
            latency,
            secret,
            hap,
            fairplay,
            version,
        };
        let timing = if ptp {
            Timing::Ptp {
                peer_id: uuid(random)?,
                address: local.ip().to_string(),
            }
        } else {
            live.answer_timing_requests();
            Timing::Ntp {
                port: live.sockets.timing.local_addr()?.port(),
            }
        };
        let session = SessionRequest {
            device_id: device_id(random)?,
            session_id: live.session_id.clone(),
            name: offer.name.to_owned(),
            timing,
            fairplay: fairplay
                .filter(|_| !hap)
                .map(|f| (f.wrapped.to_vec(), f.iv)),
        };
        match live.set_up(&session, ptp).await {
            Ok(()) => Ok(live),
            Err(e) => {
                live.teardown().await;
                Err(match e {
                    SetupError::Ptp { name, .. } => SetupError::Ptp { receiver, name },
                    other => other,
                })
            }
        }
    }

    fn uri(&self, stream: u64) -> String {
        format!("rtsp://{}/{stream}", self.peer)
    }

    fn name(&self) -> String {
        let name = self.info.name.clone();
        name.unwrap_or_else(|| "the receiver".into())
    }

    fn answer_timing_requests(&mut self) {
        let (sockets, shared, peer) = (self.sockets.clone(), self.shared.clone(), self.peer.ip());
        self.background.spawn_local(async move {
            let mut buffer = [0; 128];
            loop {
                let Ok((len, from)) = sockets.timing.recv_from(&mut buffer).await else {
                    continue;
                };
                let received = shared.timeline.get().at(now());
                if from.ip() != peer {
                    continue;
                }
                let sent = shared.timeline.get().at(now());
                if let Some(reply) = timing_reply(&buffer[..len], received, sent) {
                    let _ = sockets.timing.send_to(&reply, from).await;
                }
            }
        });
    }

    fn send_timing_requests(&mut self, port: u16) {
        let (sockets, shared) = (self.sockets.clone(), self.shared.clone());
        let to = SocketAddr::new(self.peer.ip(), port);
        self.background.spawn_local(async move {
            let mut timer = tokio::time::interval(TIMING_REQUEST_GAP);
            for sequence in 1..=TIMING_REQUESTS {
                timer.tick().await;
                let request = timing_request(sequence, shared.timeline.get().at(now()));
                let _ = sockets.timing.send_to(&request, to).await;
            }
        });
    }

    async fn serve_events(&mut self, port: Option<u16>) {
        let Some(port) = port.filter(|_| !self.has_events) else {
            return;
        };
        let addr = SocketAddr::new(self.peer.ip(), port);
        let stream = match link::connect(addr, SHORT_TIMEOUT).await {
            Ok(stream) => stream,
            Err(e) => return warn!("no event connection: {e}"),
        };
        self.has_events = true;
        let keys = self.hap.then(|| ChannelKeys::events(&self.secret));
        let mut link = Link::new(stream, keys.as_ref());
        let shared = self.shared.clone();
        self.background.spawn_local(async move {
            if let Err(e) = events(&mut link, &shared).await {
                warn!("event connection: {e}");
            }
        });
    }

    async fn plist_request(
        &mut self,
        method: &str,
        uri: &str,
        body: &Plist,
        limit: Duration,
    ) -> Result<Response> {
        let request = request(method, uri).body(PLIST, body.to_bytes());
        self.control.send(request, limit).await
    }

    async fn set_up(
        &mut self,
        session: &SessionRequest,
        ptp: bool,
    ) -> std::result::Result<(), SetupError> {
        let layout = if self.info.features.has(Feature::StreamConnections) {
            AudioLayout::StreamConnections
        } else {
            AudioLayout::Ports
        };
        let uri = self.uri(self.audio_id);
        let asked = now();
        let body = session.to_plist_without_streams();
        let response = self
            .plist_request("SETUP", &uri, &body, APPROVAL_TIMEOUT)
            .await;
        let waited = now() - asked;
        let mut response = match response {
            Ok(r) if r.is_success() || waited < MIN_APPROVAL => r,
            Err(e) if waited < APPROVAL_TIMEOUT => return Err(e.into()),
            _ => {
                let message = format!("the session was not accepted on {}", self.name());
                return Err(Error::new(ErrorKind::NotAccepted, message).into());
            }
        };
        let stream_first = TRY_STREAM_FIRST.contains(&response.status);
        if stream_first {
            debug!("session refused, sending it with the audio stream");
            response = self.set_up_audio(layout, session.to_plist()).await?;
            if ptp && TRY_OTHER_LAYOUT.contains(&response.status) {
                return Err(self.ptp_failed());
            }
        }
        if let Some(e) = self.refusal(response.status) {
            return Err(e.into());
        }
        let received = now();
        let response = check(response, "session setup")?;
        let body = plist(&response)?;
        let answer = SessionResponse::parse(&body);
        if ptp {
            let Some(time) = Timestamp::from_headers(&response.headers) else {
                return Err(self.ptp_failed());
            };
            let id = answer.clock_id.unwrap_or_default();
            self.shared.timeline.set(Timeline::ptp(received, time, id));
        }
        self.serve_events(answer.event_port).await;
        if ptp && answer.clock_id.is_none() {
            let changed = self.shared.timeline_changed.notified();
            let follows = answer.clock_id_follows && self.has_events;
            if !follows || timeout(TIMELINE_TIMEOUT, changed).await.is_err() {
                return Err(self.ptp_failed());
            }
        }
        if let Some(port) = answer.timing_port.filter(|_| !ptp) {
            self.send_timing_requests(port);
        }
        match &answer.info {
            Some(info) => self.info = Info::from_plist(info)?,
            None => self.refresh_info().await?,
        }
        debug!("{:?}", self.info.screen);
        self.recording = answer.skip_record;
        if stream_first {
            self.audio_ports = AudioPorts::parse(&body);
            return Ok(());
        }
        if self.sound && !self.recording {
            let response = self.record().await?;
            if response.status != RECORD_LATER {
                check(response, "recording")?;
                self.recording = true;
            }
        }
        let response = self.set_up_audio(layout, Plist::dict()).await?;
        let body = plist(&check(response, "audio setup")?)?;
        self.audio_ports = AudioPorts::parse(&body);
        self.serve_events(SessionResponse::parse(&body).event_port)
            .await;
        Ok(())
    }

    fn ptp_failed(&self) -> SetupError {
        SetupError::Ptp {
            receiver: None,
            name: self.name(),
        }
    }

    fn refusal(&self, status: u16) -> Option<Error> {
        let name = self.name();
        match status {
            401 => Some(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "{name} requires its password for every session, which is not supported; \
                     turn off Require Password in its AirPlay settings"
                ),
            )),
            403 => Some(Error::new(
                ErrorKind::NotAllowed,
                format!(
                    "{name} refused the session; if it belongs to an Apple Home, {HOME_ACCESS}"
                ),
            )),
            _ => None,
        }
    }

    async fn set_up_audio(&mut self, layout: AudioLayout, session: Plist) -> Result<Response> {
        let stream = AudioRequest {
            stream_id: self.audio_id,
            min_latency: self.latency.min_audio_samples(&self.info),
            max_latency: self.latency.audio_samples(),
            key: self.audio_key,
            control_port: self.sockets.control.local_addr()?.port(),
            media_data_seed: self.media_data_seed,
        };
        let uri = self.uri(self.audio_id);
        let body = |layout| with_stream(session.clone(), stream.to_plist(layout));
        let response = self
            .plist_request("SETUP", &uri, &body(layout), REQUEST_TIMEOUT)
            .await?;
        let ptp_session = session.get("timingPeerInfo").is_some();
        if ptp_session || !TRY_OTHER_LAYOUT.contains(&response.status) {
            return Ok(response);
        }
        let body = body(layout.other());
        self.plist_request("SETUP", &uri, &body, REQUEST_TIMEOUT)
            .await
    }

    async fn record(&mut self) -> Result<Response> {
        let request = request("RECORD", &self.uri(self.audio_id))
            .header("Session", self.session_id.as_str())
            .header("Range", "npt=0-")
            .header("RTP-Info", "seq=0;rtptime=0");
        self.control.send(request, REQUEST_TIMEOUT).await
    }

    async fn refresh_info(&mut self) -> Result<()> {
        let response = self
            .control
            .send(request("GET", "/info"), SHORT_TIMEOUT)
            .await?;
        if response.is_success() {
            self.info = Info::from_bytes(&response.body)?;
        }
        Ok(())
    }

    pub(crate) async fn start_streams(&mut self) -> Result<Streams> {
        let (key, iv) = match (&self.fairplay, self.hap) {
            (Some(f), _) => (f.key, f.iv),
            (None, false) => self.legacy_key,
            (None, true) => {
                let keys = ChannelKeys::control(&self.secret);
                let half = |k: Key| *k.first_chunk().expect("a key has 32 bytes");
                (half(keys.write), half(keys.read))
            }
        };
        let stream = VideoRequest {
            stream_id: self.video_id,
            latency_ms: self.latency.video_ms,
            key,
            iv,
        };
        let body = with_stream(Plist::dict(), stream.to_plist());
        let uri = self.uri(self.video_id);
        let response = self
            .plist_request("SETUP", &uri, &body, REQUEST_TIMEOUT)
            .await?;
        let body = plist(&check(response, "video setup")?)?;
        let port = video_port(&body).ok_or(Error::protocol("no video port in the response"))?;
        self.serve_events(SessionResponse::parse(&body).event_port)
            .await;
        let ip = self.peer.ip();
        let data = link::connect(SocketAddr::new(ip, port), CONNECT_TIMEOUT).await?;
        self.read_reports().await;
        self.start_playback().await?;

        let cipher = if self.hap {
            video::Cipher::chacha(&keys::video(&self.secret, self.video_id))
        } else {
            video::Cipher::aes_ctr(keys::legacy_video(&key, self.video_id))
        };
        Ok(Streams {
            video: VideoStream::new(cipher, self.latency),
            data,
            audio: self.audio_stream().await?,
        })
    }

    async fn audio_stream(&self) -> Result<Option<(AudioStream, AudioPorts)>> {
        let Some(ports) = self.audio_ports.filter(|_| self.sound) else {
            return Ok(None);
        };
        let to = SocketAddr::new(self.peer.ip(), ports.rtp);
        self.sockets.data.connect(to).await?;
        let cipher = match (&self.audio_key, &self.fairplay) {
            (Some(key), _) => audio::Cipher::chacha(key),
            (None, Some(f)) => audio::Cipher::AesCbc {
                key: f.key,
                iv: f.iv,
            },
            (None, None) => audio::Cipher::None,
        };
        let redundancy = if self.info.features.has(Feature::Rfc2198) {
            Redundancy::Rfc2198
        } else {
            Redundancy::Repeat
        };
        let stream = AudioStream::new(cipher, redundancy, self.latency);
        Ok(Some((stream, ports)))
    }

    async fn read_reports(&mut self) {
        let port = self.audio_ports.and_then(|p| p.media_data);
        let (Some(seed), Some(port)) = (self.media_data_seed, port) else {
            return;
        };
        let addr = SocketAddr::new(self.peer.ip(), port);
        let stream = match link::connect(addr, SHORT_TIMEOUT).await {
            Ok(stream) => stream,
            Err(e) => return debug!("no report connection: {e}"),
        };
        let keys = ChannelKeys::media_data(&self.secret, seed);
        let mut link = Link::new(stream, Some(&keys));
        self.background.spawn_local(async move {
            while let Ok(Some(report)) = link.read(Report::parse).await {
                debug!("receiver report: {}", report.summary());
                if let Some(reply) = report.reply() {
                    if link.write(&reply).await.is_err() {
                        return;
                    }
                }
            }
        });
    }

    async fn start_playback(&mut self) -> Result<()> {
        let uri = self.uri(self.audio_id);
        let parameter = |method, body: Vec<u8>| request(method, &uri).body(PARAMETERS, body);
        let mut volume = self.info.volume;
        if self.sound && quirks::should_query_volume(&self.info, self.version) {
            let query = parameter("GET_PARAMETER", b"volume\r\n".to_vec());
            let response = self.control.send(query, SHORT_TIMEOUT).await?;
            if response.is_success() {
                volume = quirks::parse_volume(&response.body);
            }
        }
        if !self.recording {
            check(self.record().await?, "recording")?;
            self.recording = true;
        }
        let volume = quirks::initial_volume(&self.info, volume).filter(|_| self.sound);
        if let Some(volume) = volume {
            let set: Request = parameter("SET_PARAMETER", quirks::volume_body(volume));
            let response = self.control.send(set, REQUEST_TIMEOUT).await?;
            debug!("volume {volume}: {}", response.status);
        }
        Ok(())
    }

    pub(crate) async fn teardown(&mut self) {
        let uri = self.uri(self.audio_id);
        let result = self
            .plist_request("TEARDOWN", &uri, &Plist::dict(), TEARDOWN_TIMEOUT)
            .await;
        if let Err(e) = result {
            debug!("teardown: {e}");
        }
        self.background.abort_all();
    }
}

async fn events(link: &mut Link, shared: &Shared) -> Result<()> {
    while let Some(request) = link.read(Request::parse).await? {
        let mut response = Response::new(request.version, 200, "OK");
        if let Some(sequence) = request.headers.get("CSeq") {
            response.headers.set("CSeq", sequence);
        }
        link.write(&response.to_bytes()?).await?;
        if request.body.is_empty() {
            continue;
        }
        let event = Event::from_command(&request.body)?;
        debug!("event: {event:?}");
        match event {
            Event::Timeline(id) => {
                let mut timeline = shared.timeline.get();
                timeline.set_id(id);
                shared.timeline.set(timeline);
                shared.timeline_changed.notify_one();
            }
            Event::Keyframe => shared.keyframe_requested.notify_one(),
            Event::Other(_) => {}
        }
    }
    Ok(())
}

// `X-Apple-ET` value for FairPlay SAP.
const FAIRPLAY_TYPE: &str = "32";

async fn fairplay(
    control: &mut Control,
    secret: &[u8],
    random: &mut dyn Random,
) -> Result<Option<FairPlay>> {
    let failed = |e: tvpipe_fairplay::Error| Error::new(ErrorKind::Other, e.to_string());
    let post = |body: Vec<u8>| {
        request("POST", "/fp-setup")
            .header("X-Apple-ET", FAIRPLAY_TYPE)
            .body("application/octet-stream", body)
    };
    let mut session = FpSession::with_entropy(&random.bytes()?);
    let m2 = control
        .send(post(session.m1().to_vec()), REQUEST_TIMEOUT)
        .await?;
    if m2.status == 404 {
        return Ok(None);
    }
    let m3 = session.m3(&check(m2, "FairPlay")?.body).map_err(failed)?;
    let m4 = control.send(post(m3.to_vec()), REQUEST_TIMEOUT).await?;
    if m4.status == 404 {
        return Ok(None);
    }
    session
        .check_m4(&check(m4, "FairPlay")?.body)
        .map_err(failed)?;
    let key = random.bytes()?;
    let mask = random.bytes()?;
    Ok(Some(FairPlay {
        key: keys::stream_key(&key, secret),
        iv: random.bytes()?,
        wrapped: session.wrap_key_with_mask(&key, &mask).map_err(failed)?,
    }))
}
