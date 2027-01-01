// What the user can switch. All of it is saved in one entry, as the names of what is on.

use std::collections::BTreeSet;
use std::time::Duration;

use underplay::{Capability, Fit, Options, Speaker};

const BAD_NETWORK_DELAY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Setting {
    Speaker,
    Pointer,
    Fill,
    BadNetwork,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings(BTreeSet<Setting>);

impl Default for Settings {
    fn default() -> Settings {
        Settings([Setting::Speaker, Setting::Pointer].into())
    }
}

impl Settings {
    pub fn is_on(&self, setting: Setting) -> bool {
        self.0.contains(&setting)
    }

    pub fn set(&mut self, setting: Setting, is_on: bool) {
        match is_on {
            true => self.0.insert(setting),
            false => self.0.remove(&setting),
        };
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|setting| setting.name()).collect()
    }

    pub fn named(names: &str) -> Settings {
        Settings(names.split(' ').filter_map(Setting::named).collect())
    }

    pub fn fit(&self) -> Fit {
        match self.is_on(Setting::Fill) {
            true => Fit::Fill,
            false => Fit::Whole,
        }
    }

    pub fn speaker(&self) -> Speaker {
        match self.is_on(Setting::Speaker) {
            true => Speaker::Virtual,
            false => Speaker::Existing,
        }
    }

    pub fn apply(&self, options: &mut Options) {
        options.fit = self.fit();
        options.pointer = self.is_on(Setting::Pointer);
        options.speaker = self.speaker();
        options.delay = self.is_on(Setting::BadNetwork).then_some(BAD_NETWORK_DELAY);
    }

    /// Those that differ from `used` and cannot be changed immediately while something is shown.
    pub fn waiting(&self, used: &Settings, supported: &[Capability]) -> Vec<Setting> {
        let changed = self.0.symmetric_difference(&used.0).copied();
        changed
            .filter(|setting| !setting.is_live(supported))
            .collect()
    }
}

impl Setting {
    const ALL: [Setting; 4] = [
        Setting::Speaker,
        Setting::Pointer,
        Setting::Fill,
        Setting::BadNetwork,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Setting::Speaker => "virtual-speaker",
            Setting::Pointer => "pointer",
            Setting::Fill => "fill",
            Setting::BadNetwork => "bad-network",
        }
    }

    pub fn named(name: &str) -> Option<Setting> {
        Setting::ALL
            .into_iter()
            .find(|setting| setting.name() == name)
    }

    pub fn can_apply(self) -> bool {
        !matches!(self, Setting::BadNetwork)
    }

    pub fn is_live(self, supported: &[Capability]) -> bool {
        match self {
            Setting::Speaker | Setting::Fill => true,
            Setting::Pointer => supported.contains(&Capability::LivePointer),
            Setting::BadNetwork => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn are_saved_by_name() {
        let mut settings = Settings::default();
        assert_eq!(settings.names(), ["virtual-speaker", "pointer"]);
        settings.set(Setting::BadNetwork, true);
        settings.set(Setting::Pointer, false);
        settings.set(Setting::Speaker, false);
        settings.set(Setting::Fill, true);
        let saved = settings.names().join(" ");
        assert_eq!(Settings::named(&saved), settings);
        assert_eq!(Settings::named("unknown fill bad-network"), settings);
        assert_eq!(Settings::named("").names(), Vec::<&str>::new());
        for setting in Setting::ALL {
            assert_eq!(Setting::named(setting.name()), Some(setting));
        }
    }

    #[test]
    fn become_options() {
        let mut options = Options::default();
        Settings::default().apply(&mut options);
        assert!(options.fit == Fit::Whole && options.pointer && options.delay.is_none());
        assert_eq!(options.speaker, Speaker::Virtual);
        Settings::named("fill bad-network").apply(&mut options);
        assert!(options.fit == Fit::Fill && !options.pointer);
        assert_eq!(options.speaker, Speaker::Existing);
        assert_eq!(options.delay, Some(BAD_NETWORK_DELAY));
    }
}
