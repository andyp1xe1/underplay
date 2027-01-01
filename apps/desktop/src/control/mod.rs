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

use underplay::{forget, show, Answer, CancellationToken, Code, End, Receiver, Source, Step};

use crate::platform::Outcome;
use problem::explain;
use state::{Action, Event, Machine, Progress};
use updates::Check;

pub use problem::Problem;
pub use settings::{Setting, Settings};
pub use state::{Drivers, Mode, Page, Phase, Request, State, Tv, Update};

const SAVED_MODE: &str = "mode";
const SAVED_SETTINGS: &str = "settings";

enum Message {
    Request(Request),
    Found(Vec<Receiver>),
    Step(Step),
    Installed(Outcome),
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
    let runner = Runner {
        machine: Machine::new(
            saved_mode(),
            saved_settings(),
            drivers::are_missing(),
            update,
        ),
        messages: messages.clone(),
        found: Vec::new(),
        tv: None,
        answer: None,
        update: CancellationToken::new(),
    };
    let thread = std::thread::spawn(move || runner.run(queue, states));
    forward(devices::lists(&watching), &messages, Message::Found);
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
                let has_ended = matches!(event, Event::Ended { .. });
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
            Message::Installed(outcome) => Event::Installed(outcome),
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
            Step::Showing(kind) => Progress::Showing(Mode::from(kind)),
            Step::Interrupted => Progress::Interrupted,
            Step::Problem(error) => Progress::Problem(explain(&error)),
            Step::Ended(End::Failed(error)) => return self.ended(Some(explain(&error))),
            Step::Ended(_) => return self.ended(None),
            _ => Progress::Other,
        })
    }

    fn ended(&mut self, problem: Option<Problem>) -> Event {
        (self.tv, self.answer) = (None, None);
        let are_drivers_missing = problem.is_some() && drivers::are_missing();
        Event::Ended {
            problem,
            are_drivers_missing,
        }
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
            Action::Fit => {
                if let Some(tv) = &self.tv {
                    tv.set_fit(self.settings().fit());
                }
            }
            Action::SaveSettings => {
                let names = self.settings().names().join(" ");
                let _ = devices::storage().save(SAVED_SETTINGS, names.as_bytes());
            }
            Action::Forget => {
                if let Err(error) = forget(&*devices::storage()) {
                    eprintln!("{error}");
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

    fn settings(&self) -> &Settings {
        &self.machine.state().settings
    }

    fn show(&mut self, name: &str, mode: Mode) -> Option<Event> {
        let Some(receiver) = self.found.iter().find(|r| r.name() == name) else {
            return Some(self.ended(Some(problem::NO_ANSWER)));
        };
        match show(
            receiver,
            Source::from(mode),
            devices::options(self.settings()),
        ) {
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

fn saved_tvs() -> Event {
    Event::Saved {
        are_tvs_saved: devices::are_saved(),
    }
}

fn saved_mode() -> Mode {
    Mode::named(&saved(SAVED_MODE).unwrap_or_default())
}

fn saved_settings() -> Settings {
    saved(SAVED_SETTINGS).map_or_else(Settings::default, |names| Settings::named(&names))
}

fn saved(name: &str) -> Option<String> {
    let saved = devices::storage().load(name).ok().flatten()?;
    String::from_utf8(saved).ok()
}
