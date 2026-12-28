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
        #[qproperty(QString, note)]
        #[qproperty(bool, is_on, cxx_name = "isOn")]
        #[qproperty(bool, is_pin, cxx_name = "isPin")]
        #[qproperty(bool, is_dark, cxx_name = "isDark")]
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
        fn enter(self: Pin<&mut App>, code: &QString);
    }

    impl cxx_qt::Threading for App {}
}

use std::pin::Pin;

use cordless::{
    show, watch, Answer, CancellationToken, Code, End, Error, ErrorKind, Kind, Options, Receiver,
    Source, Step, Tv,
};
use cordless_storage::{Directory, Storage};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList, QVariant};

use crate::style;

const IDLE: &str = "idle";
const CONNECTING: &str = "connecting";
const APPROVAL: &str = "approval";
const CODE: &str = "code";
const CHOOSING: &str = "choosing";
const SHOWING: &str = "showing";
const INTERRUPTED: &str = "interrupted";
const STOPPING: &str = "stopping";

const SECOND: &str = "second";
const THIS: &str = "this";
const WINDOW: &str = "window";
const SAVED_MODE: &str = "mode";

pub struct Look {
    pub is_dark: Option<bool>,
    pub accent: Option<String>,
}

pub struct AppState {
    receivers: QList<QVariant>,
    opened: QString,
    target: QString,
    mode: QString,
    phase: QString,
    note: QString,
    is_on: bool,
    is_pin: bool,
    is_dark: bool,
    accent: QString,
    found: Vec<Receiver>,
    watching: CancellationToken,
    tv: Option<Tv>,
    answer: Option<Answer>,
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
            note: QString::default(),
            is_on: false,
            is_pin: true,
            is_dark: false,
            accent: QString::default(),
            found: Vec::new(),
            watching: CancellationToken::new(),
            tv: None,
            answer: None,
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
    fn begin(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        style::watch(move |look| {
            let _ = thread.queue(move |app| app.look(look));
        });
        let thread = self.qt_thread();
        let watching = self.watching.clone();
        std::thread::spawn(move || {
            let lists = watch(&watching).into_iter().flatten();
            for found in lists {
                if thread.queue(move |app| app.list(found)).is_err() {
                    return;
                }
            }
        });
    }

    fn look(mut self: Pin<&mut Self>, look: Look) {
        self.as_mut().set_is_dark(look.is_dark.unwrap_or(false));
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
        self.as_mut().set_note(QString::default());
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
        if let Some(storage) = Directory::for_app("cordless") {
            let _ = storage.save(SAVED_MODE, mode.to_string().as_bytes());
        }
    }

    fn turn(mut self: Pin<&mut Self>, on: bool) {
        self.as_mut().set_is_on(on);
        self.as_mut().set_note(QString::default());
        self.as_mut().rust_mut().next = None;
        let opened = self.opened.to_string();
        if !on {
            self.end();
        } else if !opened.is_empty() {
            self.act(opened);
        }
    }

    fn enter(mut self: Pin<&mut Self>, code: &QString) {
        if let Some(answer) = self.as_mut().rust_mut().answer.take() {
            answer.send(code.to_string());
            self.set_phase(CONNECTING.into());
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
            return self.ended("Not found");
        };
        self.as_mut().set_target(name.into());
        self.as_mut().set_phase(CONNECTING.into());
        let thread = self.qt_thread();
        match show(
            &receiver,
            source(&self.mode.to_string()),
            Options::default(),
        ) {
            Err(error) => self.ended(&describe(&error)),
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
            return self.ended(&match end {
                End::ByReceiver => "Ended on the TV".into(),
                End::Refused => "Nothing was chosen".into(),
                End::Failed(error) => describe(&error),
                _ => String::new(),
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
                CODE
            }
            Step::Opening(_) => CHOOSING,
            Step::Interrupted => INTERRUPTED,
            Step::Showing(kind) => {
                self.as_mut().set_mode(name(kind).into());
                SHOWING
            }
            _ => return,
        };
        self.set_phase(phase.into());
    }

    fn ended(mut self: Pin<&mut Self>, note: &str) {
        let mut state = self.as_mut().rust_mut();
        (state.tv, state.answer) = (None, None);
        let next = state.next.take();
        self.as_mut().set_target(QString::default());
        self.as_mut().set_phase(IDLE.into());
        if let Some(next) = next {
            return self.act(next);
        }
        self.as_mut().set_note(note.into());
        self.set_is_on(false);
    }
}

fn describe(error: &Error) -> String {
    let Error::Send(error) = error else {
        return error.to_string();
    };
    let known = match error.kind() {
        ErrorKind::NotAccepted => "Not accepted",
        ErrorKind::WrongCode => "Wrong code",
        ErrorKind::Unreachable | ErrorKind::NotFound => "Does not answer",
        ErrorKind::NotAllowed => "Does not allow this computer",
        ErrorKind::HomeMembersOnly => "Allows only members of its Apple Home",
        ErrorKind::OwnerOnly => "Allows only its own user",
        _ => return error.to_string(),
    };
    known.into()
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
    let storage = Directory::for_app("cordless");
    let saved = storage.and_then(|s| s.load(SAVED_MODE).ok().flatten());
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
