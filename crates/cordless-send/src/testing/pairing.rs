use std::sync::Mutex;

use crate::airplay::pairing::{
    derive, message, open, required, seal, SETUP_ENCRYPT, SETUP_RECEIVER_SIGN, SETUP_SENDER_SIGN,
    TRANSIENT_CODE, TRANSIENT_FLAG, VERIFY_ENCRYPT,
};
use crate::system::crypto::srp::SrpServer;
use crate::system::crypto::{ed25519_verify, Ed25519KeyPair, Hash, X25519KeyPair};
use crate::system::random::SystemRandom;
use crate::wire::rtsp::{Request, Response};
use crate::wire::tlv::{tag, Tlv};
#[derive(Debug, Clone)]
pub(crate) struct Config {
    pub(crate) pin: String,
    pub(crate) allow_transient: bool,
    pub(crate) id: Vec<u8>,
    pub(crate) seed: [u8; 32],
    pub(crate) transient_hkp: String,
    pub(crate) transient_pin: String,
    pub(crate) status_flags: u64,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            pin: "1234".into(),
            allow_transient: true,
            id: b"AA:BB:CC:00:00:0A".to_vec(),
            seed: [7; 32],
            transient_hkp: "4".into(),
            transient_pin: TRANSIENT_CODE.into(),
            status_flags: 0x644,
        }
    }
}
#[derive(Debug, Default)]
pub(crate) struct State {
    pub(crate) pairings: Vec<(Vec<u8>, [u8; 32])>,
    pub(crate) pin_starts: usize,
}

#[derive(Default)]
pub(crate) struct ConnState {
    srp: Option<SrpServer>,
    transient: bool,
    k: Option<Hash>,
    verify: Option<([u8; 32], [u8; 32], [u8; 32])>,
}

fn reply(req: &Request, status: u16, reason: &str, ct: Option<&str>, body: Vec<u8>) -> Response {
    let mut r = Response::new(req.version, status, reason);
    if let Some(cseq) = req.headers.get("cseq") {
        r.headers.set("CSeq", cseq);
    }
    r.headers.set("Server", "AirTunes/0.0-fake");
    if let Some(ct) = ct {
        r.headers.set("Content-Type", ct);
    }
    r.body = body;
    r
}

fn tlv_reply(req: &Request, tlv: Tlv) -> Response {
    reply(
        req,
        200,
        "OK",
        Some("application/octet-stream"),
        tlv.to_bytes(),
    )
}

fn tlv_error(state: u8, code: u8) -> Tlv {
    message(state).with(tag::ERROR, [code])
}
pub(crate) fn handle(
    req: &Request,
    cs: &mut ConnState,
    state: &Mutex<State>,
    cfg: &Config,
) -> (Response, Option<Vec<u8>>) {
    match (req.method.as_str(), req.target.as_str()) {
        ("POST", "/pair-pin-start") => {
            state.lock().unwrap().pin_starts += 1;
            (reply(req, 200, "OK", None, Vec::new()), None)
        }
        ("POST", "/pair-setup") => match pair_setup(req, cs, state, cfg) {
            Ok(r) => r,
            Err(e) => {
                debug!("fake receiver: pair-setup: {e}");
                (reply(req, 400, "Bad Request", None, Vec::new()), None)
            }
        },
        ("POST", "/pair-verify") => match pair_verify(req, cs, state, cfg) {
            Ok(r) => r,
            Err(e) => {
                debug!("fake receiver: pair-verify: {e}");
                (reply(req, 400, "Bad Request", None, Vec::new()), None)
            }
        },
        _ => (reply(req, 403, "Forbidden", None, Vec::new()), None),
    }
}

mod errors {
    pub(super) const UNKNOWN: u8 = 1;
    pub(super) const AUTHENTICATION: u8 = 2;
    pub(super) const UNAVAILABLE: u8 = 6;
}

fn state_of(tlv: &Tlv) -> Option<u8> {
    tlv.get(tag::STATE)?.first().copied()
}

type Result<T> = std::result::Result<T, crate::airplay::pairing::Error>;
type Handled = (Response, Option<Vec<u8>>);

