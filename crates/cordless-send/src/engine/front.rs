use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use crate::stop::Stop;
use crate::types::Event;

pub(crate) struct Front {
    pub(crate) events: Sender<Event>,
    pub(crate) keyframe_needed: Arc<AtomicBool>,
    pub(crate) session: Stop,
    pub(crate) app: Stop,
}

impl Front {
    pub(crate) async fn stopped(&self) {
        tokio::select! {
            () = self.session.stopped() => {}
            () = self.app.stopped() => {}
        }
    }

    pub(crate) fn put(&self, event: Event) {
        let _ = self.events.send(event);
    }

    pub(crate) fn require_keyframe(&self) {
        if !self.keyframe_needed.swap(true, Ordering::AcqRel) {
            self.put(Event::Keyframe);
        }
    }

    pub(crate) fn restart(&self) {
        self.keyframe_needed.store(true, Ordering::Release);
        self.put(Event::Keyframe);
    }
}
