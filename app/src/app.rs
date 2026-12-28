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
        #[qproperty(QString, page)]
        #[qproperty(QString, what)]
        #[qproperty(QString, current)]
        #[qproperty(QString, status)]
        #[qproperty(QString, failed)]
        #[qproperty(QString, problem)]
        #[qproperty(bool, is_pin, cxx_name = "isPin")]
        #[qproperty(bool, is_checking, cxx_name = "isChecking")]
        #[qproperty(bool, is_stopping, cxx_name = "isStopping")]
        #[qproperty(bool, is_dark, cxx_name = "isDark")]
        #[qproperty(QString, accent)]
        type App = super::AppState;

        #[qinvokable]
        fn begin(self: Pin<&mut App>);

        #[qinvokable]
        fn show(self: Pin<&mut App>, name: &QString);

        #[qinvokable]
        fn enter(self: Pin<&mut App>, code: &QString);

        #[qinvokable]
        fn stop(self: Pin<&mut App>);
    }

    impl cxx_qt::Threading for App {}
}

use std::pin::Pin;

use cordless_send::{watch, CancellationToken, Code, Receiver};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList, QVariant};

use crate::show::{Problem, Show, Step, What};
use crate::style;

const CHOOSE: &str = "choose";
const CODE: &str = "code";
const SHOWING: &str = "showing";

pub struct Look {
    pub is_dark: Option<bool>,
    pub accent: Option<String>,
}

pub struct AppState {
    receivers: QList<QVariant>,
    page: QString,
    what: QString,
    current: QString,
    status: QString,
    failed: QString,
    problem: QString,
    is_pin: bool,
    is_checking: bool,
    is_stopping: bool,
    is_dark: bool,
    accent: QString,
    found: Vec<Receiver>,
    watching: CancellationToken,
    show: Option<Show>,
}

impl Default for AppState {
    fn default() -> AppState {
        AppState {
            receivers: QList::default(),
            page: CHOOSE.into(),
            what: "second".into(),
            current: QString::default(),
            status: QString::default(),
            failed: QString::default(),
            problem: QString::default(),
            is_pin: true,
            is_checking: false,
            is_stopping: false,
            is_dark: false,
            accent: QString::default(),
            found: Vec::new(),
            watching: CancellationToken::new(),
            show: None,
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

    fn show(mut self: Pin<&mut Self>, name: &QString) {
        let wanted = name.to_string();
        let receiver = self.found.iter().find(|r| r.name() == wanted).cloned();
        let Some(receiver) = receiver.filter(|_| self.show.is_none()) else {
            return;
        };
        let what = match self.what.to_string().as_str() {
            "this" => What::ThisScreen,
            "window" => What::Window,
            _ => What::SecondScreen,
        };
        self.as_mut().set_failed(QString::default());
        self.as_mut().set_current(name.clone());
        self.as_mut().set_status("Connecting".into());
        let thread = self.qt_thread();
        let show = Show::start(receiver, what, move |step| {
            let _ = thread.queue(move |app| app.step(step));
        });
        self.rust_mut().show = Some(show);
    }

    fn enter(mut self: Pin<&mut Self>, code: &QString) {
        if let Some(show) = &self.show {
            show.enter(code.to_string());
            self.as_mut().set_is_checking(true);
        }
    }

    fn stop(mut self: Pin<&mut Self>) {
        if let Some(show) = &mut self.as_mut().rust_mut().show {
            show.stop();
        } else {
            return;
        }
        self.set_is_stopping(true);
    }

    fn step(mut self: Pin<&mut Self>, step: Step) {
        match step {
            Step::Waiting => self.set_status("Choose Accept if it asks".into()),
            Step::Code(code) => {
                self.as_mut().set_is_checking(false);
                self.as_mut().set_is_pin(code == Code::Pin);
                self.set_page(CODE.into());
            }
            Step::Choosing => {
                self.as_mut().set_page(CHOOSE.into());
                self.set_status("Opening the screen".into());
            }
            Step::Showing => {
                self.as_mut().set_status(QString::default());
                self.set_page(SHOWING.into());
            }
            Step::Interrupted => self.set_status("Connection lost. Trying again".into()),
            Step::Ended(problem) => self.ended(problem),
        }
    }

    fn ended(mut self: Pin<&mut Self>, problem: Option<Problem>) {
        self.as_mut().rust_mut().show = None;
        if let Some(Problem(problem)) = problem {
            let current = self.current.clone();
            self.as_mut().set_problem(problem.into());
            self.as_mut().set_failed(current);
        }
        self.as_mut().set_is_checking(false);
        self.as_mut().set_is_stopping(false);
        self.as_mut().set_current(QString::default());
        self.set_page(CHOOSE.into());
    }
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
    use super::kind;

    #[test]
    fn names_the_kinds_of_receivers() {
        assert_eq!(kind(Some("AppleTV11,1")), "Apple TV");
        assert_eq!(kind(Some("Mac15,6")), "Mac");
        assert_eq!(kind(Some("OLED55C1")), "TV");
        assert_eq!(kind(None), "TV");
    }
}
