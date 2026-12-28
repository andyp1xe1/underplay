use super::audio::{FRAME_SAMPLES, SAMPLE_RATE};
use super::keys::AesKey;
use crate::system::crypto::Key;
use crate::wire::plist::{Dict, Plist};

const SOURCE_VERSION: &str = "980.71.1";
const OS_BUILD_VERSION: &str = "13F69";
const MODEL: &str = "Linux";

const FAIRPLAY: i64 = 32;
const AUDIO_STREAM: i64 = 96;
const VIDEO_STREAM: i64 = 110;
const COMPRESSION_ALAC: i64 = 2;
const FORMAT_ALAC: i64 = 1 << 18;
const TIMESTAMPS: [&str; 5] = ["SubSu", "BePxT", "AfPxT", "BefEn", "EmEnc"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Timing {
    Ptp { peer_id: String, address: String },
    Ntp { port: u16 },
}

#[derive(Debug, Clone)]
pub(crate) struct SessionRequest {
    pub(crate) device_id: String,
    pub(crate) session_id: String,
    pub(crate) name: String,
    pub(crate) timing: Timing,
    pub(crate) fairplay: Option<(Vec<u8>, AesKey)>,
}

impl SessionRequest {
    pub(crate) fn to_plist(&self) -> Plist {
        let text = |s: &String| Plist::from(s.as_str());
        let d = Plist::dict()
            .with("deviceID", text(&self.device_id))
            .with("macAddress", text(&self.device_id))
            .with("sessionUUID", text(&self.session_id))
            .with("sourceVersion", SOURCE_VERSION)
            .with("osBuildVersion", OS_BUILD_VERSION)
            .with("model", MODEL)
            .with("name", text(&self.name))
            .with("isScreenMirroringSession", true);
        let d = match &self.timing {
            Timing::Ntp { port } => d
                .with("timingProtocol", "NTP")
                .with("timingPort", *port as i64),
            Timing::Ptp { peer_id, address } => {
                let peer = Plist::dict()
                    .with("ID", text(peer_id))
                    .with("Addresses", Plist::array([text(address)]))
                    .with("DeviceType", 0i64)
                    .with("SupportsClockPortMatchingOverride", true);
                d.with("timingProtocol", "PTP")
                    .with("timingPeerInfo", peer.clone())
                    .with("timingPeerList", Plist::array([peer]))
            }
        };
        match &self.fairplay {
            None => d,
            Some((key, iv)) => d
                .with("ekey", Plist::data(key.clone()))
                .with("eiv", Plist::data(*iv))
                .with("et", FAIRPLAY),
        }
    }

    pub(crate) fn to_plist_without_streams(&self) -> Plist {
        self.to_plist()
            .with("updateSessionRequest", false)
            .with("combinedGetInfoWithControlSetup", true)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AudioLayout {
    StreamConnections,
    Ports,
}

impl AudioLayout {
    pub(crate) fn other(self) -> AudioLayout {
        match self {
            AudioLayout::StreamConnections => AudioLayout::Ports,
            AudioLayout::Ports => AudioLayout::StreamConnections,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct AudioRequest {
    pub(crate) stream_id: u64,
    pub(crate) min_latency: u32,
    pub(crate) max_latency: u32,
    pub(crate) key: Option<Key>,
    pub(crate) control_port: u16,
    pub(crate) media_data_seed: Option<u64>,
}

impl AudioRequest {
    pub(crate) fn to_plist(&self, layout: AudioLayout) -> Plist {
        let d = Plist::dict()
            .with("type", AUDIO_STREAM)
            .with("streamConnectionID", self.stream_id as i64)
            .with("ct", COMPRESSION_ALAC)
            .with("spf", FRAME_SAMPLES as i64)
            .with("sr", SAMPLE_RATE as i64)
            .with("audioFormat", FORMAT_ALAC)
            .with("audioMode", "default")
            .with("usingScreen", true)
            .with("latencyMin", self.min_latency as i64)
            .with("latencyMax", self.max_latency as i64)
            .with("redundantAudio", 2i64)
            .with_opt("shk", self.key.map(Plist::data));
        match layout {
            AudioLayout::Ports => d.with("controlPort", self.control_port as i64),
            AudioLayout::StreamConnections => {
                let one = |key: &str, value: Plist| Plist::dict().with(key, value);
                let encrypted = self.key.is_some().into();
                let rtp = one("streamConnectionKeyUseStreamEncryptionKey", encrypted);
                let rtcp = one("streamConnectionKeyPort", (self.control_port as i64).into());
                let media_data = self
                    .media_data_seed
                    .map(|s| one("streamConnectionKeyEncryptionSeed", (s as i64).into()));
                d.with("isMedia", false)
                    .with("supportsDynamicStreamID", true)
                    .with(
                        "streamConnections",
                        one("streamConnectionTypeRTP", rtp)
                            .with("streamConnectionTypeRTCP", rtcp)
                            .with_opt("streamConnectionTypeMediaDataControl", media_data),
                    )
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct VideoRequest {
    pub(crate) stream_id: u64,
    pub(crate) latency_ms: u32,
    pub(crate) key: AesKey,
    pub(crate) iv: AesKey,
}

impl VideoRequest {
    pub(crate) fn to_plist(&self) -> Plist {
        let timestamps = TIMESTAMPS.map(|name| Plist::dict().with("name", name));
        Plist::dict()
            .with("type", VIDEO_STREAM)
            .with("streamConnectionID", self.stream_id as i64)
            .with("latencyMs", self.latency_ms as i64)
            .with("timestampInfo", Plist::array(timestamps))
            .with("shk", Plist::data(self.key))
            .with("shiv", Plist::data(self.iv))
    }
}

pub(crate) fn with_stream(session: Plist, stream: Plist) -> Plist {
    session.with("streams", Plist::array([stream]))
}

fn port(d: &Dict, key: &str) -> Option<u16> {
    let port = u16::try_from(d.get(key)?.as_i128()?).ok()?;
    (port != 0).then_some(port)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SessionResponse {
    pub(crate) event_port: Option<u16>,
    pub(crate) timing_port: Option<u16>,
    pub(crate) clock_id: Option<u64>,
    pub(crate) clock_id_follows: bool,
    pub(crate) skip_record: bool,
    pub(crate) info: Option<Plist>,
}

impl SessionResponse {
    pub(crate) fn parse(response: &Plist) -> SessionResponse {
        let Some(d) = response.as_dict() else {
            return SessionResponse::default();
        };
        let flag = |key: &str| d.get(key).and_then(Plist::as_bool) == Some(true);
        let clock_id = d.get("timingPeerInfo").and_then(|p| p.get("ClockID"));
        let info = d.get("info").filter(|i| i.get("displays").is_some());
        SessionResponse {
            event_port: port(d, "eventPort"),
            timing_port: port(d, "timingPort"),
            clock_id: clock_id.and_then(Plist::as_u64_bits).filter(|&id| id != 0),
            clock_id_follows: flag("asyncPTPClockConfig"),
            skip_record: flag("skipRecord"),
            info: info.cloned(),
        }
    }
}

fn first_stream(response: &Plist) -> Option<&Dict> {
    response.get("streams")?.as_array()?.first()?.as_dict()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AudioPorts {
    pub(crate) rtp: u16,
    pub(crate) rtcp: u16,
    pub(crate) media_data: Option<u16>,
}

impl AudioPorts {
    pub(crate) fn parse(response: &Plist) -> Option<AudioPorts> {
        let stream = first_stream(response)?;
        let connection = |kind: &str| {
            let connection = stream.get("streamConnections")?.get(kind)?;
            port(connection.as_dict()?, "streamConnectionKeyPort")
        };
        Some(AudioPorts {
            rtp: connection("streamConnectionTypeRTP").or_else(|| port(stream, "dataPort"))?,
            rtcp: connection("streamConnectionTypeRTCP").or_else(|| port(stream, "controlPort"))?,
            media_data: connection("streamConnectionTypeMediaDataControl"),
        })
    }
}

pub(crate) fn video_port(response: &Plist) -> Option<u16> {
    port(first_stream(response)?, "dataPort")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tvpipe::util::vectors;

    fn sorted(p: &Plist) -> Plist {
        match p {
            Plist::Dict(d) => {
                let mut items: Vec<_> = d.iter().map(|(k, v)| (k.to_owned(), sorted(v))).collect();
                items.sort_by(|a, b| a.0.cmp(&b.0));
                Plist::Dict(items.into_iter().collect())
            }
            Plist::Array(a) => Plist::Array(a.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }

    fn vector(prefix: &str) -> Plist {
        let b = vectors::load("airplay-mirror/setup.txt")
            .into_iter()
            .find(|b| b.name().starts_with(prefix))
            .unwrap_or_else(|| panic!("no block {prefix}"));
        sorted(&Plist::from_bytes(&b.hex("bplist")).unwrap())
    }

    fn apple_tv(key: &str) -> Vec<Plist> {
        vectors::load("airplay-mirror/appletv-session.txt")
            .iter()
            .filter(|b| b.name().contains("SETUP") && b.get(key).is_some())
            .map(|b| Plist::from_bytes(&b.hex(key)).unwrap())
            .collect()
    }

    fn ramp<const N: usize>(start: u8) -> [u8; N] {
        std::array::from_fn(|i| start.wrapping_add(i as u8))
    }

    fn session(timing: Timing) -> SessionRequest {
        SessionRequest {
            device_id: "02:34:73:DA:E2:DF".into(),
            session_id: "6cbd17e2-06f0-4c62-917a-551f29c8ca3b".into(),
            name: "saratoga".into(),
            timing,
            fairplay: None,
        }
    }

    fn ptp() -> SessionRequest {
        session(Timing::Ptp {
            peer_id: "649878b7-ccc2-4429-ae73-48a483b85571".into(),
            address: "192.168.1.101".into(),
        })
    }

    fn audio() -> AudioRequest {
        AudioRequest {
            stream_id: 1794957874532018000,
            min_latency: 0,
            max_latency: 3748,
            key: Some(ramp(0x80)),
            control_port: 50001,
            media_data_seed: None,
        }
    }

    fn video() -> VideoRequest {
        VideoRequest {
            stream_id: 1794957874731085000,
            latency_ms: 75,
            key: ramp(0),
            iv: ramp(0xf0),
        }
    }

    #[test]
    fn session_vectors() {
        assert_eq!(
            sorted(&ptp().to_plist_without_streams()),
            vector("SETUP 1 (session, PTP, HAP)")
        );
        let mut ntp = session(Timing::Ntp { port: 50000 });
        ntp.fairplay = Some((ramp::<72>(0).to_vec(), ramp(0xf0)));
        assert_eq!(
            sorted(&ntp.to_plist_without_streams()),
            vector("SETUP 1 (session, NTP, legacy")
        );
        assert!(ntp.to_plist().get("updateSessionRequest").is_none());
    }

    #[test]
    fn stream_vectors() {
        let only = |stream| sorted(&with_stream(Plist::dict(), stream));
        assert_eq!(
            only(audio().to_plist(AudioLayout::StreamConnections)),
            vector("SETUP 2 (audio stream, streamConnections")
        );
        let clear = AudioRequest {
            key: None,
            ..audio()
        };
        assert_eq!(
            only(clear.to_plist(AudioLayout::Ports)),
            vector("SETUP 2 (audio stream, controlPort")
        );
        assert_eq!(only(video().to_plist()), vector("SETUP 3 (video stream"));
    }

    #[test]
    fn same_keys_as_requests_accepted_by_an_apple_tv() {
        fn keys(p: &Plist) -> Vec<String> {
            let mut out = Vec::new();
            for (k, v) in p.as_dict().into_iter().flat_map(Dict::iter) {
                out.push(k.to_owned());
                out.extend(keys(v).iter().map(|inner| format!("{k}.{inner}")));
            }
            out.sort();
            out
        }
        let sent = apple_tv("request_bplist");
        let stream = |p: &Plist| Plist::Dict(first_stream(p).unwrap().clone());
        assert_eq!(keys(&sent[0]), keys(&ptp().to_plist_without_streams()));
        let audio = AudioRequest {
            media_data_seed: Some(1),
            ..audio()
        };
        assert_eq!(
            keys(&stream(&sent[1])),
            keys(&audio.to_plist(AudioLayout::StreamConnections))
        );
        assert_eq!(keys(&stream(&sent[2])), keys(&video().to_plist()));
    }

    #[test]
    fn apple_tv_responses() {
        let [session, audio, video] = &apple_tv("response_bplist")[..] else {
            panic!("three responses expected");
        };
        let s = SessionResponse::parse(session);
        assert!(s.event_port.is_some() && s.timing_port.is_none() && s.info.is_none());
        assert_eq!(s.clock_id, Some(0xaabb_ccff_fe00_000a));
        assert!(!s.clock_id_follows && !s.skip_record);
        assert!(AudioPorts::parse(audio).unwrap().media_data.is_some());
        assert!(video_port(video).is_some());
        assert_eq!((AudioPorts::parse(video), video_port(audio)), (None, None));
    }

    #[test]
    fn port_layouts() {
        let ports = |stream| AudioPorts::parse(&with_stream(Plist::dict(), stream));
        let flat = Plist::dict()
            .with("dataPort", 6000i64)
            .with("controlPort", 6001i64);
        let expected = AudioPorts {
            rtp: 6000,
            rtcp: 6001,
            media_data: None,
        };
        assert_eq!(ports(flat.clone()), Some(expected));
        let rtp = Plist::dict().with("streamConnectionKeyPort", 7000i64);
        let connections = Plist::dict().with("streamConnectionTypeRTP", rtp);
        let mixed = ports(flat.with("streamConnections", connections)).unwrap();
        assert_eq!((mixed.rtp, mixed.rtcp), (7000, 6001));
        assert_eq!(ports(Plist::dict().with("dataPort", -1i64)), None);
        assert_eq!(AudioPorts::parse(&Plist::dict()), None);
    }
}
