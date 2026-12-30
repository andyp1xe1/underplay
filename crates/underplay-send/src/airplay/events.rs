use crate::wire::plist::Plist;
use crate::wire::{Malformed, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Event {
    Timeline(u64),
    Keyframe,
    Other(String),
}

impl Event {
    pub(crate) fn from_command(body: &[u8]) -> Result<Event> {
        let command = Plist::from_bytes(body)?;
        let kind = command
            .get("type")
            .and_then(Plist::as_str)
            .ok_or(Malformed("event: missing type"))?;
        let clock_id = || {
            let id = command.get("value")?.get("ClockID")?.as_u64_bits()?;
            (id != 0).then_some(id)
        };
        Ok(match kind {
            "forceKeyFrame" => Event::Keyframe,
            "updateTimingPeerInfo" => match clock_id() {
                Some(id) => Event::Timeline(id),
                None => Event::Other(kind.to_owned()),
            },
            _ => Event::Other(kind.to_owned()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        let event = |kind: &str, id: i64| {
            let command = Plist::dict()
                .with("type", kind)
                .with("value", Plist::dict().with("ClockID", id));
            Event::from_command(&command.to_bytes()).unwrap()
        };
        assert_eq!(event("forceKeyFrame", 0), Event::Keyframe);
        assert_eq!(event("updateTimingPeerInfo", -1), Event::Timeline(u64::MAX));
        let other = |kind: &str| Event::Other(kind.to_owned());
        assert_eq!(
            event("updateTimingPeerInfo", 0),
            other("updateTimingPeerInfo")
        );
        assert_eq!(event("updateInfo", 0), other("updateInfo"));
        assert!(Event::from_command(&Plist::dict().to_bytes()).is_err());
        assert!(Event::from_command(b"junk").is_err());
    }
}
