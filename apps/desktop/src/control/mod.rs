// What the application does, without its window: one receiver at a time, in one mode. `state` decides,
// and the thread started here carries it out.

pub mod devices;
mod drivers;
mod problem;
mod settings;
mod state;
mod updates;

use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver as Messages, Sender};
use std::thread::JoinHandle;

use underplay::{
    forget, show, Answer, CancellationToken, Capability, Code, End, Error, Receiver, Source,
    SourceError, Step,
};

use crate::platform::Outcome;
use problem::explain;
use state::{Action, Event, Machine, Progress, Saved};
use updates::Check;

pub use problem::Problem;
pub use settings::{Setting, Settings};
pub use state::{Drivers, Mode, Page, Phase, Request, State, Tv, Update};

const SAVED_MODE: &str = "mode";
const SAVED_SETTINGS: &str = "settings";
const SAVED_DRIVERS_HIDDEN: &str = "drivers-hidden";

enum Message {
    Request(Request),
    Found(Vec<Receiver>),
    Step(Step),
    Supported(Vec<Capability>),
    Installed((Outcome, Option<Vec<Capability>>)),
    Checked(Check),
    Update(updates::Step),
    Quit,
}

/// Dropping it ends what is shown and waits until the receiver is told.
pub struct Control {
    messages: Sender<Message>,
    watching: CancellationToken,
    thread: Option<JoinHandle<()>>,
}

