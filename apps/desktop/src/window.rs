// Translates between `control` and the interface.

#[cxx_qt::bridge]
mod bridge {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qlist.h");
        type QList_QVariant = cxx_qt_lib::QList<cxx_qt_lib::QVariant>;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QList_QVariant, receivers)]
        #[qproperty(QString, page)]
        #[qproperty(QString, opened)]
        #[qproperty(QString, target)]
        #[qproperty(QString, mode)]
        #[qproperty(QString, phase)]
        #[qproperty(bool, has_problem, cxx_name = "hasProblem")]
        #[qproperty(QString, problem)]
        #[qproperty(QString, advice)]
        #[qproperty(QStringList, supported)]
        #[qproperty(QString, drivers)]
        #[qproperty(bool, are_drivers_hidden, cxx_name = "areDriversHidden")]
        #[qproperty(bool, is_on, cxx_name = "isOn")]
        #[qproperty(bool, is_pin, cxx_name = "isPin")]
        #[qproperty(bool, is_dark, cxx_name = "isDark")]
        #[qproperty(bool, is_bar_dark, cxx_name = "isBarDark")]
        #[qproperty(QString, accent)]
        #[qproperty(QString, tray)]
        #[qproperty(QStringList, settings)]
        #[qproperty(QStringList, waiting)]
        #[qproperty(bool, are_tvs_saved, cxx_name = "areTvsSaved")]
        #[qproperty(QString, update)]
        #[qproperty(i32, percent)]
        #[qproperty(QString, new_version, cxx_name = "newVersion")]
        #[qproperty(QString, version, READ, CONSTANT)]
        #[qproperty(QString, author, READ, CONSTANT)]
        #[qproperty(QString, website, READ, CONSTANT)]
        #[qproperty(QString, licenses, READ, CONSTANT)]
        #[qproperty(QString, log, READ, CONSTANT)]
        type App = super::Window;

        #[qinvokable]
        fn begin(self: Pin<&mut App>);

        #[qinvokable]
        fn open(self: Pin<&mut App>, name: &QString);

        #[qinvokable]
        fn back(self: Pin<&mut App>);

        #[qinvokable]
        #[cxx_name = "openSettings"]
        fn open_settings(self: Pin<&mut App>);

        #[qinvokable]
        fn set(self: Pin<&mut App>, setting: &QString, on: bool);

        #[qinvokable]
        fn forget(self: Pin<&mut App>);

        #[qinvokable]
        fn check(self: Pin<&mut App>);

        #[qinvokable]
        #[cxx_name = "startUpdate"]
        fn start_update(self: Pin<&mut App>);

        #[qinvokable]
        #[cxx_name = "stopUpdate"]
        fn stop_update(self: Pin<&mut App>);

        #[qinvokable]
        fn choose(self: Pin<&mut App>, mode: &QString);

        #[qinvokable]
        fn turn(self: Pin<&mut App>, on: bool);

        #[qinvokable]
        fn dismiss(self: Pin<&mut App>);

        #[qinvokable]
        fn install(self: Pin<&mut App>);

        #[qinvokable]
        #[cxx_name = "hideDrivers"]
        fn hide_drivers(self: Pin<&mut App>);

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

use std::path::PathBuf;
use std::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList, QUrl, QVariant};
use underplay::Capability;

use crate::control::{
    devices, start, Control, Drivers, Mode, Page, Phase, Request, Setting, State, Tv, Update,
};
use crate::logs;
use crate::platform::{self, Look};

const SAVED_HIDE: &str = "hidden";

pub struct Window {
    receivers: QList<QVariant>,
    page: QString,
    opened: QString,
    target: QString,
    mode: QString,
    phase: QString,
    has_problem: bool,
    problem: QString,
    advice: QString,
    supported: QStringList,
    drivers: QString,
    are_drivers_hidden: bool,
    is_on: bool,
    is_pin: bool,
    is_dark: bool,
    is_bar_dark: bool,
    accent: QString,
    tray: QString,
    settings: QStringList,
    waiting: QStringList,
    are_tvs_saved: bool,
    update: QString,
    percent: i32,
    new_version: QString,
    version: QString,
    author: QString,
    website: QString,
    licenses: QString,
    log: QString,
    control: Option<Control>,
    listed: Vec<Tv>,
}

