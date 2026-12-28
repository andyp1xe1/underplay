use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::Notify;

use crate::session::{Event, Request};

const MAX_MESSAGES: usize = 256;
const ASK_AGAIN: Duration = Duration::from_secs(1);

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) struct Mailbox<T> {
    messages: Mutex<VecDeque<T>>,
    arrived: Condvar,
}

impl<T> Default for Mailbox<T> {
    fn default() -> Mailbox<T> {
        Mailbox {
            messages: Mutex::default(),
            arrived: Condvar::new(),
        }
    }
}

impl<T> Mailbox<T> {
    pub(crate) fn put(&self, message: T) {
        let mut messages = lock(&self.messages);
        if messages.len() == MAX_MESSAGES {
            messages.pop_front();
        }
        messages.push_back(message);
        self.arrived.notify_all();
    }

    pub(crate) fn take(&self, wait: Duration) -> Option<T> {
        self.arrived
            .wait_timeout_while(lock(&self.messages), wait, |m| m.is_empty())
            .unwrap_or_else(|e| e.into_inner())
            .0
            .pop_front()
    }
}

pub(crate) struct Gate {
    needs_keyframe: bool,
    asked: Option<Duration>,
    last: Option<Duration>,
}

impl Default for Gate {
    fn default() -> Gate {
        Gate {
            needs_keyframe: true,
            asked: None,
            last: None,
        }
    }
}

impl Gate {
    pub(crate) fn advance(&mut self, time: Duration) -> bool {
        let later = self.last.is_none_or(|last| time > last);
        if later {
            self.last = Some(time);
        }
        later
    }

    pub(crate) fn accepts(&self, keyframe: bool) -> bool {
        keyframe || !self.needs_keyframe
    }

    pub(crate) fn keyframe_queued(&mut self) {
        self.needs_keyframe = false;
        self.asked = None;
    }

    pub(crate) fn require_keyframe(&mut self) -> bool {
        self.needs_keyframe = true;
        let now = self.last.unwrap_or_default();
        let ask = self.asked.is_none_or(|t| now >= t + ASK_AGAIN);
        if ask {
            self.asked = Some(now);
        }
        ask
    }
}

pub(crate) type RequestHandler = Box<dyn Fn(Request) + Send>;

#[derive(Default)]
pub(crate) struct Requests {
    waiting: Mailbox<Request>,
    handler: Mutex<Option<RequestHandler>>,
}

impl Requests {
    pub(crate) fn put(&self, request: Request) {
        match &*lock(&self.handler) {
            Some(handler) => handler(request),
            None => self.waiting.put(request),
        }
    }

    pub(crate) fn take(&self, wait: Duration) -> Option<Request> {
        self.waiting.take(wait)
    }

    pub(crate) fn set_handler(&self, handler: Option<RequestHandler>) {
        let mut current = lock(&self.handler);
        *current = handler;
        if let Some(handler) = &*current {
            while let Some(request) = self.waiting.take(Duration::ZERO) {
                handler(request);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Front {
    pub(crate) events: Mailbox<Event>,
    pub(crate) requests: Requests,
    pub(crate) gate: Mutex<Gate>,
    pub(crate) stop: Notify,
    ended: AtomicBool,
}

impl Front {
    pub(crate) fn require_keyframe(&self) {
        if lock(&self.gate).require_keyframe() {
            self.requests.put(Request::Keyframe);
        }
    }

    pub(crate) fn restart(&self) {
        lock(&self.gate).asked = None;
        self.require_keyframe();
    }

    pub(crate) fn end(&self) {
        self.ended.store(true, Ordering::Release);
    }

    pub(crate) fn has_ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn asks_for_a_keyframe_once_per_second() {
        let mut g = Gate::default();
        assert!(!g.accepts(false) && g.accepts(true));
        let asked = [1, 500, 1000, 1001, 1500].map(|t| {
            assert!(g.advance(ms(t)));
            g.require_keyframe()
        });
        assert_eq!(asked, [true, false, false, true, false]);
        g.keyframe_queued();
        assert!(g.accepts(false));
        assert!(g.require_keyframe() && !g.accepts(false));
    }

    #[test]
    fn times_must_increase() {
        let mut g = Gate::default();
        assert!(g.advance(ms(5)) && !g.advance(ms(5)) && !g.advance(ms(4)) && g.advance(ms(6)));
    }

    #[test]
    fn requests_go_to_the_handler_if_set() {
        let requests = Requests::default();
        requests.put(Request::Keyframe);
        let (tx, rx) = std::sync::mpsc::channel();
        requests.set_handler(Some(Box::new(move |r| tx.send(r).unwrap())));
        requests.put(Request::Bitrate { kbps: 1 });
        let handled: Vec<Request> = rx.try_iter().collect();
        assert_eq!(handled, [Request::Keyframe, Request::Bitrate { kbps: 1 }]);
        assert_eq!(requests.take(Duration::ZERO), None);
        requests.set_handler(None);
        requests.put(Request::Keyframe);
        assert_eq!(requests.take(Duration::ZERO), Some(Request::Keyframe));
    }

    #[test]
    fn mailboxes_keep_the_newest_messages() {
        let m = Mailbox::default();
        assert_eq!(m.take(Duration::ZERO), None);
        (0..MAX_MESSAGES + 2).for_each(|n| m.put(n));
        assert_eq!(m.take(Duration::ZERO), Some(2));
    }
}