fn pair_setup(
    req: &Request,
    cs: &mut ConnState,
    state: &Mutex<State>,
    cfg: &Config,
) -> Result<Handled> {
    let tlv = Tlv::from_bytes(&req.body)?;
    let hkp = req.headers.get("x-apple-hkp").unwrap_or("");
    match state_of(&tlv) {
        Some(1) => {
            let transient = tlv.get(tag::FLAGS) == Some(&[TRANSIENT_FLAG]);
            let want = if transient {
                cfg.transient_hkp.as_str()
            } else {
                "3"
            };
            if hkp != want {
                return Ok((tlv_reply(req, tlv_error(2, errors::UNKNOWN)), None));
            }
            if transient && !cfg.allow_transient {
                return Ok((tlv_reply(req, tlv_error(2, errors::UNAVAILABLE)), None));
            }
            let pin = if transient {
                cfg.transient_pin.as_str()
            } else {
                cfg.pin.as_str()
            };
            let srp = SrpServer::new(pin, &mut SystemRandom);
            let out = message(2)
                .with(tag::SALT, srp.salt.clone())
                .with(tag::PUBLIC_KEY, srp.public);
            cs.srp = Some(srp);
            cs.transient = transient;
            Ok((tlv_reply(req, out), None))
        }
        Some(3) => {
            let Some(srp) = cs.srp.take() else {
                return Ok((tlv_reply(req, tlv_error(4, errors::UNKNOWN)), None));
            };
            let a = required(&tlv, tag::PUBLIC_KEY)?;
            let m1 = required(&tlv, tag::PROOF)?;
            match srp.verify(a, m1)? {
                Some((m2, k)) => {
                    let out = message(4).with(tag::PROOF, m2.to_vec());
                    if cs.transient {
                        return Ok((tlv_reply(req, out), Some(k.to_vec())));
                    }
                    cs.k = Some(k);
                    Ok((tlv_reply(req, out), None))
                }
                None => Ok((tlv_reply(req, tlv_error(4, errors::AUTHENTICATION)), None)),
            }
        }
        Some(5) => {
            let Some(k) = cs.k.take() else {
                return Ok((tlv_reply(req, tlv_error(6, errors::UNKNOWN)), None));
            };
            let key = derive(&k, SETUP_ENCRYPT);
            let sub = open(&key, b"PS-Msg05", required(&tlv, tag::ENCRYPTED_DATA)?)?;
            let id = required(&sub, tag::IDENTIFIER)?.to_vec();
            let ltpk: [u8; 32] = required(&sub, tag::PUBLIC_KEY)?.try_into().unwrap();
            let ios_x = derive(&k, SETUP_SENDER_SIGN);
            if ed25519_verify(
                &ltpk,
                &[&ios_x[..], &id, &ltpk].concat(),
                required(&sub, tag::SIGNATURE)?,
            )
            .is_err()
            {
                return Ok((tlv_reply(req, tlv_error(6, errors::AUTHENTICATION)), None));
            }
            {
                let mut st = state.lock().unwrap();
                st.pairings.retain(|(i, _)| *i != id);
                st.pairings.push((id, ltpk));
            }
            let ours = Ed25519KeyPair::from_seed(&cfg.seed)?;
            let acc_x = derive(&k, SETUP_RECEIVER_SIGN);
            let pk = ours.public_key();
            let sig = ours.sign(&[&acc_x[..], &cfg.id, &pk].concat());
            let sub = Tlv::new()
                .with(tag::IDENTIFIER, cfg.id.clone())
                .with(tag::PUBLIC_KEY, pk.to_vec())
                .with(tag::SIGNATURE, sig.to_vec());
            let encrypted = seal(&key, b"PS-Msg06", &sub);
            let out = message(6).with(tag::ENCRYPTED_DATA, encrypted);
            Ok((tlv_reply(req, out), None))
        }
        _ => Ok((tlv_reply(req, tlv_error(2, errors::UNKNOWN)), None)),
    }
}

fn pair_verify(
    req: &Request,
    cs: &mut ConnState,
    state: &Mutex<State>,
    cfg: &Config,
) -> Result<Handled> {
    let tlv = Tlv::from_bytes(&req.body)?;
    let key = Ed25519KeyPair::from_seed(&cfg.seed)?;
    match state_of(&tlv) {
        Some(1) => {
            let theirs: [u8; 32] = required(&tlv, tag::PUBLIC_KEY)?.try_into().unwrap();
            let eph = X25519KeyPair::new(&mut SystemRandom)?;
            let ours = eph.public;
            let shared = eph.agree(&theirs)?;
            let vkey = derive(&shared, VERIFY_ENCRYPT);
            let sig = key.sign(&[&ours[..], &cfg.id, &theirs].concat());
            let sub = Tlv::new()
                .with(tag::IDENTIFIER, cfg.id.clone())
                .with(tag::SIGNATURE, sig.to_vec());
            let encrypted = seal(&vkey, b"PV-Msg02", &sub);
            cs.verify = Some((shared, ours, theirs));
            let out = message(2)
                .with(tag::PUBLIC_KEY, ours.to_vec())
                .with(tag::ENCRYPTED_DATA, encrypted);
            Ok((tlv_reply(req, out), None))
        }
        Some(3) => {
            let Some((shared, ours, theirs)) = cs.verify.take() else {
                return Ok((tlv_reply(req, tlv_error(4, errors::UNKNOWN)), None));
            };
            let vkey = derive(&shared, VERIFY_ENCRYPT);
            let sub = open(&vkey, b"PV-Msg03", required(&tlv, tag::ENCRYPTED_DATA)?)?;
            let id = required(&sub, tag::IDENTIFIER)?;
            let ltpk = state
                .lock()
                .unwrap()
                .pairings
                .iter()
                .find(|(i, _)| i == id)
                .map(|(_, pk)| *pk);
            let ok = ltpk.is_some_and(|pk| {
                ed25519_verify(
                    &pk,
                    &[&theirs[..], id, &ours].concat(),
                    sub.get(tag::SIGNATURE).unwrap_or_default(),
                )
                .is_ok()
            });
            if !ok {
                return Ok((tlv_reply(req, tlv_error(4, errors::AUTHENTICATION)), None));
            }
            let out = message(4);
            Ok((tlv_reply(req, out), Some(shared.to_vec())))
        }
        _ => Ok((tlv_reply(req, tlv_error(2, errors::UNKNOWN)), None)),
    }
}
