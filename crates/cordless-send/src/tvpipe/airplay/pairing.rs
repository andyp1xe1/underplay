use std::io::{Read, Write};

use crate::airplay::features::Features;
use crate::airplay::pairing::{
    self, setup_request, Identity, Peer, SetupChallenge, SetupKey, Verify, TRANSIENT_CODE,
};
use crate::system::crypto::Key;
use crate::system::random::SystemRandom;
use crate::tvpipe::error::{Error, ErrorKind, Result};
use crate::tvpipe::net::rtsp::RtspClient;

const USER_AGENT: &str = "AirPlay/320.20";
const CONTENT_TYPE: &str = "application/octet-stream";

impl From<pairing::Error> for Error {
    fn from(e: pairing::Error) -> Error {
        match e {
            pairing::Error::Invalid(_) => Error::protocol(e.to_string()),
            _ => Error::auth(e.to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hkp {
    Normal,
    Transient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinKind {
    Shown,
    Password,
}

impl PinKind {
    pub fn from_status(flags: u32, features: Features) -> PinKind {
        if features.password_is_pin(flags) {
            PinKind::Password
        } else {
            PinKind::Shown
        }
    }

    pub fn is_password(self) -> bool {
        self == PinKind::Password
    }

    pub fn normalize(self, text: &str) -> String {
        match self {
            PinKind::Shown => text.trim().to_owned(),
            PinKind::Password => text.trim_end_matches(['\r', '\n']).to_owned(),
        }
    }
}

type Client<S> = RtspClient<S>;

fn post<S: Read + Write>(t: &mut Client<S>, path: &str, hkp: Hkp, body: &[u8]) -> Result<Vec<u8>> {
    let mut req = t.prepare("POST", path);
    req.headers.set("User-Agent", USER_AGENT);
    let hkp = if hkp == Hkp::Normal { "3" } else { "4" };
    req.headers.set("X-Apple-HKP", hkp);
    req.headers.set("Content-Length", body.len().to_string());
    let resp = t.send(&req.body(CONTENT_TYPE, body.to_vec()))?;
    let failed = || format!("pairing: {path}: {} {}", resp.status, resp.reason);
    match resp.status {
        200..=299 => Ok(resp.body),
        400 if path == PIN_START => Err(Error::protocol(failed()).with_code("not-approved")),
        401 | 403 | 470 => Err(Error::auth(failed())),
        _ => Err(Error::protocol(failed())),
    }
}

const PIN_START: &str = "/pair-pin-start";
const SETUP: &str = "/pair-setup";
const VERIFY: &str = "/pair-verify";

fn exchange<S: Read + Write>(
    t: &mut Client<S>,
    hkp: Hkp,
    challenge: &SetupChallenge,
    code: &str,
) -> Result<SetupKey> {
    let (proof, m3) = challenge.answer(code, &mut SystemRandom)?;
    Ok(proof.check(&post(t, SETUP, hkp, &m3)?)?)
}

pub fn pair_setup_pin<S: Read + Write>(
    t: &mut Client<S>,
    identity: &Identity,
    show_pin: bool,
    get_pin: impl FnOnce() -> Result<String>,
) -> Result<Peer> {
    if show_pin {
        post(t, PIN_START, Hkp::Normal, &[])?;
    }
    let m2 = post(t, SETUP, Hkp::Normal, &setup_request(false))?;
    let challenge = SetupChallenge::parse(&m2)?;
    let pin = get_pin()?;
    if pin.is_empty() {
        return Err(Error::usage("pairing: empty PIN"));
    }
    let key = exchange(t, Hkp::Normal, &challenge, &pin)?;
    let m6 = post(t, SETUP, Hkp::Normal, &key.exchange_request(identity))?;
    Ok(key.receiver(&m6)?)
}

fn transport_failure(e: &Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::Io | ErrorKind::Closed | ErrorKind::Timeout
    )
}

pub fn pair_setup_transient<S: Read + Write>(
    t: &mut Client<S>,
    legacy_preferring: bool,
) -> Result<Vec<u8>> {
    let (first, second) = if legacy_preferring {
        (Hkp::Normal, Hkp::Transient)
    } else {
        (Hkp::Transient, Hkp::Normal)
    };
    fn start<S: Read + Write>(t: &mut Client<S>, hkp: Hkp) -> Result<SetupChallenge> {
        let m2 = post(t, SETUP, hkp, &setup_request(true))?;
        Ok(SetupChallenge::parse(&m2)?)
    }
    let (hkp, challenge) = match start(t, first) {
        Ok(c) => (first, c),
        Err(e) if transport_failure(&e) => return Err(e),
        Err(e) => {
            debug!("transient pair-setup: {e}; retrying with {second:?}");
            (second, start(t, second)?)
        }
    };
    let key = match exchange(t, hkp, &challenge, TRANSIENT_CODE) {
        Err(e) if e.kind() == ErrorKind::Auth => {
            debug!("transient pair-setup: {e}; retrying with an empty code");
            let challenge = start(t, hkp)?;
            exchange(t, hkp, &challenge, "")?
        }
        result => result?,
    };
    Ok(key.0.to_vec())
}

pub fn pair_verify<S: Read + Write>(
    t: &mut Client<S>,
    identity: &Identity,
    receiver: &Peer,
) -> Result<Key> {
    let (verify, m1) = Verify::start(&mut SystemRandom)?;
    let m2 = post(t, VERIFY, Hkp::Normal, &m1)?;
    let (secret, m3) = verify.answer(&m2, identity, receiver)?;
    Verify::finish(&post(t, VERIFY, Hkp::Normal, &m3)?)?;
    Ok(secret)
}

#[cfg(test)]
pub(crate) mod fake;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_codes() {
        assert_eq!(PinKind::Shown.normalize(" 1234\n"), "1234");
        assert_eq!(
            PinKind::Password.normalize(" pass word \r\n"),
            " pass word "
        );
    }
}