impl Default for Window {
    fn default() -> Window {
        let look = platform::look();
        Window {
            receivers: QList::default(),
            page: page(&Page::Tvs).into(),
            opened: QString::default(),
            target: QString::default(),
            mode: Mode::Second.name().into(),
            phase: phase(Phase::Idle).into(),
            has_problem: false,
            problem: QString::default(),
            advice: QString::default(),
            supported: QStringList::default(),
            drivers: QString::default(),
            are_drivers_hidden: false,
            is_on: false,
            is_pin: true,
            is_dark: look.is_dark,
            is_bar_dark: look.is_bar_dark,
            accent: look.accent.unwrap_or_default().into(),
            tray: platform::TRAY.into(),
            settings: QStringList::default(),
            waiting: QStringList::default(),
            are_tvs_saved: false,
            update: QString::default(),
            percent: 0,
            new_version: QString::default(),
            version: env!("CARGO_PKG_VERSION").into(),
            author: env!("CARGO_PKG_AUTHORS").into(),
            website: env!("CARGO_PKG_REPOSITORY").into(),
            licenses: platform::licenses().and_then(link).unwrap_or_default(),
            log: logs::file().and_then(link).unwrap_or_default(),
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
            self.as_mut().list(state.tvs.clone());
        }
        self.as_mut().set_page(page(&state.page).into());
        if let Page::Tv(name) = &state.page {
            self.as_mut().set_opened(name.as_str().into());
        }
        self.as_mut().set_mode(state.mode().name().into());
        self.as_mut().set_settings(texts(state.settings().names()));
        let waiting = state.waiting.into_iter().map(Setting::name);
        self.as_mut().set_waiting(texts(waiting));
        self.as_mut().set_are_tvs_saved(state.are_tvs_saved);
        if let Update::Downloading(_, percent) = state.update {
            self.as_mut().set_percent(percent.into());
        }
        if let Update::Ready(version) = state.update {
            self.as_mut().set_new_version(version.to_string().into());
        }
        self.as_mut().set_update(update(state.update).into());
        self.as_mut()
            .set_target(state.target.unwrap_or_default().into());
        self.as_mut().set_is_pin(state.is_pin);
        self.as_mut().set_is_on(state.is_on);
        let supported = state.supported.into_iter().map(capability);
        self.as_mut().set_supported(texts(supported));
        self.as_mut()
            .set_are_drivers_hidden(state.are_drivers_hidden);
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
        self.ask(Request::Open(Page::Tv(name.to_string())));
    }

    fn back(self: Pin<&mut Self>) {
        self.ask(Request::Open(Page::Tvs));
    }

    fn open_settings(self: Pin<&mut Self>) {
        self.ask(Request::Open(Page::Settings));
    }

    fn set(self: Pin<&mut Self>, setting: &QString, on: bool) {
        if let Some(setting) = Setting::named(&setting.to_string()) {
            self.ask(Request::Set(setting, on));
        }
    }

    fn forget(self: Pin<&mut Self>) {
        self.ask(Request::Forget);
    }

    fn check(self: Pin<&mut Self>) {
        self.ask(Request::Check);
    }

    fn start_update(self: Pin<&mut Self>) {
        self.ask(Request::Update);
    }

    fn stop_update(self: Pin<&mut Self>) {
        self.ask(Request::StopUpdate);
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

    fn hide_drivers(self: Pin<&mut Self>) {
        self.ask(Request::HideDrivers);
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

fn link(file: PathBuf) -> Option<QString> {
    Some(QUrl::from_local_file(&file.to_str()?.into()).to_qstring())
}

fn texts(texts: impl IntoIterator<Item = &'static str>) -> QStringList {
    let mut list = QStringList::default();
    for text in texts {
        list.append(text.into());
    }
    list
}

fn page(page: &Page) -> &'static str {
    match page {
        Page::Tvs => "tvs",
        Page::Tv(_) => "tv",
        Page::Settings => "settings",
    }
}

fn update(update: Update) -> &'static str {
    match update {
        Update::Elsewhere => "",
        Update::Checking => "checking",
        Update::Unknown => "unknown",
        Update::Newest => "newest",
        Update::Ready(_) => "ready",
        Update::Downloading(..) => "downloading",
        Update::Stopping(_) => "stopping",
        Update::Installing(_) => "installing",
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

fn capability(capability: Capability) -> &'static str {
    match capability {
        Capability::VirtualScreen => "screen",
        Capability::VirtualSpeaker => "speaker",
        Capability::LivePointer => "pointer",
        _ => "",
    }
}

fn drivers(drivers: Drivers) -> &'static str {
    match drivers {
        Drivers::Unneeded | Drivers::Ready => "",
        Drivers::Missing => "missing",
        Drivers::Installing => "installing",
    }
}
