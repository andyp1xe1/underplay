use std::future::Future;

use tokio::sync::watch;

use crate::error::{Error, ErrorKind, Result};

/// Stops a search, a connection attempt or a session from any thread.
///
/// Clones stop together. A stopped `Stop` cannot be used again.
#[derive(Debug, Clone)]
pub struct Stop(watch::Sender<bool>);

impl Default for Stop {
    fn default() -> Stop {
        Stop(watch::Sender::new(false))
    }
}

impl Stop {
    /// Creates a `Stop`.
    pub fn new() -> Stop {
        Stop::default()
    }

    /// Stops everything that uses this `Stop` or a clone of it. Does not wait.
    pub fn now(&self) {
        self.0.send_replace(true);
    }

    /// Returns `true` after [`Stop::now`].
    pub fn is_stopped(&self) -> bool {
        *self.0.borrow()
    }

    pub(crate) async fn stopped(&self) {
        let _ = self.0.subscribe().wait_for(|stopped| *stopped).await;
    }

    pub(crate) async fn or<T>(&self, work: impl Future<Output = Result<T>>) -> Result<T> {
        tokio::select! {
            biased;
            () = self.stopped() => Err(Error::new(ErrorKind::Cancelled, "stopped")),
            result = work => result,
        }
    }
}
