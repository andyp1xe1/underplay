use std::sync::mpsc::Receiver;
use std::time::Duration;

use crate::{Error, Result};

pub(crate) enum Signal {
    InputWanted,
    Drained,
    Failed(String),
}

pub(crate) struct Limits {
    pub(crate) input: Duration,
    pub(crate) drain: Duration,
}

pub(crate) struct Progress {
    signals: Receiver<Signal>,
    limits: Limits,
    inputs: u32,
    drained: bool,
    failed: Option<String>,
}

impl Progress {
    pub(crate) fn new(signals: Receiver<Signal>, limits: Limits) -> Progress {
        Progress {
            signals,
            limits,
            inputs: 0,
            drained: false,
            failed: None,
        }
    }

    pub(crate) fn fail(&mut self, why: String) {
        self.failed = Some(why);
    }

    pub(crate) fn take_input(&mut self) -> Result<()> {
        self.wait(self.limits.input, "no response", |p| p.inputs > 0)?;
        self.inputs -= 1;
        Ok(())
    }

    pub(crate) fn drain(&mut self, request: impl FnOnce()) -> Result<()> {
        self.drained = false;
        request();
        self.wait(self.limits.drain, "did not finish its frames", |p| {
            p.drained
        })
    }

    fn wait(&mut self, limit: Duration, late: &str, done: fn(&Progress) -> bool) -> Result<()> {
        while let Ok(signal) = self.signals.try_recv() {
            self.apply(signal);
        }
        while self.failed.is_none() && !done(self) {
            match self.signals.recv_timeout(limit) {
                Ok(signal) => self.apply(signal),
                Err(_) => self.fail(late.into()),
            }
        }
        match &self.failed {
            Some(why) => Err(Error::Failed(why.clone())),
            None => Ok(()),
        }
    }

    fn apply(&mut self, signal: Signal) {
        match signal {
            Signal::InputWanted => self.inputs += 1,
            Signal::Drained => {
                self.inputs = 0;
                self.drained = true;
            }
            Signal::Failed(why) => self.fail(why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Sender};

    fn progress() -> (Sender<Signal>, Progress) {
        let (tx, rx) = channel();
        let limits = Limits {
            input: Duration::from_millis(5),
            drain: Duration::from_millis(5),
        };
        (tx, Progress::new(rx, limits))
    }

    fn failed(why: &str) -> Result<()> {
        Err(Error::Failed(why.into()))
    }

    #[test]
    fn takes_each_wanted_input_once() {
        let (tx, mut p) = progress();
        tx.send(Signal::InputWanted).unwrap();
        tx.send(Signal::InputWanted).unwrap();
        assert_eq!(p.take_input(), Ok(()));
        assert_eq!(p.take_input(), Ok(()));
        assert_eq!(p.take_input(), failed("no response"));
    }

    #[test]
    fn stays_failed_after_a_late_signal() {
        let (tx, mut p) = progress();
        assert_eq!(p.take_input(), failed("no response"));
        tx.send(Signal::InputWanted).unwrap();
        assert_eq!(p.take_input(), failed("no response"));
    }

    #[test]
    fn a_failure_comes_before_wanted_inputs() {
        let (tx, mut p) = progress();
        tx.send(Signal::InputWanted).unwrap();
        tx.send(Signal::Failed("lost".into())).unwrap();
        assert_eq!(p.take_input(), failed("lost"));
        assert_eq!(p.drain(|| ()), failed("lost"));
    }

    #[test]
    fn draining_discards_wanted_inputs() {
        let (tx, mut p) = progress();
        tx.send(Signal::InputWanted).unwrap();
        assert_eq!(p.drain(|| tx.send(Signal::Drained).unwrap()), Ok(()));
        assert_eq!(p.take_input(), failed("no response"));
    }

    #[test]
    fn gives_up_on_a_drain_without_an_answer() {
        let (_tx, mut p) = progress();
        assert_eq!(p.drain(|| ()), failed("did not finish its frames"));
    }
}