impl Control {
    pub fn ask(&self, request: Request) {
        let _ = self.messages.send(Message::Request(request));
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.watching.cancel();
        let _ = self.messages.send(Message::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Every state after a change. The first is there at once.
pub type States = Messages<State>;

#[allow(clippy::disallowed_methods)]
pub fn start() -> (Control, States) {
    let (messages, queue) = channel();
    let (states, changes) = channel();
    let watching = CancellationToken::new();
    let update = match updates::are_offered() {
        true => Update::Checking,
        false => Update::Elsewhere,
    };
    let drivers = match drivers::are_needed() {
        true => Drivers::Ready,
        false => Drivers::Unneeded,
    };
    let runner = Runner {
        machine: Machine::new(load(), drivers, update),
        messages: messages.clone(),
        found: Vec::new(),
        tv: None,
        answer: None,
        update: CancellationToken::new(),
    };
    let thread = std::thread::spawn(move || runner.run(queue, states));
    forward(devices::lists(&watching), &messages, Message::Found);
    support(&messages);
    if update == Update::Checking {
        check(&messages);
    }
    let control = Control {
        messages,
        watching,
        thread: Some(thread),
    };
    (control, changes)
}

struct Runner {
    machine: Machine,
    messages: Sender<Message>,
    found: Vec<Receiver>,
    tv: Option<underplay::Tv>,
    answer: Option<Answer>,
    update: CancellationToken,
}

impl Runner {
    fn run(mut self, queue: Messages<Message>, states: Sender<State>) {
        self.machine.handle(saved_tvs());
        let mut last = self.machine.state().clone();
        let _ = states.send(last.clone());
        for message in queue {
            let Some(event) = self.event(message) else {
                return;
            };
            let mut events = VecDeque::from([event]);
            while let Some(event) = events.pop_front() {
                let has_ended = matches!(event, Event::Ended(_));
                let actions = self.machine.handle(event);
                events.extend(has_ended.then(saved_tvs));
                events.extend(actions.into_iter().filter_map(|action| self.act(action)));
            }
            if *self.machine.state() != last {
                last = self.machine.state().clone();
                let _ = states.send(last.clone());
            }
        }
    }

    fn event(&mut self, message: Message) -> Option<Event> {
        Some(match message {
            Message::Request(request) => Event::Request(request),
            Message::Found(found) => {
                let tvs = found.iter().map(Tv::from).collect();
                self.found = found;
                Event::Found(tvs)
            }
            Message::Step(step) => self.step(step),
            Message::Supported(supported) => Event::Supported(supported),
            Message::Installed((outcome, supported)) => Event::Installed(outcome, supported),
            Message::Checked(check) => Event::Checked(check),
            Message::Update(step) => Event::Update(step),
            Message::Quit => return None,
        })
    }

    fn step(&mut self, step: Step) -> Event {
        Event::Progress(match step {
            Step::AwaitingApproval => Progress::Approval,
            Step::Code(code, answer) => {
                self.answer = Some(answer);
                Progress::Code {
                    is_pin: code == Code::Pin,
                }
            }
            Step::WrongCode => Progress::WrongCode,
            Step::Opening(_) => Progress::Choosing,
            Step::Showing(kind) => {
                log::info!("showing {kind:?}");
                Progress::Showing(Mode::from(kind))
            }
            Step::Speaker(speaker) => Progress::Speaker(speaker),
            Step::Interrupted => Progress::Interrupted,
            Step::Problem(error) => {
                if is_capability_error(&error) {
                    support(&self.messages);
                }
                Progress::Problem(explain(&error))
            }
            Step::Ended(End::Failed(error)) => {
                if is_capability_error(&error) {
                    support(&self.messages);
                }
                return self.ended(Some(explain(&error)));
            }
            Step::Ended(end) => {
                log::info!("ended: {end:?}");
                return self.ended(None);
            }
            _ => Progress::Other,
        })
    }

    fn ended(&mut self, problem: Option<Problem>) -> Event {
        (self.tv, self.answer) = (None, None);
        Event::Ended(problem)
    }

    fn act(&mut self, action: Action) -> Option<Event> {
        match action {
            Action::Show(name, mode) => return self.show(&name, mode),
            Action::Change(mode) => {
                if let Some(tv) = &self.tv {
                    tv.change(mode.into());
                }
            }
            Action::Stop => {
                self.answer = None;
                if let Some(tv) = &self.tv {
                    tv.stop();
                }
            }
            Action::Answer(code) => {
                if let Some(answer) = self.answer.take() {
                    answer.send(code);
                }
            }
            Action::Save(mode) => {
                let _ = devices::storage().save(SAVED_MODE, mode.name().as_bytes());
            }
            Action::Install => {
                let outcome = std::iter::once_with(drivers::install);
                forward(outcome, &self.messages, Message::Installed);
            }
            Action::SaveDriversHidden => {
                let _ = devices::storage().save(SAVED_DRIVERS_HIDDEN, b"1");
            }
            Action::Apply(setting) => self.apply(setting),
            Action::SaveSettings(settings) => {
                let names = settings.names().join(" ");
                let _ = devices::storage().save(SAVED_SETTINGS, names.as_bytes());
            }
            Action::Forget => {
                if let Err(error) = forget(&*devices::storage()) {
                    log::warn!("{error}");
                }
                return Some(saved_tvs());
            }
            Action::Check => check(&self.messages),
            Action::FetchUpdate(version) => {
                self.update = CancellationToken::new();
                let steps = updates::fetch(version, self.update.clone());
                forward(steps, &self.messages, Message::Update);
            }
            Action::StopUpdate => self.update.cancel(),
            Action::InstallUpdate(version) => {
                let step = std::iter::once_with(move || updates::install(version));
                forward(step, &self.messages, Message::Update);
            }
        }
        None
    }

    fn apply(&self, setting: Setting) {
        let settings = self.machine.state().settings();
        let Some(tv) = &self.tv else {
            return;
        };
        match setting {
            Setting::Speaker => tv.set_speaker(settings.speaker()),
            Setting::Pointer => tv.set_pointer(settings.is_on(setting)),
            Setting::Fill => tv.set_fit(settings.fit()),
            Setting::BadNetwork => {}
        }
    }

    fn show(&mut self, name: &str, mode: Mode) -> Option<Event> {
        let Some(receiver) = self.found.iter().find(|r| r.name() == name) else {
            return Some(self.ended(Some(problem::NO_ANSWER)));
        };
        let settings = self.machine.state().settings();
        let (model, names) = (receiver.model().unwrap_or("unknown"), settings.names());
        log::info!("connecting to {model}, {} with {names:?}", mode.name());
        match show(receiver, Source::from(mode), devices::options(&settings)) {
            Err(error) => Some(self.ended(Some(explain(&error)))),
            Ok((tv, steps)) => {
                self.tv = Some(tv);
                forward(steps, &self.messages, Message::Step);
                None
            }
        }
    }
}

#[allow(clippy::disallowed_methods)]
fn forward<T: 'static>(
    items: impl Iterator<Item = T> + Send + 'static,
    messages: &Sender<Message>,
    message: fn(T) -> Message,
) {
    let messages = messages.clone();
    std::thread::spawn(move || {
        for item in items {
            if messages.send(message(item)).is_err() {
                return;
            }
        }
    });
}

fn check(messages: &Sender<Message>) {
    let check = std::iter::once_with(updates::check);
    forward(check, messages, Message::Checked);
}

fn support(messages: &Sender<Message>) {
    let supported = std::iter::once_with(drivers::supported).flatten();
    forward(supported, messages, Message::Supported);
}

fn is_capability_error(error: &Error) -> bool {
    matches!(
        error,
        Error::Screen(SourceError::DriverMissing(_) | SourceError::Unavailable(_))
            | Error::Speaker(SourceError::DriverMissing(_) | SourceError::Unavailable(_))
    )
}

fn saved_tvs() -> Event {
    Event::Saved {
        are_tvs_saved: devices::are_saved(),
    }
}

fn load() -> Saved {
    let settings = saved(SAVED_SETTINGS);
    Saved {
        mode: Mode::named(&saved(SAVED_MODE).unwrap_or_default()),
        settings: settings.map_or_else(Settings::default, |names| Settings::named(&names)),
        are_drivers_hidden: saved(SAVED_DRIVERS_HIDDEN).is_some(),
    }
}

fn saved(name: &str) -> Option<String> {
    let saved = devices::storage().load(name).ok().flatten()?;
    String::from_utf8(saved).ok()
}
