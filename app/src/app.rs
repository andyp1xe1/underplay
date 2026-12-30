#[cxx_qt::bridge]
mod bridge {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qlist.h");
        type QList_QVariant = cxx_qt_lib::QList<cxx_qt_lib::QVariant>;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QList_QVariant, receivers)]
        #[qproperty(QString, opened)]
        #[qproperty(QString, target)]
        #[qproperty(QString, mode)]
        #[qproperty(QString, phase)]
        #[qproperty(bool, has_problem, cxx_name = "hasProblem")]
        #[qproperty(QString, problem)]
        #[qproperty(QString, advice)]
        #[qproperty(QString, drivers)]
        #[qproperty(bool, is_on, cxx_name = "isOn")]
        #[qproperty(bool, is_pin, cxx_name = "isPin")]
        #[qproperty(bool, is_dark, cxx_name = "isDark")]
        #[qproperty(bool, is_bar_dark, cxx_name = "isBarDark")]
        #[qproperty(QString, accent)]
        type App = super::AppState;

        #[qinvokable]
        fn begin(self: Pin<&mut App>);

        #[qinvokable]
        fn open(self: Pin<&mut App>, name: &QString);

        #[qinvokable]
        fn back(self: Pin<&mut App>);

        #[qinvokable]
        fn choose(self: Pin<&mut App>, mode: &QString);

        #[qinvokable]
        fn turn(self: Pin<&mut App>, on: bool);

        #[qinvokable]
        fn dismiss(self: Pin<&mut App>);

        #[qinvokable]
        fn install(self: Pin<&mut App>);

        #[qinvokable]
        fn enter(self: Pin<&mut App>, code: &QString);

        /// Whether the window is hidden for the first time.
        #[qinvokable]
        #[cxx_name = "isFirstHide"]
        fn is_first_hide(self: &App) -> bool;

        /// The application was started again.
        #[qsignal]
        fn called(self: Pin<&mut App>);
    }

    impl cxx_qt::Threading for App {}
}

use std::pin::Pin;

use cordless::{
    show, Answer, CancellationToken, Code, End, Error, ErrorKind, Kind, Receiver, Source, Step, Tv,
};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList, QVariant};

use crate::drivers::{self, Outcome};
use crate::{devices, instance, style};

const IDLE: &str = "idle";
const CONNECTING: &str = "connecting";
const APPROVAL: &str = "approval";
const CODE: &str = "code";
const CHECKING: &str = "checking";
const WRONG: &str = "wrong";
const CHOOSING: &str = "choosing";
const SHOWING: &str = "showing";
const INTERRUPTED: &str = "interrupted";
const STOPPING: &str = "stopping";

const MISSING: &str = "missing";
const INSTALLING: &str = "installing";
const FAILED: &str = "failed";

const SECOND: &str = "second";
const THIS: &str = "this";
const WINDOW: &str = "window";
const SAVED_MODE: &str = "mode";
const SAVED_HIDE: &str = "hidden";

type Problem = (&'static str, &'static str);

const TV: &str = "{tv}";
const NOT_ALLOWED: &str = "Not allowed";
const NO_ANSWER: Problem = (
    "No answer",
    "Check that {tv} is on, and on the same network.",
);
const OTHER: Problem = ("Something went wrong", "Turn it on again.");

pub struct Look {
    pub is_dark: Option<bool>,
    pub is_bar_dark: Option<bool>,
    pub accent: Option<String>,
}

pub struct AppState {
    receivers: QList<QVariant>,
    opened: QString,
    target: QString,
    mode: QString,
    phase: QString,
    has_problem: bool,
    problem: QString,
    advice: QString,
    drivers: QString,
    is_on: bool,
    is_pin: bool,
    is_dark: bool,
    is_bar_dark: bool,
    accent: QString,
    found: Vec<Receiver>,
    watching: CancellationToken,
    tv: Option<Tv>,
    answer: Option<Answer>,
    entered: Option<String>,
    next: Option<String>,
}

impl Default for AppState {
    fn default() -> AppState {
        AppState {
            receivers: QList::default(),
            opened: QString::default(),
            target: QString::default(),
            mode: name(saved_mode().kind()).into(),
            phase: IDLE.into(),
            has_problem: false,
            problem: QString::default(),
            advice: QString::default(),
            drivers: QString::default(),
            is_on: false,
            is_pin: true,
            is_dark: false,
            is_bar_dark: true,
            accent: QString::default(),
            found: Vec::new(),
            watching: CancellationToken::new(),
            tv: None,
            answer: None,
            entered: None,
            next: None,
        }
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.watching.cancel();
    }
}

