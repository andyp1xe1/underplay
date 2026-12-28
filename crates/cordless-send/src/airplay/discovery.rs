use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use super::features::{Feature, Features, PASSWORD_REQUIRED};
use crate::wire::dns::{self, Data, Name, Record};
use crate::wire::Result;

const SERVICE: [&str; 3] = ["_airplay", "_tcp", "local"];

const ASK_AGAIN: Duration = Duration::from_secs(1);

const MAX_PAUSE: Duration = Duration::from_secs(30);
// The validity in the records is not used: it is 10 s in replies to an ephemeral port and up to 75
// minutes in others. A receiver is removed after three queries without an answer.
const MAX_AGE: Duration = Duration::from_secs(100);
const REFRESH_AFTER: Duration = Duration::from_secs(60);

// Status bits that mean the receiver only accepts PIN pairing.
const PIN_PAIRING: u32 = 0x208;

// `acl` and `act` values.
const HOME_MEMBERS_ONLY: &str = "1";
const OWNER_ONLY: &str = "2";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Advertisement {
    pub(crate) name: String,
    pub(crate) addr: SocketAddr,
    pub(crate) model: Option<String>,
    pub(crate) device_id: Option<String>,
    pub(crate) public_key: Option<Vec<u8>>,
    pub(crate) features: Option<Features>,
    pub(crate) status: u32,
    pub(crate) home_only: bool,
    pub(crate) owner_only: bool,
}

impl Advertisement {
    fn new(name: String, addr: SocketAddr, txt: &[(String, String)]) -> Advertisement {
        let value = |key: &str| {
            let (_, value) = txt.iter().find(|(k, _)| k == key)?;
            (!value.is_empty()).then_some(value.as_str())
        };
        let mut status = value("flags").and_then(parse_hex).unwrap_or_default() as u32;
        let yes = ["1", "true", "yes"];
        if value("pw").is_some_and(|v| yes.iter().any(|y| v.eq_ignore_ascii_case(y))) {
            status |= PASSWORD_REQUIRED;
        }
        Advertisement {
            name,
            addr,
            model: value("model").map(str::to_owned),
            device_id: value("deviceid").map(str::to_owned),
            public_key: value("pk").and_then(parse_key),
            features: value("features").and_then(parse_features),
            status,
            home_only: value("acl") == Some(HOME_MEMBERS_ONLY),
            owner_only: value("act") == Some(OWNER_ONLY),
        }
    }

    pub(crate) fn shows_video(&self) -> bool {
        self.features
            .is_none_or(|f| f.has(Feature::ScreenMirroring))
    }

    pub(crate) fn requires_pin(&self) -> bool {
        self.status & PIN_PAIRING != 0
    }

    pub(crate) fn password_is_pin(&self) -> bool {
        self.features
            .is_some_and(|f| f.password_is_pin(self.status))
    }
}

fn parse_hex(text: &str) -> Option<u64> {
    let digits = text.trim().strip_prefix("0x").unwrap_or(text.trim());
    let valid = (1..=8).contains(&digits.len()) && !digits.starts_with('+');
    valid.then(|| u64::from_str_radix(digits, 16).ok())?
}

fn parse_features(text: &str) -> Option<Features> {
    let (low, high) = text.split_once(',').unwrap_or((text, "0"));
    Some(Features(parse_hex(low)? | parse_hex(high)? << 32))
}

fn parse_key(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if digits.len() != 64 {
        return None;
    }
    let byte = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
    digits.chunks_exact(2).map(byte).collect()
}

struct Known {
    record: Record,
    since: Instant,
}

impl Known {
    fn expires(&self) -> Instant {
        self.since + MAX_AGE
    }
}

pub(crate) struct Browser {
    service: Name,
    records: Vec<Known>,
    asked: Vec<(Name, u16, Instant)>,
    next_query: Instant,
    pause: Duration,
    id: u16,
}

impl Browser {
    pub(crate) fn new(now: Instant) -> Browser {
        Browser {
            service: Name::new(&SERVICE),
            records: Vec::new(),
            asked: Vec::new(),
            next_query: now,
            pause: Duration::from_secs(1),
            id: 0,
        }
    }

    pub(crate) fn next_query(&self) -> Instant {
        let expiry = self.records.iter().map(Known::expires);
        expiry.fold(self.next_query, Instant::min)
    }

    pub(crate) fn receive(&mut self, packet: &[u8], now: Instant) -> Result<()> {
        for new in dns::parse_response(packet)? {
            let replaces = |old: &Record| {
                let same_kind =
                    std::mem::discriminant(&old.data) == std::mem::discriminant(&new.data);
                let single = matches!(new.data, Data::Srv { .. } | Data::Txt(_));
                old.name == new.name && same_kind && (single || old.data == new.data)
            };
            self.records.retain(|old| !replaces(&old.record));
            if new.ttl > 0 {
                self.records.push(Known {
                    record: new,
                    since: now,
                });
            }
        }
        Ok(())
    }

