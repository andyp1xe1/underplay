use super::audio::SAMPLE_RATE;
use super::features::Feature;
use super::info::{Info, Version};

const PTP_SINCE: Version = Version(354, 54, 6);
const VOLUME_QUERY_SINCE: Version = Version(120, 2, 0);
const MEDIA_DATA_CONTROL_SINCE: Version = Version(450, 1, 0);

pub(crate) fn supports_ptp(info: &Info, version: Option<Version>) -> bool {
    info.features.has(Feature::Ptp) && version >= Some(PTP_SINCE)
}

pub(crate) fn supports_media_data_control(info: &Info, version: Option<Version>) -> bool {
    info.features.has(Feature::StreamConnections)
        && info.features.has(Feature::MediaDataControl)
        && version >= Some(MEDIA_DATA_CONTROL_SINCE)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Latency {
    pub(crate) video_ms: u32,
    pub(crate) audio_ms: u32,
}

impl Latency {
    // An Apple TV drops audio about once per second with 85 ms.
    pub(crate) const DEFAULT: Latency = Latency {
        video_ms: 170,
        audio_ms: 170,
    };

    pub(crate) const SILENT: Latency = Latency {
        video_ms: 100,
        audio_ms: 170,
    };

    // LG TVs also need `latencyMin` to equal `latencyMax`.
    pub(crate) const LG: Latency = Latency {
        video_ms: 300,
        audio_ms: 300,
    };

    pub(crate) fn of(info: &Info, sound: bool) -> Latency {
        match sound {
            true if info.is_lg() => Latency::LG,
            true => Latency::DEFAULT,
            false => Latency::SILENT,
        }
    }

    pub(crate) fn audio_samples(&self) -> u32 {
        self.audio_ms * SAMPLE_RATE / 1000
    }

    pub(crate) fn min_audio_samples(&self, info: &Info) -> u32 {
        if info.is_lg() {
            self.audio_samples()
        } else {
            0
        }
    }
}

// Decibels.
const MUTED: f64 = -144.0;
const LOWEST: f64 = -30.0;
const QUIET: f64 = -27.0;
const DEFAULT_VOLUME: f64 = -20.0;

pub(crate) fn should_query_volume(info: &Info, version: Option<Version>) -> bool {
    info.volume.is_none()
        && (info.features.has(Feature::VolumeControl) || version >= Some(VOLUME_QUERY_SINCE))
}

pub(crate) fn parse_volume(body: &[u8]) -> Option<f64> {
    std::str::from_utf8(body).ok()?.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        let value = value.trim().parse().ok()?;
        key.trim().eq_ignore_ascii_case("volume").then_some(value)
    })
}

pub(crate) fn volume_body(volume: f64) -> Vec<u8> {
    format!("volume: {volume:.6}\r\n").into_bytes()
}