impl bridge::App {
    #[allow(clippy::disallowed_methods)]
    fn begin(mut self: Pin<&mut Self>) {
        if drivers::are_missing() {
            self.as_mut().set_drivers(MISSING.into());
        }
        let thread = self.qt_thread();
        style::watch(move |look| {
            let _ = thread.queue(move |app| app.look(look));
        });
        let thread = self.qt_thread();
        instance::watch(move || {
            let _ = thread.queue(|app| app.called());
        });
        let thread = self.qt_thread();
        let watching = self.watching.clone();
        std::thread::spawn(move || {
            for found in devices::lists(&watching) {
                if thread.queue(move |app| app.list(found)).is_err() {
                    return;
                }
            }
        });
    }

    fn look(mut self: Pin<&mut Self>, look: Look) {
        self.as_mut().set_is_dark(look.is_dark.unwrap_or(false));
        let is_bar_dark = look.is_bar_dark.or(look.is_dark);
        self.as_mut().set_is_bar_dark(is_bar_dark.unwrap_or(true));
        self.set_accent(look.accent.unwrap_or_default().into());
    }

    fn list(mut self: Pin<&mut Self>, found: Vec<Receiver>) {
        let mut shown = QList::<QVariant>::default();
        for receiver in &found {
            let mut row = QStringList::default();
            for text in [receiver.name(), kind(receiver.model()).to_owned()] {
                row.append(text.into());
            }
            shown.append(QVariant::from(&row));
        }
        self.as_mut().rust_mut().found = found;
        self.set_receivers(shown);
    }

    fn open(mut self: Pin<&mut Self>, name: &QString) {
        self.as_mut().set_opened(name.clone());
        if self.is_on && self.target != *name {
            self.act(name.to_string());
        }
    }

    fn back(self: Pin<&mut Self>) {
        self.set_opened(QString::default());
    }

    fn choose(mut self: Pin<&mut Self>, mode: &QString) {
        self.as_mut().set_mode(mode.clone());
        if let Some(tv) = &self.tv {
            tv.change(source(&mode.to_string()));
        }
        let _ = devices::storage().save(SAVED_MODE, mode.to_string().as_bytes());
    }

    fn turn(mut self: Pin<&mut Self>, on: bool) {
        self.as_mut().set_is_on(on);
        self.as_mut().rust_mut().next = None;
        let opened = self.opened.to_string();
        if !on {
            self.end();
        } else if !opened.is_empty() {
            self.act(opened);
        }
    }

    fn is_first_hide(&self) -> bool {
        let storage = devices::storage();
        let is_first = matches!(storage.load(SAVED_HIDE), Ok(None));
        is_first && storage.save(SAVED_HIDE, b"1").is_ok()
    }

    fn dismiss(self: Pin<&mut Self>) {
        self.set_has_problem(false);
    }

    #[allow(clippy::disallowed_methods)]
    fn install(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        self.set_drivers(INSTALLING.into());
        std::thread::spawn(move || {
            let outcome = drivers::install();
            let _ = thread.queue(move |app| {
                app.set_drivers(match outcome {
                    Outcome::Installed => QString::default(),
                    Outcome::Declined => MISSING.into(),
                    Outcome::Failed => FAILED.into(),
                });
            });
        });
    }

    fn enter(mut self: Pin<&mut Self>, code: &QString) {
        self.as_mut().rust_mut().entered = Some(code.to_string());
        self.as_mut().set_phase(CHECKING.into());
        self.answer();
    }

    fn answer(self: Pin<&mut Self>) {
        let mut state = self.rust_mut();
        if state.answer.is_none() {
            return;
        }
        if let Some(code) = state.entered.take() {
            if let Some(answer) = state.answer.take() {
                answer.send(code);
            }
        }
    }

    fn end(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().answer = None;
        if let Some(tv) = &self.tv {
            tv.stop();
            self.set_phase(STOPPING.into());
        }
    }

    #[allow(clippy::disallowed_methods)]
    fn act(mut self: Pin<&mut Self>, name: String) {
        if self.tv.is_some() {
            self.as_mut().rust_mut().next = Some(name);
            return self.end();
        }
        let receiver = self.found.iter().find(|r| r.name() == name).cloned();
        let Some(receiver) = receiver else {
            return self.ended(Some(NO_ANSWER));
        };
        self.as_mut().set_target(name.into());
        self.as_mut().set_has_problem(false);
        self.as_mut().set_phase(CONNECTING.into());
        let thread = self.qt_thread();
        match show(
            &receiver,
            source(&self.mode.to_string()),
            devices::options(),
        ) {
            Err(error) => self.ended(Some(explain(&error))),
            Ok((tv, steps)) => {
                self.rust_mut().tv = Some(tv);
                std::thread::spawn(move || {
                    for step in steps {
                        let _ = thread.queue(move |app| app.step(step));
                    }
                });
            }
        }
    }