    pub(crate) fn queries(&mut self, now: Instant) -> Vec<Vec<u8>> {
        self.records.retain(|known| now < known.expires());
        let mut due = Vec::new();
        if now >= self.next_query {
            due.push((self.service.clone(), dns::PTR));
            self.next_query = now + self.pause;
            self.pause = MAX_PAUSE.min(self.pause * 2);
        }
        self.asked.retain(|(_, _, at)| now - *at < ASK_AGAIN);
        for (name, kind) in self.missing(now) {
            if !self.asked.iter().any(|(n, k, _)| *n == name && *k == kind) {
                self.asked.push((name.clone(), kind, now));
                due.push((name, kind));
            }
        }
        due.iter()
            .map(|(name, kind)| {
                self.id = self.id.wrapping_add(1);
                dns::query(self.id, name, *kind)
            })
            .collect()
    }

    fn missing(&self, now: Instant) -> Vec<(Name, u16)> {
        let is_fresh = |known: &Known| now < known.since + REFRESH_AFTER;
        let has = |name: &Name, kind: fn(&Data) -> bool| {
            let mut fresh = self.records.iter().filter(|known| is_fresh(known));
            fresh.any(|known| known.record.name == *name && kind(&known.record.data))
        };
        let mut out = Vec::new();
        for instance in self.instances() {
            if !has(instance, |data| matches!(data, Data::Txt(_))) {
                out.push((instance.clone(), dns::TXT));
            }
            if !has(instance, |data| matches!(data, Data::Srv { .. })) {
                out.push((instance.clone(), dns::SRV));
            }
            let host = self.location(instance).map(|(_, host)| host);
            let is_address = |data: &Data| matches!(data, Data::A(_) | Data::Aaaa(_));
            if let Some(host) = host.filter(|host| !has(host, is_address)) {
                out.push((host.clone(), dns::A));
            }
        }
        out
    }

    fn named<'a>(&'a self, name: &'a Name) -> impl Iterator<Item = &'a Data> {
        let records = self.records.iter().map(|known| &known.record);
        records.filter(move |r| r.name == *name).map(|r| &r.data)
    }

    fn instances(&self) -> impl Iterator<Item = &Name> {
        self.named(&self.service).filter_map(|data| match data {
            Data::Ptr(name) => Some(name),
            _ => None,
        })
    }

