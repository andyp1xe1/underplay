// Decides what follows from an event, without doing it.
//
// The mode and the settings that the user chose stay saved when this computer does not support them.
// `State::mode` and `State::settings` return what is used instead.
//
// An update is not installed while something is shown, because the installer ends the application.

use underplay::{Capability, Kind, Receiver, Source, Speaker};

use super::problem::{Problem, NO_ANSWER, NO_DRIVERS};
use super::settings::{Setting, Settings};
use super::updates::{Check, Step, Version};
use crate::platform::Outcome;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub tvs: Vec<Tv>,
    pub page: Page,
    /// The one that is shown on, or connected.
    pub target: Option<String>,
    mode: Mode,
    pub phase: Phase,
    /// With advice.
    pub problem: Option<(&'static str, String)>,
    /// Virtual devices until the system has answered.
    pub supported: Vec<Capability>,
    pub drivers: Drivers,
    /// The user does not want to be reminded of them.
    pub are_drivers_hidden: bool,
    pub is_on: bool,
    pub is_pin: bool,
    settings: Settings,
    /// Changed settings that are used from the next show on.
    pub waiting: Vec<Setting>,
    pub are_tvs_saved: bool,
    pub update: Update,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Update {
    /// The application is updated by the system.
    Elsewhere,
    Checking,
    Unknown,
    Newest,
    Ready(Version),
    /// In percent.
    Downloading(Version, u8),
    Stopping(Version),
    Installing(Version),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Tvs,
    Tv(String),
    Settings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tv {
    pub name: String,
    pub kind: &'static str,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Second,
    This,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Connecting,
    Approval,
    Code,
    Checking,
    Wrong,
    Choosing,
    Showing,
    Interrupted,
    Stopping,
}

/// What an earlier start has saved.
#[derive(Debug, Default)]
pub struct Saved {
    pub mode: Mode,
    pub settings: Settings,
    pub are_drivers_hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drivers {
    /// This system has none.
    Unneeded,
    Ready,
    Missing,
    Installing,
}

#[derive(Debug)]
pub enum Request {
    Open(Page),
    Choose(Mode),
    Turn(bool),
    Enter(String),
    Dismiss,
    Install,
    HideDrivers,
    Set(Setting, bool),
    Forget,
    Check,
    Update,
    StopUpdate,
}

#[derive(Debug)]
pub enum Event {
    Request(Request),
    Found(Vec<Tv>),
    Progress(Progress),
    Ended(Option<Problem>),
    Supported(Vec<Capability>),
    Installed(Outcome, Option<Vec<Capability>>),
    Saved { are_tvs_saved: bool },
    Checked(Check),
    Update(Step),
}

#[derive(Debug)]
pub enum Progress {
    Approval,
    Code { is_pin: bool },
    WrongCode,
    Choosing,
    Showing(Mode),
    Speaker(Option<Speaker>),
    Interrupted,
    Problem(Problem),
    Other,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Show(String, Mode),
    Change(Mode),
    Stop,
    Answer(String),
    Save(Mode),
    Install,
    SaveDriversHidden,
    Apply(Setting),
    SaveSettings(Settings),
    Forget,
    Check,
    FetchUpdate(Version),
    StopUpdate,
    InstallUpdate(Version),
}

pub struct Machine {
    state: State,
    used: Option<Settings>,
    shown: Option<Mode>,
    opens_with_pointer: bool,
    is_asked: bool,
    entered: Option<String>,
    next: Option<String>,
}

impl Machine {
    pub fn new(saved: Saved, drivers: Drivers, update: Update) -> Machine {
        Machine {
            state: State {
                tvs: Vec::new(),
                page: Page::Tvs,
                target: None,
                mode: saved.mode,
                phase: Phase::Idle,
                problem: None,
                supported: vec![Capability::VirtualScreen, Capability::VirtualSpeaker],
                drivers,
                are_drivers_hidden: saved.are_drivers_hidden,
                is_on: false,
                is_pin: true,
                settings: saved.settings,
                waiting: Vec::new(),
                are_tvs_saved: false,
                update,
            },
            used: None,
            shown: None,
            opens_with_pointer: true,
            is_asked: false,
            entered: None,
            next: None,
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn handle(&mut self, event: Event) -> Vec<Action> {
        let action = match event {
            Event::Request(request) => return self.request(request),
            Event::Found(tvs) => {
                self.state.tvs = tvs;
                None
            }
            Event::Progress(progress) => self.progress(progress),
            Event::Ended(problem) => self.ended(problem),
            Event::Supported(supported) => {
                self.support(supported);
                None
            }
            Event::Installed(outcome, supported) => {
                self.state.drivers = Drivers::Missing;
                if let Some(supported) = supported {
                    self.support(supported);
                }
                if outcome == Outcome::Failed {
                    self.report(NO_DRIVERS);
                }
                None
            }
            Event::Saved { are_tvs_saved } => {
                self.state.are_tvs_saved = are_tvs_saved;
                None
            }
            Event::Checked(check) => {
                self.checked(check);
                None
            }
            Event::Update(step) => self.update(step),
        };
        action.into_iter().collect()
    }

    fn request(&mut self, request: Request) -> Vec<Action> {
        let action = match request {
            Request::Open(page) => {
                self.state.page = page.clone();
                match page {
                    Page::Tv(name)
                        if self.state.is_on && self.state.target.as_ref() != Some(&name) =>
                    {
                        self.show(name)
                    }
                    Page::Settings if self.can_check() => Some(Action::Check),
                    _ => None,
                }
            }
            Request::Choose(mode) if !self.state.can_show(mode) => None,
            Request::Choose(mode) => {
                self.state.mode = mode;
                let change = self.is_running().then_some(Action::Change(mode));
                return change.into_iter().chain([Action::Save(mode)]).collect();
            }
            Request::Turn(is_on) => self.turn(is_on),
            Request::Enter(code) => {
                if !matches!(self.state.phase, Phase::Code | Phase::Wrong) {
                    return Vec::new();
                }
                self.entered = Some(code);
                self.state.phase = Phase::Checking;
                self.answer()
            }
            Request::Dismiss => {
                self.state.problem = None;
                None
            }
            Request::Install => {
                let are_missing = self.state.drivers == Drivers::Missing;
                (are_missing && !self.is_running()).then(|| {
                    self.state.drivers = Drivers::Installing;
                    Action::Install
                })
            }
            Request::HideDrivers => {
                self.state.are_drivers_hidden = true;
                Some(Action::SaveDriversHidden)
            }
            Request::Set(setting, _) if !self.state.can_set(setting) => None,
            Request::Set(setting, is_on) => {
                self.state.settings.set(setting, is_on);
                self.compare();
                let is_used = setting.can_apply() && self.is_running();
                let apply = is_used.then_some(Action::Apply(setting));
                let save = Action::SaveSettings(self.state.settings.clone());
                return apply.into_iter().chain([save]).collect();
            }
            Request::Forget => (!self.is_running()).then_some(Action::Forget),
            Request::Check => self.can_check().then(|| {
                self.state.update = Update::Checking;
                Action::Check
            }),
            Request::Update => match self.state.update {
                Update::Ready(version) if !self.is_running() => {
                    self.state.update = Update::Downloading(version, 0);
                    Some(Action::FetchUpdate(version))
                }
                _ => None,
            },
            Request::StopUpdate => match self.state.update {
                Update::Downloading(version, _) => {
                    self.state.update = Update::Stopping(version);
                    Some(Action::StopUpdate)
                }
                _ => None,
            },
        };
        action.into_iter().collect()
    }

    fn compare(&mut self) {
        let used = self.used.as_ref();
        let supported = &self.state.supported;
        self.state.waiting = used.map_or_else(Vec::new, |used| {
            self.state.settings().waiting(used, supported)
        });
    }

    fn support(&mut self, supported: Vec<Capability>) {
        let is_complete = [Capability::VirtualScreen, Capability::VirtualSpeaker]
            .iter()
            .all(|device| supported.contains(device));
        self.state.supported = supported;
        self.compare();
        self.state.drivers = match self.state.drivers {
            Drivers::Missing if is_complete => Drivers::Ready,
            Drivers::Ready if !is_complete => Drivers::Missing,
            drivers => drivers,
        };
    }

    fn can_check(&self) -> bool {
        matches!(self.state.update, Update::Unknown | Update::Newest)
    }

    fn checked(&mut self, check: Check) {
        if self.can_check() || self.state.update == Update::Checking {
            self.state.update = match check {
                Check::Newer(version) => Update::Ready(version),
                Check::Newest => Update::Newest,
                Check::Failed => Update::Unknown,
            };
        }
    }

    fn update(&mut self, step: Step) -> Option<Action> {
        let (Update::Downloading(version, _)
        | Update::Stopping(version)
        | Update::Installing(version)) = self.state.update
        else {
            return None;
        };
        let is_downloading = matches!(self.state.update, Update::Downloading(..));
        match step {
            Step::Percent(percent) if is_downloading => {
                self.state.update = Update::Downloading(version, percent);
            }
            Step::Percent(_) => {}
            Step::Fetched if is_downloading && !self.is_running() => {
                self.state.update = Update::Installing(version);
                return Some(Action::InstallUpdate(version));
            }
            Step::Fetched => self.state.update = Update::Ready(version),
            Step::Ended(problem) => {
                self.state.update = Update::Ready(version);
                if let Some(problem) = problem {
                    self.report(problem);
                }
            }
        }
        None
    }

    fn is_running(&self) -> bool {
        self.state.phase != Phase::Idle
    }

    fn turn(&mut self, is_on: bool) -> Option<Action> {
        self.next = None;
        let is_installing = matches!(self.state.update, Update::Installing(_));
        let is_ready = self.state.drivers != Drivers::Installing && !is_installing;
        self.state.is_on = is_on && is_ready;
        match self.state.page.clone() {
            _ if !self.state.is_on => self.stop(),
            Page::Tv(name) => self.show(name),
            _ => None,
        }
    }

    fn show(&mut self, name: String) -> Option<Action> {
        if self.is_running() {
            self.next = Some(name);
            return self.stop();
        }
        self.state.problem = None;
        self.state.target = Some(name.clone());
        if !self.state.tvs.iter().any(|tv| tv.name == name) {
            return self.ended(Some(NO_ANSWER));
        }
        self.state.phase = Phase::Connecting;
        self.used = Some(self.state.settings());
        Some(Action::Show(name, self.state.mode()))
    }

    fn stop(&mut self) -> Option<Action> {
        self.is_asked = false;
        self.is_running().then(|| {
            self.state.phase = Phase::Stopping;
            Action::Stop
        })
    }

    fn answer(&mut self) -> Option<Action> {
        let code = self.entered.take_if(|_| self.is_asked)?;
        self.is_asked = false;
        Some(Action::Answer(code))
    }

    fn progress(&mut self, progress: Progress) -> Option<Action> {
        if self.state.phase == Phase::Stopping {
            return None;
        }
        self.state.phase = match progress {
            Progress::Approval => Phase::Approval,
            Progress::Code { is_pin } => {
                self.state.is_pin = is_pin;
                self.is_asked = true;
                if self.entered.is_some() {
                    return self.answer();
                }
                Phase::Code
            }
            Progress::WrongCode => Phase::Wrong,
            Progress::Choosing => {
                self.opens_with_pointer = self.state.settings().is_on(Setting::Pointer);
                Phase::Choosing
            }
            Progress::Interrupted => Phase::Interrupted,
            Progress::Showing(mode) => {
                self.state.mode = mode;
                if self.shown.replace(mode) != Some(mode) {
                    if let Some(used) = &mut self.used {
                        used.set(Setting::Pointer, self.opens_with_pointer);
                    }
                    self.compare();
                }
                Phase::Showing
            }
            Progress::Speaker(Some(active)) => {
                let is_virtual = active == Speaker::Virtual;
                let has_changed = self.state.settings().is_on(Setting::Speaker) != is_virtual;
                return (has_changed && self.state.can_set(Setting::Speaker)).then(|| {
                    self.state.settings.set(Setting::Speaker, is_virtual);
                    Action::SaveSettings(self.state.settings.clone())
                });
            }
            Progress::Speaker(None) => return None,
            Progress::Problem(problem) => {
                self.report(problem);
                return None;
            }
            Progress::Other => return None,
        };
        None
    }

    fn ended(&mut self, problem: Option<Problem>) -> Option<Action> {
        if let Some(problem) = problem {
            self.report(problem);
        }
        self.state.target = None;
        self.state.phase = Phase::Idle;
        self.used = None;
        self.shown = None;
        self.compare();
        (self.is_asked, self.entered) = (false, None);
        match self.next.take() {
            Some(next) => self.show(next),
            None => {
                self.state.is_on = false;
                None
            }
        }
    }

    fn report(&mut self, problem: Problem) {
        let tv = self.state.target.as_deref().unwrap_or_default();
        self.state.problem = Some((problem.title, problem.advice(tv)));
    }
}

impl State {
    pub fn mode(&self) -> Mode {
        match self.can_show(self.mode) {
            true => self.mode,
            false => Mode::This,
        }
    }

    pub fn settings(&self) -> Settings {
        let mut settings = self.settings.clone();
        if !self.can_set(Setting::Speaker) {
            settings.set(Setting::Speaker, false);
        }
        settings
    }

    fn can_show(&self, mode: Mode) -> bool {
        mode != Mode::Second || self.supported.contains(&Capability::VirtualScreen)
    }

    fn can_set(&self, setting: Setting) -> bool {
        setting != Setting::Speaker || self.supported.contains(&Capability::VirtualSpeaker)
    }
}

impl From<&Receiver> for Tv {
    fn from(receiver: &Receiver) -> Tv {
        Tv {
            name: receiver.name().to_owned(),
            kind: kind(receiver.model()),
        }
    }
}

fn kind(model: Option<&str>) -> &'static str {
    match model {
        Some(model) if model.starts_with("AppleTV") => "Apple TV",
        Some(model) if model.starts_with("Mac") || model.starts_with("iMac") => "Mac",
        _ => "TV",
    }
}

impl Mode {
    const ALL: [Mode; 3] = [Mode::Second, Mode::This, Mode::Window];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Second => "second",
            Mode::This => "this",
            Mode::Window => "window",
        }
    }

    pub fn named(name: &str) -> Mode {
        let mut all = Mode::ALL.into_iter();
        all.find(|mode| mode.name() == name).unwrap_or(Mode::Second)
    }
}

impl From<Kind> for Mode {
    fn from(kind: Kind) -> Mode {
        match kind {
            Kind::Existing => Mode::This,
            Kind::Window => Mode::Window,
            _ => Mode::Second,
        }
    }
}

impl From<Mode> for Source {
    fn from(mode: Mode) -> Source {
        match mode {
            Mode::Second => Source::Virtual,
            Mode::This => Source::Existing,
            Mode::Window => Source::Window,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "Living Room";
    const SECOND: &str = "Classroom";

    fn machine() -> Machine {
        let mut machine = Machine::new(Saved::default(), Drivers::Ready, Update::Checking);
        let tv = |name: &str| Tv {
            name: name.to_owned(),
            kind: "TV",
        };
        machine.handle(Event::Found(vec![tv(FIRST), tv(SECOND)]));
        machine
    }

    fn ask(machine: &mut Machine, request: Request) -> Vec<Action> {
        machine.handle(Event::Request(request))
    }

    fn open(machine: &mut Machine, name: &str) -> Vec<Action> {
        ask(machine, Request::Open(Page::Tv(name.to_owned())))
    }

    fn step(machine: &mut Machine, progress: Progress) -> Vec<Action> {
        machine.handle(Event::Progress(progress))
    }

    fn end(machine: &mut Machine, problem: Option<Problem>) -> Vec<Action> {
        machine.handle(Event::Ended(problem))
    }

    fn showing() -> Machine {
        let mut machine = machine();
        open(&mut machine, FIRST);
        let actions = ask(&mut machine, Request::Turn(true));
        assert_eq!(actions, [Action::Show(FIRST.to_owned(), Mode::Second)]);
        assert_eq!(machine.state().phase, Phase::Connecting);
        step(&mut machine, Progress::Choosing);
        step(&mut machine, Progress::Showing(Mode::Second));
        assert_eq!(machine.state().phase, Phase::Showing);
        machine
    }

    #[test]
    fn the_switch_alone_shows_nothing() {
        let mut machine = machine();
        assert_eq!(ask(&mut machine, Request::Turn(true)), []);
        let shows = open(&mut machine, FIRST);
        assert_eq!(shows, [Action::Show(FIRST.to_owned(), Mode::Second)]);
    }

    #[test]
    fn opening_a_page_shows_nothing_while_off() {
        let mut machine = machine();
        assert_eq!(open(&mut machine, FIRST), []);
        assert_eq!(machine.state().page, Page::Tv(FIRST.to_owned()));
    }

    #[test]
    fn turning_off_stops_and_ignores_late_steps() {
        let mut machine = showing();
        assert_eq!(ask(&mut machine, Request::Turn(false)), [Action::Stop]);
        step(&mut machine, Progress::Showing(Mode::Second));
        assert_eq!(machine.state().phase, Phase::Stopping);
        assert_eq!(end(&mut machine, None), []);
        assert_eq!(machine.state().phase, Phase::Idle);
        assert_eq!(machine.state().target, None);
    }

    #[test]
    fn another_tv_waits_for_the_end_of_the_first() {
        let mut machine = showing();
        ask(&mut machine, Request::Open(Page::Tvs));
        assert_eq!(open(&mut machine, SECOND), [Action::Stop]);
        let shows = end(&mut machine, None);
        assert_eq!(shows, [Action::Show(SECOND.to_owned(), Mode::Second)]);
        assert!(machine.state().is_on);
        assert_eq!(machine.state().target.as_deref(), Some(SECOND));
    }

    #[test]
    fn turning_off_forgets_the_tv_that_waits() {
        let mut machine = showing();
        open(&mut machine, SECOND);
        ask(&mut machine, Request::Turn(false));
        assert_eq!(end(&mut machine, None), []);
        assert!(!machine.state().is_on);
    }

    #[test]
    fn an_end_on_the_tv_keeps_its_page() {
        let mut machine = showing();
        end(&mut machine, None);
        assert_eq!(machine.state().page, Page::Tv(FIRST.to_owned()));
        assert!(!machine.state().is_on && machine.state().problem.is_none());
    }

    #[test]
    fn a_problem_names_the_tv_until_it_is_dismissed() {
        let mut machine = showing();
        end(&mut machine, Some(NO_ANSWER));
        let (title, advice) = machine.state().problem.clone().unwrap();
        assert_eq!(title, "No answer");
        assert!(advice.contains(FIRST), "{advice}");
        ask(&mut machine, Request::Dismiss);
        assert_eq!(machine.state().problem, None);
    }

    #[test]
    fn a_problem_does_not_end_the_show() {
        let mut machine = showing();
        step(&mut machine, Progress::Problem(NO_ANSWER));
        assert_eq!(machine.state().phase, Phase::Showing);
        assert!(machine.state().problem.is_some());
    }

    #[test]
    fn a_tv_that_left_does_not_answer() {
        let mut machine = machine();
        open(&mut machine, FIRST);
        machine.handle(Event::Found(Vec::new()));
        assert_eq!(ask(&mut machine, Request::Turn(true)), []);
        assert!(machine.state().problem.is_some() && !machine.state().is_on);
    }

    #[test]
    fn a_wrong_code_is_asked_for_again() {
        let mut machine = machine();
        open(&mut machine, FIRST);
        ask(&mut machine, Request::Turn(true));
        step(&mut machine, Progress::Code { is_pin: true });
        assert_eq!(machine.state().phase, Phase::Code);
        let answers = ask(&mut machine, Request::Enter("1111".to_owned()));
        assert_eq!(answers, [Action::Answer("1111".to_owned())]);
        assert_eq!(machine.state().phase, Phase::Checking);

        step(&mut machine, Progress::WrongCode);
        assert_eq!(machine.state().phase, Phase::Wrong);
        assert_eq!(ask(&mut machine, Request::Enter("1234".to_owned())), []);
        let answers = step(&mut machine, Progress::Code { is_pin: true });
        assert_eq!(answers, [Action::Answer("1234".to_owned())]);
        assert_eq!(machine.state().phase, Phase::Checking);
    }

    #[test]
    fn a_mode_is_saved_and_changes_what_is_shown() {
        let mut machine = machine();
        let saves = ask(&mut machine, Request::Choose(Mode::Window));
        assert_eq!(saves, [Action::Save(Mode::Window)]);
        let mut machine = showing();
        let actions = ask(&mut machine, Request::Choose(Mode::This));
        let expected = [Action::Change(Mode::This), Action::Save(Mode::This)];
        assert_eq!(actions, expected);
        step(&mut machine, Progress::Showing(Mode::Second));
        assert_eq!(machine.state().mode(), Mode::Second);
    }

    #[test]
    fn what_is_not_supported_is_not_used() {
        let mut machine = machine();
        open(&mut machine, FIRST);
        machine.handle(Event::Supported(vec![Capability::VirtualSpeaker]));
        assert_eq!(machine.state().mode(), Mode::This);
        assert!(machine.state().settings().is_on(Setting::Speaker));
        assert_eq!(ask(&mut machine, Request::Choose(Mode::Second)), []);

        machine.handle(Event::Supported(vec![Capability::VirtualScreen]));
        assert_eq!(machine.state().mode(), Mode::Second);
        assert!(!machine.state().settings().is_on(Setting::Speaker));
        let set = Request::Set(Setting::Speaker, false);
        assert_eq!(ask(&mut machine, set), []);

        machine.handle(Event::Supported(Vec::new()));
        let shows = ask(&mut machine, Request::Turn(true));
        assert_eq!(shows, [Action::Show(FIRST.to_owned(), Mode::This)]);
        assert_eq!(ask(&mut machine, Request::Choose(Mode::Second)), []);
        end(&mut machine, None);

        machine.handle(Event::Supported(vec![
            Capability::VirtualScreen,
            Capability::VirtualSpeaker,
        ]));
        assert_eq!(machine.state().mode(), Mode::Second);
        assert!(machine.state().settings().is_on(Setting::Speaker));
    }

    #[test]
    fn drivers_are_installed_when_nothing_is_shown() {
        let all = || vec![Capability::VirtualScreen, Capability::VirtualSpeaker];
        let mut machine = showing();
        machine.handle(Event::Supported(Vec::new()));
        assert_eq!(machine.state().drivers, Drivers::Missing);
        assert_eq!(ask(&mut machine, Request::Install), []);
        end(&mut machine, None);
        for (outcome, supported, drivers) in [
            (Outcome::Declined, Vec::new(), Drivers::Missing),
            (
                Outcome::Failed,
                vec![Capability::VirtualScreen],
                Drivers::Missing,
            ),
            (Outcome::Installed, Vec::new(), Drivers::Missing),
            (Outcome::Installed, all(), Drivers::Ready),
        ] {
            assert_eq!(ask(&mut machine, Request::Install), [Action::Install]);
            assert_eq!(ask(&mut machine, Request::Install), []);
            assert_eq!(ask(&mut machine, Request::Turn(true)), []);
            assert!(!machine.state().is_on);
            machine.handle(Event::Installed(outcome, Some(supported)));
            assert_eq!(machine.state().drivers, drivers);
            let has_failed = outcome == Outcome::Failed;
            assert_eq!(machine.state().problem.is_some(), has_failed);
            ask(&mut machine, Request::Dismiss);
        }
        assert_eq!(ask(&mut machine, Request::Install), []);
    }

    #[test]
    fn a_system_without_drivers_installs_none() {
        let mut machine = Machine::new(Saved::default(), Drivers::Unneeded, Update::Elsewhere);
        machine.handle(Event::Supported(Vec::new()));
        assert_eq!(machine.state().drivers, Drivers::Unneeded);
        assert_eq!(ask(&mut machine, Request::Install), []);
    }

    #[test]
    fn drivers_stay_hidden() {
        let mut machine = machine();
        machine.handle(Event::Supported(Vec::new()));
        let hides = ask(&mut machine, Request::HideDrivers);
        assert_eq!(hides, [Action::SaveDriversHidden]);
        assert!(machine.state().are_drivers_hidden);
        assert_eq!(ask(&mut machine, Request::Install), [Action::Install]);
    }

    #[test]
    fn settings_apply_at_once_or_wait_for_the_next_show() {
        let all = [
            Setting::Speaker,
            Setting::Pointer,
            Setting::Fill,
            Setting::BadNetwork,
        ];
        for live_pointer in [false, true] {
            let mut supported = vec![Capability::VirtualScreen, Capability::VirtualSpeaker];
            if live_pointer {
                supported.push(Capability::LivePointer);
            }
            for setting in all {
                let mut machine = machine();
                machine.handle(Event::Supported(supported.clone()));
                let is_on = !machine.state().settings().is_on(setting);
                let actions = ask(&mut machine, Request::Set(setting, is_on));
                assert!(matches!(actions[..], [Action::SaveSettings(_)]));
                assert_eq!(machine.state().settings().is_on(setting), is_on);

                let mut machine = showing();
                machine.handle(Event::Supported(supported.clone()));
                let actions = ask(&mut machine, Request::Set(setting, is_on));
                let waits = machine.state().waiting.contains(&setting);
                assert_eq!(
                    actions.contains(&Action::Apply(setting)),
                    setting.can_apply()
                );
                assert_eq!(waits, !setting.is_live(&supported));
                if setting == Setting::Pointer && !live_pointer {
                    step(&mut machine, Progress::Showing(Mode::Second));
                    assert_eq!(machine.state().waiting, [Setting::Pointer]);
                    step(&mut machine, Progress::Choosing);
                    step(&mut machine, Progress::Showing(Mode::Window));
                    assert_eq!(machine.state().waiting, []);
                    continue;
                }
                ask(&mut machine, Request::Set(setting, !is_on));
                assert_eq!(machine.state().waiting, []);
                ask(&mut machine, Request::Set(setting, is_on));
                end(&mut machine, None);
                assert_eq!(machine.state().waiting, []);
            }
        }
    }

    #[test]
    fn a_failed_speaker_switch_restores_the_active_speaker() {
        let mut machine = showing();
        assert_eq!(machine.state().settings().speaker(), Speaker::Virtual);
        ask(&mut machine, Request::Set(Setting::Speaker, false));
        assert_eq!(machine.state().settings().speaker(), Speaker::Existing);
        let actions = step(&mut machine, Progress::Speaker(Some(Speaker::Virtual)));
        assert_eq!(machine.state().phase, Phase::Showing);
        assert_eq!(machine.state().settings().speaker(), Speaker::Virtual);
        assert!(matches!(&actions[..], [Action::SaveSettings(s)] if s.is_on(Setting::Speaker)));
        let actions = step(&mut machine, Progress::Speaker(Some(Speaker::Virtual)));
        assert_eq!(actions, []);
    }

    #[test]
    fn the_pointer_is_fixed_when_a_screen_opens() {
        let mut machine = machine();
        machine.handle(Event::Supported(vec![Capability::VirtualScreen]));
        open(&mut machine, FIRST);
        ask(&mut machine, Request::Turn(true));
        step(&mut machine, Progress::Choosing);
        ask(&mut machine, Request::Set(Setting::Pointer, false));
        step(&mut machine, Progress::Showing(Mode::This));
        assert_eq!(machine.state().waiting, [Setting::Pointer]);
    }

    #[test]
    fn tvs_are_forgotten_only_when_nothing_is_shown() {
        let mut machine = showing();
        assert_eq!(ask(&mut machine, Request::Forget), []);
        end(&mut machine, None);
        assert_eq!(ask(&mut machine, Request::Forget), [Action::Forget]);
    }

    const NEW: Version = Version::new(0, 2, 0);

    fn fetching(mut machine: Machine) -> Machine {
        machine.handle(Event::Checked(Check::Newer(NEW)));
        assert_eq!(machine.state().update, Update::Ready(NEW));
        let actions = ask(&mut machine, Request::Update);
        assert_eq!(actions, [Action::FetchUpdate(NEW)]);
        machine.handle(Event::Update(Step::Percent(40)));
        assert_eq!(machine.state().update, Update::Downloading(NEW, 40));
        machine
    }

    #[test]
    fn an_update_is_fetched_and_installed() {
        let mut machine = fetching(machine());
        assert_eq!(ask(&mut machine, Request::Update), []);
        let actions = machine.handle(Event::Update(Step::Fetched));
        assert_eq!(actions, [Action::InstallUpdate(NEW)]);
        assert_eq!(machine.state().update, Update::Installing(NEW));
        assert_eq!(ask(&mut machine, Request::StopUpdate), []);
        open(&mut machine, FIRST);
        assert_eq!(ask(&mut machine, Request::Turn(true)), []);
        assert!(!machine.state().is_on);

        machine.handle(Event::Update(Step::Ended(Some(NO_ANSWER))));
        assert_eq!(machine.state().update, Update::Ready(NEW));
        assert!(machine.state().problem.is_some());
    }

    #[test]
    fn an_update_can_be_stopped() {
        let mut machine = fetching(machine());
        let actions = ask(&mut machine, Request::StopUpdate);
        assert_eq!(actions, [Action::StopUpdate]);
        assert_eq!(ask(&mut machine, Request::StopUpdate), []);
        machine.handle(Event::Update(Step::Percent(41)));
        assert_eq!(machine.state().update, Update::Stopping(NEW));
        assert_eq!(machine.handle(Event::Update(Step::Ended(None))), []);
        assert_eq!(machine.state().update, Update::Ready(NEW));
        assert!(machine.state().problem.is_none());
    }

    #[test]
    fn an_update_never_ends_a_show() {
        let mut machine = fetching(machine());
        open(&mut machine, FIRST);
        ask(&mut machine, Request::Turn(true));
        assert_eq!(machine.handle(Event::Update(Step::Fetched)), []);
        assert_eq!(machine.state().update, Update::Ready(NEW));
        assert_eq!(ask(&mut machine, Request::Update), []);
        assert_eq!(machine.state().update, Update::Ready(NEW));
    }

    #[test]
    fn only_a_check_tells_what_is_newest() {
        let mut machine = machine();
        assert_eq!(ask(&mut machine, Request::Check), []);
        for (check, update) in [
            (Check::Failed, Update::Unknown),
            (Check::Newest, Update::Newest),
        ] {
            machine.handle(Event::Checked(check));
            assert_eq!(machine.state().update, update);
            let settings = Request::Open(Page::Settings);
            assert_eq!(ask(&mut machine, settings), [Action::Check]);
            assert_eq!(machine.state().update, update);
            assert_eq!(ask(&mut machine, Request::Check), [Action::Check]);
            assert_eq!(machine.state().update, Update::Checking);
        }
        let mut machine = fetching(machine);
        machine.handle(Event::Checked(Check::Newest));
        assert_eq!(machine.state().update, Update::Downloading(NEW, 40));
        let settings = Request::Open(Page::Settings);
        assert_eq!(ask(&mut machine, settings), []);
    }

    #[test]
    fn names_modes_and_kinds() {
        for mode in Mode::ALL {
            assert_eq!(Mode::named(mode.name()), mode);
            assert_eq!(Mode::from(Source::from(mode).kind()), mode);
        }
        assert_eq!(Mode::named(""), Mode::Second);
        assert_eq!(kind(Some("AppleTV11,1")), "Apple TV");
        assert_eq!(kind(Some("Mac15,6")), "Mac");
        assert_eq!(kind(Some("OLED55C1")), "TV");
        assert_eq!(kind(None), "TV");
    }
}
