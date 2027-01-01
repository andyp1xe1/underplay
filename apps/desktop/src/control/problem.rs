// What the user is told about errors.

use underplay::{Error, ErrorKind, SourceError};

const TV: &str = "{tv}";
const NOT_ALLOWED: &str = "Not allowed";
pub const NO_ANSWER: Problem = Problem::new(
    "No answer",
    "Check that {tv} is on, and on the same network.",
);
pub const NO_DRIVERS: Problem = Problem::new(
    "Not installed",
    "Windows could not install the drivers. Restart the computer, then try again.",
);
const OTHER: Problem = Problem::new("Something went wrong", "Turn it on again.");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Problem {
    pub title: &'static str,
    advice: &'static str,
}

impl Problem {
    pub const fn new(title: &'static str, advice: &'static str) -> Problem {
        Problem { title, advice }
    }

    pub fn advice(&self, tv: &str) -> String {
        self.advice.replace(TV, tv)
    }
}

pub fn explain(error: &Error) -> Problem {
    log::warn!("{error}");
    let (title, advice) = match error {
        Error::Send(error) => match error.kind() {
            ErrorKind::NotAccepted => ("Not accepted", "Choose Accept on {tv} when it asks."),
            ErrorKind::WrongCode => ("Wrong code", "Wait a minute, then turn it on again."),
            ErrorKind::Unreachable | ErrorKind::NotFound => return NO_ANSWER,
            ErrorKind::NotAllowed => (NOT_ALLOWED, "Check the AirPlay settings of {tv}."),
            ErrorKind::HomeMembersOnly => (NOT_ALLOWED, "{tv} is only for members of its home."),
            ErrorKind::OwnerOnly => (NOT_ALLOWED, "{tv} is only for its own user."),
            _ => return OTHER,
        },
        Error::Lost(_) => ("Connection lost", "{tv} did not come back."),
        Error::Encode(_) => ("No picture", "This computer could not make the video."),
        Error::Screen(SourceError::DriverMissing(_)) => {
            ("Driver missing", "Install the drivers in Settings.")
        }
        Error::Screen(SourceError::Unavailable(_)) => {
            ("Not supported", "This computer cannot share this screen.")
        }
        Error::Screen(_) => ("No picture", "The screen or window could not be shown."),
        Error::Speaker(SourceError::DriverMissing(_)) => {
            ("Driver missing", "Install the drivers in Settings.")
        }
        Error::Speaker(_) => (
            "Speaker not available",
            "The sound for {tv} could not be opened.",
        ),
        _ => return OTHER,
    };
    Problem::new(title, advice)
}