    fn location<'a>(&'a self, instance: &'a Name) -> Option<(u16, &'a Name)> {
        self.named(instance).find_map(|data| match data {
            Data::Srv { port, target } => Some((*port, target)),
            _ => None,
        })
    }

    fn text<'a>(&'a self, instance: &'a Name) -> Option<&'a [(String, String)]> {
        self.named(instance).find_map(|data| match data {
            Data::Txt(pairs) => Some(&pairs[..]),
            _ => None,
        })
    }

    fn address(&self, host: &Name) -> Option<IpAddr> {
        let v4 = self.named(host).find_map(|d| match d {
            Data::A(ip) => Some(IpAddr::V4(*ip)),
            _ => None,
        });
        let v6 = || {
            self.named(host).find_map(|d| match d {
                Data::Aaaa(ip) if !ip.is_unicast_link_local() => Some(IpAddr::V6(*ip)),
                _ => None,
            })
        };
        v4.or_else(v6)
    }

    pub(crate) fn receivers(&self) -> Vec<Advertisement> {
        let mut out: Vec<Advertisement> = self
            .instances()
            .filter_map(|instance| {
                let (port, host) = self.location(instance)?;
                let addr = SocketAddr::new(self.address(host)?, port);
                let name = instance.first_label().to_owned();
                Some(Advertisement::new(name, addr, self.text(instance)?))
            })
            .collect();
        out.sort_by_key(|r| r.name.to_lowercase());
        out
    }

    pub(crate) fn find(&self, name: &str) -> Option<Advertisement> {
        let wanted = name.to_lowercase();
        let mut receivers = self.receivers().into_iter();
        receivers.find(|r| r.name.to_lowercase() == wanted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::vectors;

    fn browsed(start: Instant) -> Browser {
        let mut browser = Browser::new(start);
        for (_, packet) in vectors::captured_packets() {
            browser.receive(&packet, start).unwrap();
        }
        browser
    }

    fn advertised(txt: &[(&str, &str)]) -> Advertisement {
        let txt: Vec<_> = txt
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Advertisement::new("TV".into(), "127.0.0.1:7000".parse().unwrap(), &txt)
    }

    #[test]
    fn captured_network() {
        let browser = browsed(Instant::now());
        assert_eq!(browser.receivers().len(), 13);
        let tv = browser.find("livingroom (2)").unwrap();
        assert_eq!(tv.addr, "192.168.1.34:7000".parse().unwrap());
        assert_eq!(tv.model.as_deref(), Some("AppleTV6,2"));
        assert_eq!(tv.device_id.as_deref(), Some("AA:BB:CC:00:00:0A"));
        assert_eq!(tv.features, Some(Features(0x3c17_7fde_4a7f_dfd5)));
        assert_eq!(tv.status, 0x644);
        assert_eq!(tv.public_key.as_ref().unwrap().len(), 32);
        assert!(tv.shows_video() && tv.requires_pin());
        assert!(!browser.find("Kitchen").unwrap().shows_video());
        assert_eq!(browser.find("Living"), None);
    }

    #[test]
    fn queries_back_off() {
        let start = Instant::now();
        let mut browser = Browser::new(start);
        let sent: Vec<u64> = (0..80)
            .filter(|t| {
                !browser
                    .queries(start + Duration::from_millis(t * 100))
                    .is_empty()
            })
            .collect();
        assert_eq!(sent, [0, 10, 30, 70]);
    }

    #[test]
    fn asks_for_missing_records() {
        let start = Instant::now();
        let mut browser = browsed(start);
        browser.queries(start);
        let hosts: Vec<Name> = browser
            .instances()
            .filter_map(|i| Some(browser.location(i)?.1.clone()))
            .collect();
        let tv = browser.find("Livingroom (2)").unwrap();
        let without_address =
            |known: &Known| !matches!(known.record.data, Data::A(_) | Data::Aaaa(_));
        browser.records.retain(without_address);
        assert!(browser.receivers().is_empty());
        let missing = browser.missing(start);
        assert_eq!(missing.len(), hosts.len());
        assert!(missing
            .iter()
            .all(|(n, k)| hosts.contains(n) && *k == dns::A));
        let later = |ms| start + Duration::from_millis(ms);
        assert_eq!(browser.queries(later(10)).len(), hosts.len());
        assert_eq!(browser.queries(later(500)).len(), 0);
        assert!(browser.queries(later(1010)).len() >= hosts.len());
        for (_, packet) in vectors::captured_packets() {
            browser.receive(&packet, later(1010)).unwrap();
        }
        assert_eq!(browser.find("Livingroom (2)"), Some(tv));
    }

    #[test]
    fn forgets_receivers_that_stop_answering() {
        let start = Instant::now();
        let mut browser = browsed(start);
        let mut asked_again = 0;
        for second in 0..200 {
            let now = start + Duration::from_secs(second);
            asked_again += usize::from(!browser.queries(now).is_empty() && second > 60);
            let expected = if second < MAX_AGE.as_secs() { 13 } else { 0 };
            assert!(browser.receivers().len() <= expected, "{second}");
        }
        assert!(asked_again >= 3);
        assert!(browser.records.is_empty());
    }

    #[test]
    fn keeps_receivers_that_answer() {
        let start = Instant::now();
        let mut browser = browsed(start);
        let known = browser.receivers();
        for second in 0..600 {
            let now = start + Duration::from_secs(second);
            if !browser.queries(now).is_empty() {
                for (_, packet) in vectors::captured_packets() {
                    browser.receive(&packet, now).unwrap();
                }
            }
            assert_eq!(browser.receivers(), known, "{second}");
        }
    }

    #[test]
    fn forgets_records_with_a_ttl_of_zero() {
        let now = Instant::now();
        let mut browser = Browser::new(now);
        let ptr = b"\0\0\x84\0\0\0\0\x01\0\0\0\0\x08_airplay\x04_tcp\x05local\0\0\x0c\0\x01";
        let packet = |ttl: u8| [&ptr[..], &[0, 0, 0, ttl, 0, 5, 2, b'T', b'V', 0xc0, 12]].concat();
        browser.receive(&packet(10), now).unwrap();
        browser.receive(&packet(10), now).unwrap();
        assert_eq!(browser.instances().count(), 1);
        browser.receive(&packet(0), now).unwrap();
        assert_eq!(browser.instances().count(), 0);
    }

    #[test]
    fn feature_strings() {
        let features = |text| parse_features(text).map(|f| f.0);
        assert_eq!(features("0x5A7FFFF7,0x1E"), Some(0x1e_5a7f_fff7));
        assert_eq!(features("0x1,0x2"), Some(0x2_0000_0001));
        assert_eq!(features("0x77"), Some(0x77));
        for bad in ["", "0x", "0x123456789", "0x1,", "0x1,0x2,0x3", "0xZZ"] {
            assert_eq!(features(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn access_and_passwords() {
        let lg = ("features", "0x7F8AD0,0xB8BCF46");
        assert!(advertised(&[lg, ("flags", "0x244")]).requires_pin());
        assert!(advertised(&[lg, ("flags", "0x4c4")]).password_is_pin());
        assert!(advertised(&[lg, ("pw", "true")]).password_is_pin());
        assert!(!advertised(&[lg, ("flags", "0x4cc")]).password_is_pin());
        assert!(advertised(&[("acl", "1")]).home_only);
        assert!(advertised(&[("act", "2")]).owner_only);
        let open = advertised(&[("acl", "0"), ("act", "1"), ("pk", "zz"), ("flags", "x")]);
        assert!(!open.home_only && !open.owner_only && open.public_key.is_none());
        assert!(open.shows_video() && !open.requires_pin());
    }
}
