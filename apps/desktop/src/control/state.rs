// Decides what follows from an event, without doing it.
//
// An update is not installed while something is shown, because the installer ends the application.

use underplay::{Kind, Receiver, Source};

use super::problem::{Problem, NO_ANSWER};
use super::settings::{Setting, Settings};
use super::updates::{Check, Step, Version};
use crate::platform::Outcome;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub tvs: Vec<Tv>,
    pub page: Page,
    /// The one that is shown on, or connected.
    pub target: Option<String>,
    pub mode: Mode,
    pub phase: Phase,
    /// With advice.
    pub problem: Option<(&'static str, String)>,
    pub drivers: Drivers,
    pub is_on: bool,
    pub is_pin: bool,
    pub settings: Settings,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drivers {
    Ready,
    Missing,
    Installing,
    Failed,
}

#[derive(Debug)]
pub enum Request {
    Open(Page),
    Choose(Mode),
    Turn(bool),
    Enter(String),
    Dismiss,
    Install,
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
    Ended {
        problem: Option<Problem>,
        are_drivers_missing: bool,
    },
    Installed(Outcome),
    Saved {
        are_tvs_saved: bool,
    },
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
    Fit,
    SaveSettings,
    Forget,
    Check,
    FetchUpdate(Version),
    StopUpdate,
    InstallUpdate(Version),
}

pub struct Machine {
    state: State,
    used: Option<Settings>,
    is_asked: bool,
    entered: Option<String>,
    next: Option<String>,
}

impl Machine {
    pub fn new(
        mode: Mode,
        settings: Settings,
        are_drivers_missing: bool,
        update: Update,
    ) -> Machine {
        let drivers = match are_drivers_missing {
            true => Drivers::Missing,
            false => Drivers::Ready,
        };
        Machine {
            state: State {
                tvs: Vec::new(),
                page: Page::Tvs,
                target: None,
                mode,
                phase: Phase::Idle,
                problem: None,
                drivers,
                is_on: false,
                is_pin: true,
                settings,
                waiting: Vec::new(),
                are_tvs_saved: false,
                update,
            },
            used: None,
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
            Event::Ended {
                problem,
                are_drivers_missing,
            } => self.ended(problem, are_drivers_missing),
            Event::Installed(outcome) => {
                self.state.drivers = match outcome {
                    Outcome::Installed => Drivers::Ready,
                    Outcome::Declined => Drivers::Missing,
                    Outcome::Failed => Drivers::Failed,
                };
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
                self.state.drivers = Drivers::Installing;
                Some(Action::Install)
            }
            Request::Set(setting, is_on) => {
                self.state.settings.set(setting, is_on);
                self.compare();
                let fit = (setting == Setting::Fill && self.is_running()).then_some(Action::Fit);
                return fit.into_iter().chain([Action::SaveSettings]).collect();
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
        self.state.waiting = used.map_or_else(Vec::new, |used| self.state.settings.waiting(used));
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
        let is_ready = self.state.drivers == Drivers::Ready && !is_installing;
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
            return self.ended(Some(NO_ANSWER), false);
        }
        self.state.phase = Phase::Connecting;
        self.used = Some(self.state.settings.clone());
        Some(Action::Show(name, self.state.mode))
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
            Progress::Choosing => Phase::Choosing,
            Progress::Interrupted => Phase::Interrupted,
            Progress::Showing(mode) => {
                self.state.mode = mode;
                Phase::Showing
            }
            Progress::Problem(problem) => {
                self.report(problem);
                return None;
            }
            Progress::Other => return None,
        };
        None
    }

    fn ended(&mut self, problem: Option<Problem>, are_drivers_missing: bool) -> Option<Action> {
        match problem {
            Some(_) if are_drivers_missing => {
                self.state.drivers = Drivers::Missing;
                self.state.page = Page::Tvs;
                self.next = None;
            }
            Some(problem) => self.report(problem),
            None => {}
        }
        self.state.target = None;
        self.state.phase = Phase::Idle;
        self.used = None;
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
        let mut machine = Machine::new(Mode::Second, Settings::default(), false, Update::Checking);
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
        machine.handle(Event::Ended {
            problem,
            are_drivers_missing: false,
        })
    }

    fn showing() -> Machine {
        let mut machine = machine();
        open(&mut machine, FIRST);
        let actions = ask(&mut machine, Request::Turn(true));
        assert_eq!(actions, [Action::Show(FIRST.to_owned(), Mode::Second)]);
        assert_eq!(machine.state().phase, Phase::Connecting);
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
        assert_eq!(machine.state().mode, Mode::Second);
    }

    #[test]
    fn nothing_is_shown_without_drivers() {
        let mut machine = Machine::new(Mode::Second, Settings::default(), true, Update::Elsewhere);
        ask(&mut machine, Request::Turn(true));
        assert!(!machine.state().is_on);
        assert_eq!(ask(&mut machine, Request::Install), [Action::Install]);
        assert_eq!(machine.state().drivers, Drivers::Installing);
        for (outcome, drivers) in [
            (Outcome::Declined, Drivers::Missing),
            (Outcome::Failed, Drivers::Failed),
            (Outcome::Installed, Drivers::Ready),
        ] {
            machine.handle(Event::Installed(outcome));
            assert_eq!(machine.state().drivers, drivers);
        }
    }

    #[test]
    fn missing_drivers_return_to_the_list() {
        let mut machine = showing();
        machine.handle(Event::Ended {
            problem: Some(NO_ANSWER),
            are_drivers_missing: true,
        });
        let state = machine.state();
        assert_eq!((state.drivers, &state.page), (Drivers::Missing, &Page::Tvs));
        assert!(state.problem.is_none() && !state.is_on);
    }

    #[test]
    fn settings_wait_for_the_next_show_except_fill() {
        let mut machine = machine();
        let set =
            |machine: &mut Machine, setting, is_on| ask(machine, Request::Set(setting, is_on));
        let saves = set(&mut machine, Setting::Fill, true);
        assert_eq!(saves, [Action::SaveSettings]);
        assert!(machine.state().settings.is_on(Setting::Fill));

        let mut machine = showing();
        ask(&mut machine, Request::Open(Page::Settings));
        assert_eq!(machine.state().phase, Phase::Showing);
        let actions = set(&mut machine, Setting::Fill, true);
        assert_eq!(actions, [Action::Fit, Action::SaveSettings]);
        assert_eq!(machine.state().waiting, []);
        set(&mut machine, Setting::Pointer, false);
        assert_eq!(machine.state().waiting, [Setting::Pointer]);
        set(&mut machine, Setting::Pointer, true);
        assert_eq!(machine.state().waiting, []);
        set(&mut machine, Setting::SoundHere, true);
        end(&mut machine, None);
        assert_eq!(machine.state().waiting, []);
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
