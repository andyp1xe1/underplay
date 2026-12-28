use super::features::{Feature, Features};
use crate::wire::plist::{Dict, Plist};
use crate::wire::{Malformed, Result};

// `supportedFormats` bit.
const FORMAT_ALAC: u64 = 1 << 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version(pub(crate) u32, pub(crate) u32, pub(crate) u32);

impl Version {
    pub(crate) fn parse(text: &str) -> Option<Version> {
        let parts: Vec<u32> = text
            .trim()
            .split('.')
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        match parts[..] {
            [a, b] => Some(Version(a, b, 0)),
            [a, b, c] => Some(Version(a, b, c)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Screen {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) max_fps: Option<u32>,
}

impl Screen {
    fn of(displays: Option<&Plist>, features: Features) -> Screen {
        let display = displays
            .and_then(Plist::as_array)
            .and_then(<[Plist]>::first)
            .and_then(Plist::as_dict);
        let Some(display) = display else {
            let full_hd = [Feature::ScreenMirroring, Feature::Screen1080p];
            let (width, height) = if full_hd.iter().all(|&f| features.has(f)) {
                (1920, 1080)
            } else {
                (1280, 720)
            };
            return Screen {
                width,
                height,
                max_fps: None,
            };
        };
        let size = |w, h| Some((positive(display, w)?, positive(display, h)?));
        let (mut width, mut height) = size("widthPixels", "heightPixels")
            .or_else(|| size("width", "height"))
            .unwrap_or((1280, 720));
        if let Some((w @ ..=1920, h @ ..=1080)) = size("widthPixelsMax", "heightPixelsMax") {
            (width, height) = (width.max(w), height.max(h));
        }
        Screen {
            width: width & !1,
            height: height & !1,
            max_fps: positive(display, "maxFPS"),
        }
    }
}

fn positive(d: &Dict, key: &str) -> Option<u32> {
    let n = d.get(key)?.as_f64()?.round();
    (1.0..=u32::MAX as f64).contains(&n).then_some(n as u32)
}

#[derive(Debug, Clone)]
pub(crate) struct Info {
    pub(crate) name: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) manufacturer: Option<String>,
    pub(crate) device_id: Option<String>,
    pub(crate) source_version: Option<String>,
    pub(crate) features: Features,
    pub(crate) status: Option<u32>,
    pub(crate) screen: Screen,
    pub(crate) volume: Option<f64>,
    pub(crate) muted: bool,
    screen_formats: Option<u64>,
}

impl Info {
    pub(crate) fn from_bytes(body: &[u8]) -> Result<Info> {
        Info::from_plist(&Plist::from_bytes(body)?)
    }

    pub(crate) fn from_plist(info: &Plist) -> Result<Info> {
        let info = info.as_dict().ok_or(Malformed("info: not a dictionary"))?;
        let text = |key: &str| info.get(key)?.as_str().map(str::to_owned);
        let features = info.get("features").and_then(Plist::as_u64_bits);
        let features = Features(features.unwrap_or_default());
        let formats = info.get("supportedFormats").and_then(Plist::as_dict);
        Ok(Info {
            name: text("name"),
            model: text("model"),
            manufacturer: text("manufacturer"),
            device_id: text("deviceID").filter(|d| !d.is_empty()),
            source_version: text("sourceVersion"),
            features,
            status: info
                .get("statusFlags")
                .and_then(Plist::as_u64_bits)
                .map(|s| s as u32),
            screen: Screen::of(info.get("displays"), features),
            volume: info.get("initialVolume").and_then(Plist::as_f64),
            muted: info.get("isMuted").and_then(Plist::as_bool) == Some(true),
            screen_formats: formats.map(|f| {
                let bits = f.get("screenStream").and_then(Plist::as_u64_bits);
                bits.unwrap_or_default()
            }),
        })
    }

    pub(crate) fn source_version_or(&self, server_header: Option<&str>) -> Option<String> {
        self.source_version.clone().or_else(|| {
            let (_, rest) = server_header?.split_once("AirTunes/")?;
            let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.'));
            let version = &rest[..end.unwrap_or(rest.len())];
            (!version.is_empty()).then(|| version.to_owned())
        })
    }

    pub(crate) fn accepts_alac(&self) -> bool {
        let known = [
            Feature::AudioPcm,
            Feature::AudioAlac,
            Feature::AudioAac,
            Feature::AudioAacEld,
        ];
        match self.screen_formats {
            Some(formats) => formats == 0 || formats & FORMAT_ALAC != 0,
            None => {
                self.features.has(Feature::AudioAlac)
                    || !known.iter().any(|&f| self.features.has(f))
            }
        }
    }

    pub(crate) fn is_lg(&self) -> bool {
        let brand = self.manufacturer.as_deref().unwrap_or_default();
        brand
            .split_whitespace()
            .next()
            .is_some_and(|w| w.eq_ignore_ascii_case("LG"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tvpipe::util::vectors;
    use crate::wire::rtsp::Response;

    fn info(entries: &[(&str, Plist)]) -> Info {
        let dict = entries
            .iter()
            .fold(Plist::dict(), |d, (k, v)| d.with(k, v.clone()));
        Info::from_plist(&dict).unwrap()
    }

    fn display(entries: &[(&str, i64)]) -> Screen {
        let display = entries
            .iter()
            .fold(Plist::dict(), |d, (k, v)| d.with(k, *v));
        info(&[("displays", Plist::array([display]))]).screen
    }

    #[test]
    fn versions() {
        assert_eq!(Version::parse("354.54.6"), Some(Version(354, 54, 6)));
        assert_eq!(Version::parse("377.25.06"), Some(Version(377, 25, 6)));
        assert_eq!(Version::parse("220.68"), Some(Version(220, 68, 0)));
        for bad in ["1", "1.2.3.4", "1.x", ""] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert!(Version(354, 54, 0) < Version(354, 54, 6));
        let none = info(&[]);
        let version = none.source_version_or(Some("AirTunes/377.25.06 x"));
        assert_eq!(version.as_deref(), Some("377.25.06"));
        assert_eq!(none.source_version_or(Some("nginx")), None);
    }

    #[test]
    fn apple_tv() {
        let raw = vectors::fixture("net/appletv-info.rtsp");
        let (response, _) = Response::parse(&raw).unwrap().unwrap();
        let unpaired = Info::from_bytes(&response.body).unwrap();
        let paired = vectors::fixture("airplay/appletv-info-verified.bplist");
        for info in [unpaired, Info::from_bytes(&paired).unwrap()] {
            assert_eq!(info.model.as_deref(), Some("AppleTV6,2"));
            assert_eq!(info.name.as_deref(), Some("Livingroom"));
            assert_eq!(info.device_id.as_deref(), Some("AA:BB:CC:00:00:0A"));
            assert_eq!(info.features.0, 0x3c17_7fde_4a7f_dfd5);
            assert_eq!(info.source_version.as_deref(), Some("960.13.1"));
            assert!(info.accepts_alac());
            assert_eq!((info.screen.width, info.screen.height), (1280, 720));
        }
    }

    #[test]
    fn apple_tv_screen_after_setup() {
        let sent: Vec<Info> = vectors::load("airplay-mirror/appletv-session.txt")
            .iter()
            .filter(|b| b.name() == "Apple TV response to GET /info")
            .map(|b| Info::from_bytes(&b.hex("response_bplist")).unwrap())
            .collect();
        let expected = Screen {
            width: 1280,
            height: 720,
            max_fps: Some(60),
        };
        assert_eq!(sent[1].screen, expected);
        assert_eq!(sent[0].volume, Some(0.0));
    }

    #[test]
    fn screens() {
        let size = |s: Screen| (s.width, s.height);
        let full = 1 << Feature::ScreenMirroring as u32 | 1 << Feature::Screen1080p as u32;
        assert_eq!(
            size(info(&[("features", full.into())]).screen),
            (1920, 1080)
        );
        assert_eq!(size(info(&[]).screen), (1280, 720));
        let hd = [("widthPixels", 1280), ("heightPixels", 720)];
        let max = |w, h| [("widthPixelsMax", w), ("heightPixelsMax", h)];
        let both = |a: [_; 2], b: [_; 2]| size(display(&[a, b].concat()));
        assert_eq!(both(hd, max(1920, 1080)), (1920, 1080));
        assert_eq!(both(hd, max(3840, 2160)), (1280, 720));
        let uhd = [("widthPixels", 3840), ("heightPixels", 2160)];
        assert_eq!(both(uhd, max(3840, 2160)), (3840, 2160));
        let odd = display(&[("width", 1001), ("height", 701), ("maxFPS", 0)]);
        assert_eq!((size(odd), odd.max_fps), ((1000, 700), None));
    }

    #[test]
    fn audio_formats() {
        let formats = |bits: i64| {
            let formats = Plist::dict().with("screenStream", bits);
            info(&[("supportedFormats", formats)]).accepts_alac()
        };
        assert!(formats(0) && formats(0x144_0800) && !formats(0x100_0000));
        let features = |bits: i64| info(&[("features", bits.into())]).accepts_alac();
        assert!(features(0) && features(1 << 19) && !features(1 << 21));
    }

    #[test]
    fn ignores_values_of_the_wrong_type() {
        let i = info(&[("features", (-1i64).into()), ("name", 5i64.into())]);
        assert_eq!((i.features.0, i.name), (u64::MAX, None));
        assert!(Info::from_plist(&Plist::from("x")).is_err());
        assert!(Info::from_bytes(b"bplist00garbage").is_err());
    }

    #[test]
    fn lg_manufacturer_names() {
        let lg = |name: &str| info(&[("manufacturer", name.into())]).is_lg();
        assert!(lg("LG") && lg("lg electronics") && lg(" LG"));
        assert!(!lg("LGE") && !lg("Apple Inc.") && !info(&[]).is_lg());
    }
}
