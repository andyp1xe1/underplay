#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Features(pub(crate) u64);

#[derive(Debug, Clone, Copy)]
pub(crate) enum Feature {
    ScreenMirroring = 7,
    FairPlay = 14,
    AudioPcm = 18,
    AudioAlac = 19,
    AudioAac = 20,
    AudioAacEld = 21,
    MfiAuthentication = 26,
    Screen1080p = 28,
    VolumeControl = 32,
    MediaControl = 38,
    Ptp = 41,
    SystemPairing = 43,
    HomeKitPairing = 46,
    CoreUtilsPairing = 48,
    ThirdPartyTv = 49,
    MfiPairing = 51,
    StreamConnections = 59,
    MediaDataControl = 60,
    Rfc2198 = 61,
}

const HAP: [Feature; 4] = [
    Feature::MediaControl,
    Feature::SystemPairing,
    Feature::HomeKitPairing,
    Feature::CoreUtilsPairing,
];
const THIRD_PARTY: [Feature; 2] = [Feature::MfiAuthentication, Feature::MfiPairing];

// Bits of `flags` and `statusFlags`.
const PIN_REQUIRED: u32 = 0x8;
pub(crate) const PASSWORD_REQUIRED: u32 = 0x80;

impl Features {
    pub(crate) fn has(self, feature: Feature) -> bool {
        self.0 >> feature as u32 & 1 == 1
    }

    fn has_any(self, features: &[Feature]) -> bool {
        features.iter().any(|&f| self.has(f))
    }

    pub(crate) fn is_third_party(self) -> bool {
        self.has_any(&THIRD_PARTY)
    }

    pub(crate) fn hap_pairing(self) -> bool {
        self.has_any(&HAP)
    }

    pub(crate) fn maybe_legacy_pairing(self) -> bool {
        !self.hap_pairing() || self.is_third_party()
    }

    pub(crate) fn password_is_pin(self, status: u32) -> bool {
        status & PASSWORD_REQUIRED != 0 && status & PIN_REQUIRED == 0 && self.hap_pairing()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_methods() {
        let lg = Features(0x38b_cf46_007f_8ad0);
        assert!(lg.hap_pairing() && lg.maybe_legacy_pairing());
        let old = Features(1 << 26 | 1 << 7);
        assert!(!old.hap_pairing() && old.maybe_legacy_pairing());
        let apple_tv = Features(0x3c17_7fde_4a7f_dfd5);
        assert!(apple_tv.hap_pairing() && !apple_tv.maybe_legacy_pairing());
        assert!(Features(0).maybe_legacy_pairing());
        assert!(Features(1 << 51 | 1 << 38).maybe_legacy_pairing());
        assert!(!Features(1 << 43).maybe_legacy_pairing());
    }

    #[test]
    fn password_as_pin() {
        let lg = Features(0xb8b_cf46_007f_8ad0);
        assert!(lg.password_is_pin(0x4c4) && lg.password_is_pin(0x6c4));
        assert!(!lg.password_is_pin(0x4cc) && !lg.password_is_pin(0x244));
        assert!(!Features(0x0400_0080).password_is_pin(0x84));
    }
}