    fn step(mut self: Pin<&mut Self>, step: Step) {
        if let Step::Ended(end) = step {
            return self.ended(match end {
                End::Failed(error) => Some(explain(&error)),
                _ => None,
            });
        }
        if self.phase == STOPPING.into() {
            return;
        }
        let phase = match step {
            Step::AwaitingApproval => APPROVAL,
            Step::Code(code, answer) => {
                self.as_mut().set_is_pin(code == Code::Pin);
                self.as_mut().rust_mut().answer = Some(answer);
                if self.entered.is_some() {
                    return self.answer();
                }
                CODE
            }
            Step::WrongCode => WRONG,
            Step::Opening(_) => CHOOSING,
            Step::Interrupted => INTERRUPTED,
            Step::Showing(kind) => {
                self.as_mut().set_mode(name(kind).into());
                SHOWING
            }
            Step::Problem(error) => return self.report(explain(&error)),
            _ => return,
        };
        self.set_phase(phase.into());
    }

    fn ended(mut self: Pin<&mut Self>, problem: Option<Problem>) {
        match problem {
            Some(_) if drivers::are_missing() => {
                self.as_mut().set_drivers(MISSING.into());
                self.as_mut().set_opened(QString::default());
            }
            Some(problem) => self.as_mut().report(problem),
            None => {}
        }
        let mut state = self.as_mut().rust_mut();
        (state.tv, state.answer, state.entered) = (None, None, None);
        let next = state.next.take();
        self.as_mut().set_target(QString::default());
        self.as_mut().set_phase(IDLE.into());
        if let Some(next) = next {
            return self.act(next);
        }
        self.set_is_on(false);
    }

    fn report(mut self: Pin<&mut Self>, (problem, advice): Problem) {
        let advice = advice.replace(TV, &self.target.to_string());
        self.as_mut().set_problem(problem.into());
        self.as_mut().set_advice(advice.into());
        self.set_has_problem(true);
    }
}

fn explain(error: &Error) -> Problem {
    eprintln!("{error}");
    match error {
        Error::Send(error) => match error.kind() {
            ErrorKind::NotAccepted => ("Not accepted", "Choose Accept on {tv} when it asks."),
            ErrorKind::WrongCode => ("Wrong code", "Wait a minute, then turn it on again."),
            ErrorKind::Unreachable | ErrorKind::NotFound => NO_ANSWER,
            ErrorKind::NotAllowed => (NOT_ALLOWED, "Check the AirPlay settings of {tv}."),
            ErrorKind::HomeMembersOnly => (NOT_ALLOWED, "{tv} is only for members of its home."),
            ErrorKind::OwnerOnly => (NOT_ALLOWED, "{tv} is only for its own user."),
            _ => OTHER,
        },
        Error::Lost(_) => ("Connection lost", "{tv} did not come back."),
        Error::Encode(_) => ("No picture", "This computer could not make the video."),
        Error::Screen(_) => ("No picture", "The screen or window could not be shown."),
        Error::Speaker(_) => ("No sound", "Only the picture is on {tv}."),
        _ => OTHER,
    }
}

fn source(mode: &str) -> Source {
    match mode {
        THIS => Source::Existing,
        WINDOW => Source::Window,
        _ => Source::Virtual,
    }
}

fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::Existing => THIS,
        Kind::Window => WINDOW,
        _ => SECOND,
    }
}

fn saved_mode() -> Source {
    let saved = devices::storage().load(SAVED_MODE).ok().flatten();
    source(&String::from_utf8_lossy(&saved.unwrap_or_default()))
}

fn kind(model: Option<&str>) -> &str {
    match model {
        Some(model) if model.starts_with("AppleTV") => "Apple TV",
        Some(model) if model.starts_with("Mac") || model.starts_with("iMac") => "Mac",
        _ => "TV",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_kinds_of_receivers() {
        assert_eq!(kind(Some("AppleTV11,1")), "Apple TV");
        assert_eq!(kind(Some("Mac15,6")), "Mac");
        assert_eq!(kind(Some("OLED55C1")), "TV");
        assert_eq!(kind(None), "TV");
    }

    #[test]
    fn every_mode_has_a_name() {
        for kind in [Kind::Virtual, Kind::Existing, Kind::Window] {
            assert_eq!(source(name(kind)).kind(), kind);
        }
        assert_eq!(source("").kind(), Kind::Virtual);
    }
}
