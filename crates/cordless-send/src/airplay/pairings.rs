use std::net::IpAddr;

use super::pairing::{self, Identity, Peer};
use crate::system::crypto::{Ed25519KeyPair, Key};
use crate::system::random::Random;
use crate::wire::plist::Plist;
use crate::wire::{Malformed, Result};

const INVALID: Malformed = Malformed("pairings: invalid file");

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pairing {
    pub(crate) peer: Peer,
    pub(crate) name: String,
    pub(crate) device_id: Option<String>,
    pub(crate) address: IpAddr,
    pub(crate) legacy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReceiverVersion {
    pub(crate) device_id: String,
    pub(crate) source_version: String,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Lookup<'a> {
    pub(crate) public_key: Option<&'a [u8]>,
    pub(crate) device_id: Option<&'a str>,
    pub(crate) name: Option<&'a str>,
    pub(crate) address: IpAddr,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Pairings {
    identity: Option<Identity>,
    list: Vec<Pairing>,
    without_ptp: Vec<ReceiverVersion>,
}

impl Pairings {
    pub(crate) fn has_identity(&self) -> bool {
        self.identity.is_some()
    }

    pub(crate) fn identity(&mut self, random: &mut dyn Random) -> pairing::Result<Identity> {
        if self.identity.is_none() {
            self.identity = Some(Identity::new(random)?);
        }
        self.identity
            .clone()
            .ok_or(pairing::Error::Invalid("no identity"))
    }

    pub(crate) fn names(&self) -> Vec<String> {
        self.list.iter().map(|p| p.name.clone()).collect()
    }

    pub(crate) fn find(&self, wanted: Lookup<'_>) -> Option<&Pairing> {
        let same_id = |p: &Pairing| {
            let ids = p.device_id.as_deref().zip(wanted.device_id);
            ids.map(|(a, b)| a.eq_ignore_ascii_case(b))
        };
        let certain =
            |p: &&Pairing| wanted.public_key == Some(&p.peer.key[..]) || same_id(p) == Some(true);
        let likely = |p: &&Pairing| {
            let same_name = wanted
                .name
                .is_some_and(|n| n.to_lowercase() == p.name.to_lowercase());
            same_id(p) != Some(false) && (same_name || p.address == wanted.address)
        };
        let mut all = self.list.iter();
        all.find(certain).or_else(|| self.list.iter().find(likely))
    }

    pub(crate) fn insert(&mut self, pairing: Pairing) {
        let same = |p: &Pairing| p.peer.id == pairing.peer.id || p.peer.key == pairing.peer.key;
        self.list.retain(|p| !same(p));
        self.list.push(pairing);
    }

    pub(crate) fn lacks_ptp(&self, receiver: &ReceiverVersion) -> bool {
        self.without_ptp.contains(receiver)
    }

    pub(crate) fn set_lacks_ptp(&mut self, receiver: ReceiverVersion) {
        self.without_ptp
            .retain(|r| r.device_id != receiver.device_id);
        self.without_ptp.push(receiver);
    }

    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let identity = self.identity.as_ref();
        let list = self.list.iter().map(|p| {
            Plist::dict()
                .with("id", Plist::data(p.peer.id.clone()))
                .with("key", Plist::data(p.peer.key))
                .with("name", &p.name)
                .with_opt("device_id", p.device_id.as_ref())
                .with("address", p.address.to_string())
                .with("legacy", p.legacy)
        });
        let without_ptp = self.without_ptp.iter().map(|r| {
            Plist::dict()
                .with("device_id", &r.device_id)
                .with("source_version", &r.source_version)
        });
        Plist::dict()
            .with_opt("id", identity.map(|i| &i.id))
            .with_opt("seed", identity.map(|i| Plist::data(*i.key.seed())))
            .with("receivers", Plist::array(list))
            .with("without_ptp", Plist::array(without_ptp))
            .to_bytes()
    }

    pub(crate) fn from_bytes(file: &[u8]) -> Result<Pairings> {
        let file = Plist::from_bytes(file)?;
        let text = |d: &Plist, key: &str| Some(d.get(key)?.as_str()?.to_owned());
        let data = |d: &Plist, key: &str| Some(d.get(key)?.as_data()?.to_vec());
        let list = |key: &str| file.get(key).and_then(Plist::as_array).ok_or(INVALID);
        let identity = match (text(&file, "id"), data(&file, "seed")) {
            (Some(id), Some(seed)) => Some(Identity {
                id,
                key: Ed25519KeyPair::from_seed(&seed).map_err(|_| INVALID)?,
            }),
            _ => None,
        };
        let pairing = |d: &Plist| {
            Some(Pairing {
                peer: Peer {
                    id: data(d, "id")?,
                    key: Key::try_from(data(d, "key")?).ok()?,
                },
                name: text(d, "name")?,
                device_id: text(d, "device_id"),
                address: text(d, "address")?.parse().ok()?,
                legacy: d.get("legacy")?.as_bool()?,
            })
        };
        let version = |d: &Plist| {
            Some(ReceiverVersion {
                device_id: text(d, "device_id")?,
                source_version: text(d, "source_version")?,
            })
        };
        let pairings: Option<_> = list("receivers")?.iter().map(pairing).collect();
        let without_ptp: Option<_> = list("without_ptp")?.iter().map(version).collect();
        Ok(Pairings {
            identity,
            list: pairings.ok_or(INVALID)?,
            without_ptp: without_ptp.ok_or(INVALID)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::random::Seeded;

    fn pairing(n: u8) -> Pairing {
        Pairing {
            peer: Peer {
                id: vec![n],
                key: [n; 32],
            },
            name: format!("TV {n}"),
            device_id: (n != 3).then(|| format!("AA:0{n}")),
            address: [192, 168, 1, n].into(),
            legacy: n == 2,
        }
    }

    fn pairings() -> Pairings {
        let mut p = Pairings::default();
        p.identity(&mut Seeded(0)).unwrap();
        (1..=3).for_each(|n| p.insert(pairing(n)));
        p
    }

    const ANYWHERE: Lookup<'_> = Lookup {
        public_key: None,
        device_id: None,
        name: None,
        address: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
    };

    #[test]
    fn finds_by_key_or_id_before_name_and_address() {
        let p = pairings();
        let find = |l: Lookup<'_>| p.find(l).map(|p| p.peer.id[0]);
        let first = Lookup {
            name: Some("tv 1"),
            ..ANYWHERE
        };
        assert_eq!(find(first), Some(1));
        assert_eq!(
            find(Lookup {
                public_key: Some(&[2; 32]),
                ..first
            }),
            Some(2)
        );
        assert_eq!(
            find(Lookup {
                device_id: Some("aa:02"),
                ..first
            }),
            Some(2)
        );
        assert_eq!(
            find(Lookup {
                device_id: Some("aa:09"),
                ..first
            }),
            None
        );
        let address = [192, 168, 1, 3].into();
        assert_eq!(
            find(Lookup {
                address,
                ..ANYWHERE
            }),
            Some(3)
        );
        assert_eq!(find(ANYWHERE), None);
    }

    #[test]
    fn a_new_pairing_replaces_the_old_one() {
        let mut p = pairings();
        let mut new = pairing(1);
        new.peer.key = [9; 32];
        p.insert(new.clone());
        assert_eq!(p.list.len(), 3);
        let id = Lookup {
            device_id: Some("AA:01"),
            ..ANYWHERE
        };
        assert_eq!(p.find(id), Some(&new));
    }

    #[test]
    fn ptp_is_tried_again_with_a_new_version() {
        let mut p = pairings();
        let version = |v: &str| ReceiverVersion {
            device_id: "AA".into(),
            source_version: v.into(),
        };
        p.set_lacks_ptp(version("1"));
        assert!(p.lacks_ptp(&version("1")) && !p.lacks_ptp(&version("2")));
        p.set_lacks_ptp(version("2"));
        assert!(!p.lacks_ptp(&version("1")) && p.lacks_ptp(&version("2")));
    }

    #[test]
    fn file_round_trip() {
        let mut p = pairings();
        p.set_lacks_ptp(ReceiverVersion {
            device_id: "AA".into(),
            source_version: "1".into(),
        });
        let read = Pairings::from_bytes(&p.to_bytes()).unwrap();
        assert_eq!((&read.list, &read.without_ptp), (&p.list, &p.without_ptp));
        let [read, p] = [read, p].map(|mut p| p.identity(&mut Seeded(5)).unwrap());
        assert_eq!((read.id, read.key.seed()), (p.id, p.key.seed()));
        assert!(Pairings::from_bytes(b"").is_err());
        assert!(Pairings::from_bytes(&Plist::dict().to_bytes()).is_err());
    }
}
