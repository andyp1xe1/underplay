use super::control::{check, request, Control, REQUEST_TIMEOUT};
use crate::airplay::info::Info;
use crate::airplay::legacy;
use crate::airplay::pairing::{
    setup_request, Identity, Peer, SetupChallenge, SetupKey, Verify, TRANSIENT_CODE,
};
use crate::error::{Error, ErrorKind, Result};
use crate::system::crypto::Key;
use crate::system::random::Random;

const CONTENT_TYPE: &str = "application/octet-stream";
const USER_AGENT: &str = "AirPlay/320.20";
const LEGACY_USER_AGENT: &str = "AirPlay/935.7.1";

const PIN_START: &str = "/pair-pin-start";
const SETUP: &str = "/pair-setup";
const VERIFY: &str = "/pair-verify";

// `X-Apple-HKP` values.
const HKP_NORMAL: &str = "3";
const HKP_TRANSIENT: &str = "4";

async fn post(control: &mut Control, path: &str, hkp: &str, body: Vec<u8>) -> Result<Vec<u8>> {
    let request = request("POST", path)
        .header("User-Agent", USER_AGENT)
        .header("X-Apple-HKP", hkp)
        .body(CONTENT_TYPE, body);
    let response = control.send(request, REQUEST_TIMEOUT).await?;
    if path == PIN_START && response.status == 400 {
        let message = "pairing was not accepted on the receiver";
        return Err(Error::new(ErrorKind::NotAccepted, message));
    }
    Ok(check(response, "pairing")?.body)
}

pub(crate) async fn info(control: &mut Control) -> Result<Info> {
    let response = control
        .send(request("GET", "/info"), REQUEST_TIMEOUT)
        .await?;
    Ok(Info::from_bytes(
        &check(response, "receiver information")?.body,
    )?)
}

async fn exchange(
    control: &mut Control,
    hkp: &str,
    challenge: &SetupChallenge,
    code: &str,
    random: &mut dyn Random,
) -> Result<SetupKey> {
    let (proof, m3) = challenge.answer(code, random)?;
    Ok(proof.check(&post(control, SETUP, hkp, m3).await?)?)
}

pub(crate) async fn start_with_code(
    control: &mut Control,
    show_pin: bool,
) -> Result<SetupChallenge> {
    if show_pin {
        post(control, PIN_START, HKP_NORMAL, Vec::new()).await?;
    }
    let m2 = post(control, SETUP, HKP_NORMAL, setup_request(false)).await?;
    Ok(SetupChallenge::parse(&m2)?)
}

pub(crate) async fn finish_with_code(
    control: &mut Control,
    challenge: &SetupChallenge,
    code: &str,
    identity: &Identity,
    random: &mut dyn Random,
) -> Result<Peer> {
    let key = exchange(control, HKP_NORMAL, challenge, code, random).await?;
    let m6 = post(control, SETUP, HKP_NORMAL, key.exchange_request(identity)).await?;
    Ok(key.receiver(&m6)?)
}

async fn start_transient(control: &mut Control, hkp: &str) -> Result<SetupChallenge> {
    let m2 = post(control, SETUP, hkp, setup_request(true)).await?;
    Ok(SetupChallenge::parse(&m2)?)
}

pub(crate) async fn transient(
    control: &mut Control,
    prefers_normal: bool,
    random: &mut dyn Random,
) -> Result<Vec<u8>> {
    let (first, second) = if prefers_normal {
        (HKP_NORMAL, HKP_TRANSIENT)
    } else {
        (HKP_TRANSIENT, HKP_NORMAL)
    };
    let (hkp, challenge) = match start_transient(control, first).await {
        Ok(challenge) => (first, challenge),
        Err(e) if e.kind() == ErrorKind::Unreachable => return Err(e),
        Err(e) => {
            debug!("pairing: {e}, retrying with HKP {second}");
            (second, start_transient(control, second).await?)
        }
    };
    let key = match exchange(control, hkp, &challenge, TRANSIENT_CODE, random).await {
        Err(e) if e.kind() == ErrorKind::WrongCode => {
            debug!("pairing: {e}, retrying with an empty code");
            let challenge = start_transient(control, hkp).await?;
            exchange(control, hkp, &challenge, "", random).await?
        }
        result => result?,
    };
    Ok(key.0.to_vec())
}

pub(crate) async fn verify(
    control: &mut Control,
    identity: &Identity,
    receiver: &Peer,
    random: &mut dyn Random,
) -> Result<Vec<u8>> {
    let (verify, m1) = Verify::start(random)?;
    let m2 = post(control, VERIFY, HKP_NORMAL, m1).await?;
    let (secret, m3) = verify.answer(&m2, identity, receiver)?;
    Verify::finish(&post(control, VERIFY, HKP_NORMAL, m3).await?)?;
    Ok(secret.to_vec())
}

async fn post_legacy(control: &mut Control, path: &str, body: Vec<u8>) -> Result<Vec<u8>> {
    let mut request = request("POST", path)
        .header("User-Agent", LEGACY_USER_AGENT)
        .body(CONTENT_TYPE, body);
    if path == VERIFY {
        request = request
            .header("X-Apple-ProtocolVersion", "1")
            .header("X-Apple-PD", "1");
    }
    let response = control.send(request, REQUEST_TIMEOUT).await?;
    Ok(check(response, "legacy pairing")?.body)
}

pub(crate) async fn setup_legacy(control: &mut Control, identity: &Identity) -> Result<Key> {
    let key = post_legacy(control, SETUP, legacy::setup_request(identity)).await?;
    Ok(legacy::receiver_key(&key)?)
}

pub(crate) async fn verify_legacy(
    control: &mut Control,
    identity: &Identity,
    receiver: &Key,
    random: &mut dyn Random,
) -> Result<Vec<u8>> {
    let (verify, start) = legacy::Verify::start(identity, random)?;
    let answer = post_legacy(control, VERIFY, start).await?;
    let (secret, finish) = verify.answer(&answer, identity, receiver)?;
    post_legacy(control, VERIFY, finish).await?;
    Ok(secret.to_vec())
}