pub(crate) fn initial_volume(info: &Info, reported: Option<f64>) -> Option<f64> {
    let is = |value: &Option<String>, prefix: &str| {
        let start = value.as_deref().and_then(|v| v.get(..prefix.len()));
        start.is_some_and(|s| s.eq_ignore_ascii_case(prefix))
    };
    let apple_tv = is(&info.model, "AppleTV") || is(&info.model, "AirPort");
    let keeps_volume = !apple_tv
        && (is(&info.model, "AudioAccessory")
            || is(&info.model, "Mac")
            || is(&info.model, "iMac")
            || is(&info.manufacturer, "Apple")
            || info.features.is_third_party() && info.features.has(Feature::ThirdPartyTv));
    let other = !apple_tv && !keeps_volume;

    let reported = if info.muted { Some(MUTED) } else { reported };
    let Some(volume) = reported.filter(|v| v.is_finite()) else {
        return Some(DEFAULT_VOLUME);
    };
    if other && volume.trunc() >= 0.0 {
        Some(DEFAULT_VOLUME)
    } else if !keeps_volume && volume.trunc() <= LOWEST {
        Some(QUIET)
    } else if volume == MUTED {
        Some(MUTED)
    } else {
        other.then_some(volume)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::plist::Plist;

    fn info(model: &str, features: &[Feature], manufacturer: Option<&str>) -> Info {
        let bits = features.iter().fold(0i64, |b, &f| b | 1 << f as u32);
        let dict = Plist::dict()
            .with("model", model)
            .with("features", bits)
            .with_opt("manufacturer", manufacturer);
        Info::from_plist(&dict).unwrap()
    }

    #[test]
    fn versions() {
        let ptp = info("", &[Feature::Ptp], None);
        assert!(supports_ptp(&ptp, Version::parse("960.13.1")));
        assert!(!supports_ptp(&ptp, Version::parse("354.54")));
        assert!(!supports_ptp(&ptp, None));
        assert!(!supports_ptp(
            &info("", &[], None),
            Version::parse("960.13.1")
        ));
    }

    #[test]
    fn latency() {
        let lg = info("OLED65", &[], Some("LG"));
        assert_eq!(Latency::of(&lg, true), Latency::LG);
        assert_eq!(Latency::of(&lg, false), Latency::SILENT);
        assert_eq!(Latency::LG.audio_samples(), 13230);
        assert_eq!(Latency::LG.min_audio_samples(&lg), 13230);
        let samsung = info("QE55", &[], Some("Samsung"));
        assert_eq!(Latency::of(&samsung, true), Latency::DEFAULT);
        assert_eq!(Latency::DEFAULT.audio_samples(), 7497);
        for with_sound in [Latency::DEFAULT, Latency::LG] {
            assert_eq!(with_sound.video_ms, with_sound.audio_ms);
        }
        assert_eq!(Latency::DEFAULT.min_audio_samples(&samsung), 0);
    }

    #[test]
    fn initial_volumes() {
        let apple_tv = info("AppleTV6,2", &[], None);
        let home_pod = info("AudioAccessory5,1", &[], None);
        let mac = info("Mac15,6", &[], None);
        let imac = info("iMac21,1", &[], None);
        let tv = [Feature::MfiAuthentication, Feature::ThirdPartyTv];
        let lg = info("OLED55", &tv, None);
        let other = info("Roku", &[], None);
        for (info, reported, sent) in [
            (&apple_tv, None, Some(-20.0)),
            (&apple_tv, Some(f64::NAN), Some(-20.0)),
            (&apple_tv, Some(-35.0), Some(-27.0)),
            (&apple_tv, Some(-10.0), None),
            (&apple_tv, Some(0.0), None),
            (&home_pod, Some(-144.0), Some(-144.0)),
            (&mac, Some(0.0), None),
            (&mac, Some(-20.0), None),
            (&imac, Some(0.0), None),
            (&lg, Some(-5.0), None),
            (&lg, None, Some(-20.0)),
            (&other, Some(-5.0), Some(-5.0)),
            (&other, Some(3.0), Some(-20.0)),
            (&other, Some(-40.0), Some(-27.0)),
        ] {
            assert_eq!(
                initial_volume(info, reported),
                sent,
                "{:?} {reported:?}",
                info.model
            );
        }
        let mut muted = other.clone();
        muted.muted = true;
        assert_eq!(initial_volume(&muted, Some(-5.0)), Some(-27.0));
    }

    #[test]
    fn volume_queries() {
        let other = info("Roku", &[], None);
        assert!(should_query_volume(&other, Version::parse("120.2")));
        assert!(!should_query_volume(&other, Version::parse("120.1")));
        let control = info("Roku", &[Feature::VolumeControl], None);
        assert!(should_query_volume(&control, None));
        assert_eq!(volume_body(-20.0), b"volume: -20.000000\r\n");
        assert_eq!(parse_volume(b"Volume: -11.5\r\n"), Some(-11.5));
        assert_eq!(parse_volume(b"volume: x\r\n"), None);
    }
}
