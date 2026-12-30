use crate::wire::plist::Plist;
use crate::wire::{Malformed, Result};

// 0..4    message length, big-endian
// 4..8    `sync`, `asyn` or `rply`
// 8..16   sender data, returned in the reply
// 16..20  command
// 20..28  token, returned in the reply
// 28..32  status, big-endian
const HEADER: usize = 32;
const MAX_MESSAGE: usize = 1 << 20;

const FIELDS: [&str; 7] = [
    "lostPackets",
    "latePackets",
    "unrecoveredPackets",
    "totalGlitches",
    "latencyMs",
    "retransmitSends",
    "RenderDeadlineMinMs",
];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Report {
    header: [u8; HEADER],
    content: Option<Plist>,
}

impl Report {
    pub(crate) fn parse(data: &[u8]) -> Result<Option<(Report, usize)>> {
        let Some(&header) = data.first_chunk::<HEADER>() else {
            return Ok(None);
        };
        let [a, b, c, d, ..] = header;
        let len = u32::from_be_bytes([a, b, c, d]) as usize;
        if !(HEADER..=MAX_MESSAGE).contains(&len) {
            return Err(Malformed("report: invalid length"));
        }
        Ok(data.get(HEADER..len).map(|content| {
            let content = Plist::from_bytes(content).ok();
            (Report { header, content }, len)
        }))
    }

    pub(crate) fn reply(&self) -> Option<Vec<u8>> {
        if &self.header[4..8] != b"sync" {
            return None;
        }
        let mut reply = self.header;
        reply[..4].copy_from_slice(&(HEADER as u32).to_be_bytes());
        reply[4..8].copy_from_slice(b"rply");
        reply[28..].fill(0);
        Some(reply.to_vec())
    }

    pub(crate) fn summary(&self) -> String {
        let number = |key: &&str| {
            let n = self.content.as_ref()?.get(key)?.as_i128()?;
            Some(format!("{key}={n}"))
        };
        let fields: Vec<String> = FIELDS.iter().filter_map(number).collect();
        fields.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::vectors;

    #[test]
    fn apple_tv_reports() {
        let blocks = vectors::load("airplay-mirror/appletv-session.txt");
        let sent = blocks
            .iter()
            .filter(|b| b.name().starts_with("Apple TV MediaDataControl"))
            .map(|b| [b.hex("header"), b.hex("payload_bplist")].concat());
        let summaries: Vec<String> = sent
            .map(|message| {
                assert_eq!(Report::parse(&message[..message.len() - 1]), Ok(None));
                let (report, len) = Report::parse(&message).unwrap().unwrap();
                assert_eq!((len, report.reply()), (message.len(), None));
                report.summary()
            })
            .collect();
        let expected = "lostPackets=0 latePackets=58";
        assert!(
            summaries.iter().any(|s| s.starts_with(expected)),
            "{summaries:?}"
        );
    }

    #[test]
    fn replies_to_synchronous_messages() {
        let b = vectors::load("airplay-mirror/channels.txt")
            .into_iter()
            .find(|b| b.get("request_header").is_some())
            .unwrap();
        let mut request = b.hex("request_header");
        let len = u32::from_be_bytes(request[..4].try_into().unwrap()) as usize;
        request.resize(len, 0);
        let (report, _) = Report::parse(&request).unwrap().unwrap();
        assert_eq!(report.reply().unwrap(), b.hex("reply"));
        request[..4].copy_from_slice(&[0, 0, 0, 4]);
        assert!(Report::parse(&request).is_err());
    }
}
