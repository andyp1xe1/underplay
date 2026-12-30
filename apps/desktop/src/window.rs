// Translates between `control` and the interface.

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
        #[qproperty(QString, tray)]
        type App = super::Window;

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

        #[qinvokable]
        #[cxx_name = "isFirstHide"]
        fn is_first_hide(self: &App) -> bool;

        #[qsignal]
        fn called(self: Pin<&mut App>);
    }

    impl cxx_qt::Threading for App {}
}

use std::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList, QVariant};

use crate::control::{devices, start, Control, Drivers, Mode, Phase, Request, State, Tv};
use crate::platform::{self, Look};

const SAVED_HIDE: &str = "hidden";

pub struct Window {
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
    tray: QString,
    control: Option<Control>,
    listed: Vec<Tv>,
}

impl Default for Window {
    fn default() -> Window {
        let look = platform::look();
        Window {
            receivers: QList::default(),
            opened: QString::default(),
            target: QString::default(),
            mode: Mode::Second.name().into(),
            phase: phase(Phase::Idle).into(),
            has_problem: false,
            problem: QString::default(),
            advice: QString::default(),
            drivers: QString::default(),
            is_on: false,
            is_pin: true,
            is_dark: look.is_dark,
            is_bar_dark: look.is_bar_dark,
            accent: look.accent.unwrap_or_default().into(),
            tray: platform::TRAY.into(),
            control: None,
            listed: Vec::new(),
        }
    }
}

impl bridge::App {
    #[allow(clippy::disallowed_methods)]
    fn begin(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        platform::watch(move |look| {
            let _ = thread.queue(move |app| app.look(look));
        });
        let thread = self.qt_thread();
        platform::called(move || {
            let _ = thread.queue(|app| app.called());
        });
        let (control, states) = start();
        if let Ok(state) = states.recv() {
            self.as_mut().draw(state);
        }
        self.as_mut().rust_mut().control = Some(control);
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            for state in states {
                if thread.queue(move |app| app.draw(state)).is_err() {
                    return;
                }
            }
        });
    }

    fn look(mut self: Pin<&mut Self>, look: Look) {
        self.as_mut().set_is_dark(look.is_dark);
        self.as_mut().set_is_bar_dark(look.is_bar_dark);
        self.set_accent(look.accent.unwrap_or_default().into());
    }

    fn draw(mut self: Pin<&mut Self>, state: State) {
        if state.tvs != self.listed {
            self.as_mut().list(state.tvs);
        }
        self.as_mut()
            .set_opened(state.opened.unwrap_or_default().into());
        self.as_mut()
            .set_target(state.target.unwrap_or_default().into());
        self.as_mut().set_mode(state.mode.name().into());
        self.as_mut().set_is_pin(state.is_pin);
        self.as_mut().set_is_on(state.is_on);
        self.as_mut().set_drivers(drivers(state.drivers).into());
        self.as_mut().set_phase(phase(state.phase).into());
        let has_problem = state.problem.is_some();
        if let Some((problem, advice)) = state.problem {
            self.as_mut().set_problem(problem.into());
            self.as_mut().set_advice(advice.into());
        }
        self.set_has_problem(has_problem);
    }

    fn list(mut self: Pin<&mut Self>, tvs: Vec<Tv>) {
        let mut receivers = QList::<QVariant>::default();
        for tv in &tvs {
            let mut row = QStringList::default();
            row.append(tv.name.as_str().into());
            row.append(tv.kind.into());
            receivers.append(QVariant::from(&row));
        }
        self.as_mut().rust_mut().listed = tvs;
        self.set_receivers(receivers);
    }

    fn ask(&self, request: Request) {
        if let Some(control) = &self.control {
            control.ask(request);
        }
    }

    fn open(self: Pin<&mut Self>, name: &QString) {
        self.ask(Request::Open(name.to_string()));
    }

    fn back(self: Pin<&mut Self>) {
        self.ask(Request::Back);
    }

    fn choose(self: Pin<&mut Self>, mode: &QString) {
        self.ask(Request::Choose(Mode::named(&mode.to_string())));
    }

    fn turn(self: Pin<&mut Self>, on: bool) {
        self.ask(Request::Turn(on));
    }

    fn dismiss(self: Pin<&mut Self>) {
        self.ask(Request::Dismiss);
    }

    fn install(self: Pin<&mut Self>) {
        self.ask(Request::Install);
    }

    fn enter(self: Pin<&mut Self>, code: &QString) {
        self.ask(Request::Enter(code.to_string()));
    }

    fn is_first_hide(&self) -> bool {
        let storage = devices::storage();
        let is_first = matches!(storage.load(SAVED_HIDE), Ok(None));
        is_first && storage.save(SAVED_HIDE, b"1").is_ok()
    }
}

fn phase(phase: Phase) -> &'static str {
    match phase {
        Phase::Idle => "idle",
        Phase::Connecting => "connecting",
        Phase::Approval => "approval",
        Phase::Code => "code",
        Phase::Checking => "checking",
        Phase::Wrong => "wrong",
        Phase::Choosing => "choosing",
        Phase::Showing => "showing",
        Phase::Interrupted => "interrupted",
        Phase::Stopping => "stopping",
    }
}

fn drivers(drivers: Drivers) -> &'static str {
    match drivers {
        Drivers::Ready => "",
        Drivers::Missing => "missing",
        Drivers::Installing => "installing",
        Drivers::Failed => "failed",
    }
}
