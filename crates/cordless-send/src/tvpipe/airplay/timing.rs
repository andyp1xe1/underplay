use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::airplay::time::{self, timing_reply, timing_request, Timestamp};
use crate::tvpipe::error::{Error, Result};

#[derive(Debug)]
pub struct PtpClock(Mutex<time::Timeline>);

impl PtpClock {
    pub fn new(local: Instant, remote: Timestamp, id: u64) -> PtpClock {
        PtpClock(Mutex::new(time::Timeline::ptp(local, remote, id)))
    }

    fn get(&self) -> MutexGuard<'_, time::Timeline> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn reanchor(&self, local: Instant, remote: Timestamp) {
        self.get().advance_to(local, remote);
    }

    pub fn timeline(&self) -> u64 {
        self.get().id()
    }

    pub fn set_timeline(&self, id: u64) {
        self.get().set_id(id);
    }
}

fn ntp_clock() -> time::Timeline {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    time::Timeline::ntp(*ORIGIN.get_or_init(Instant::now))
}

fn ntp_now() -> Timestamp {
    let clock = ntp_clock();
    clock.at(Instant::now())
}

#[derive(Debug, Clone)]
pub enum Timeline {
    Ptp(Arc<PtpClock>),
    Ntp,
}

impl Timeline {
    pub fn at(&self, t: Instant) -> Timestamp {
        match self {
            Timeline::Ptp(c) => c.get().at(t),
            Timeline::Ntp => ntp_clock().at(t),
        }
    }

    pub fn timeline_id(&self) -> u64 {
        match self {
            Timeline::Ptp(c) => c.timeline(),
            Timeline::Ntp => 0,
        }
    }
}

/// Answers timing requests on the timing socket until stopped.
pub struct NtpResponder {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl NtpResponder {
    /// Serves `sock` (already bound and advertised); only answers `peer_ip`.
    pub fn start(sock: UdpSocket, peer_ip: std::net::IpAddr) -> Result<NtpResponder> {
        sock.set_read_timeout(Some(Duration::from_millis(100)))
            .map_err(|e| Error::io("airplay: timing socket", e))?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("airplay-ntp".into())
            .spawn(move || {
                let mut buf = [0u8; 128];
                while !flag.load(Ordering::Acquire) {
                    let (n, from) = match sock.recv_from(&mut buf) {
                        Ok(v) => v,
                        Err(_) => continue,
                    };
                    let recv = ntp_now();
                    if from.ip() != peer_ip {
                        continue;
                    }
                    if let Some(reply) = timing_reply(&buf[..n], recv, ntp_now()) {
                        trace!("ntp: timing request from {from}");
                        let _ = sock.send_to(&reply, from);
                    }
                }
            })
            .map_err(|e| Error::io("airplay: spawn NTP responder", e))?;
        Ok(NtpResponder {
            stop,
            thread: Some(thread),
        })
    }

    /// Sends three timing requests to `to`, 100 ms apart (§7.3).
    pub fn initiate(sock: &UdpSocket, to: SocketAddr) {
        for seq in 1..=3u16 {
            let _ = sock.send_to(&timing_request(seq, ntp_now()), to);
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for NtpResponder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntp_responder_answers_over_udp() {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = sock.local_addr().unwrap();
        let _r = NtpResponder::start(sock, addr.ip()).unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client
            .send_to(&timing_request(5, Timestamp(42)), addr)
            .unwrap();
        let mut buf = [0u8; 64];
        let (n, _) = client.recv_from(&mut buf).unwrap();
        assert_eq!(n, 32);
        assert_eq!(buf[1], 0xd3);
        assert_eq!(&buf[8..16], &Timestamp(42).since_1900().0.to_be_bytes());
        let recv = u64::from_be_bytes(buf[16..24].try_into().unwrap());
        assert!(recv >= Timestamp(0).since_1900().0);
    }
}
