use std::cell::Cell;
use std::net::SocketAddr;
use std::pin::pin;
use std::rc::Rc;
use std::time::Duration;

use tokio::time::error::Elapsed;
use tokio::time::{sleep, timeout};

use super::link::Link;
use super::network::Network;
use crate::airplay::keys::ChannelKeys;
use crate::error::{Error, ErrorKind, Result};
use crate::wire::rtsp::{Request, Response, Version};

pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
// macOS answers status 403 to session requests without a user agent.
const USER_AGENT: &str = "AirPlay/935.7.1";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const APPROVAL_AFTER: Duration = Duration::from_millis(1500);

pub(crate) struct Approval {
    notify: Box<dyn Fn()>,
    sent: Cell<bool>,
}

impl Approval {
    pub(crate) fn new(notify: impl Fn() + 'static) -> Rc<Approval> {
        Rc::new(Approval {
            notify: Box::new(notify),
            sent: Cell::new(false),
        })
    }

    pub(crate) fn code_entered(&self) {
        self.sent.set(true);
    }
}

pub(crate) struct Control {
    link: Link,
    pub(crate) local: SocketAddr,
    pub(crate) peer: SocketAddr,
    sequence: u32,
    usable: bool,
    pub(crate) approval: Option<Rc<Approval>>,
}

pub(crate) fn request(method: &str, target: &str) -> Request {
    Request::new(method, target, Version::Rtsp10)
}

impl Control {
    pub(crate) async fn open(
        network: &dyn Network,
        addr: SocketAddr,
        approval: Option<Rc<Approval>>,
    ) -> Result<Control> {
        let connection = network.connect_within(addr, CONNECT_TIMEOUT).await?;
        Ok(Control {
            link: Link::new(connection.stream, None),
            local: connection.local,
            peer: connection.peer,
            sequence: 0,
            usable: true,
            approval,
        })
    }

    pub(crate) fn encrypt(&mut self, secret: &[u8]) -> Result<()> {
        self.link.encrypt(&ChannelKeys::control(secret))
    }

    pub(crate) async fn closed(&mut self) {
        while self.link.receive().await.is_ok_and(|is_open| is_open) {}
    }

    pub(crate) async fn send(&mut self, request: Request, limit: Duration) -> Result<Response> {
        if !self.usable {
            let message = "connection unusable after an error";
            return Err(Error::new(ErrorKind::Unreachable, message));
        }
        let name = format!("{} {}", request.method, request.target);
        debug!("> {name}");
        let result = self.exchange_with_approval(request, limit).await;
        let result = result.unwrap_or_else(|_| {
            let message = format!("no answer to {name}");
            Err(Error::new(ErrorKind::Unreachable, message))
        });
        match &result {
            Ok(r) => debug!("< {} {} ({name})", r.status, r.reason),
            Err(_) => self.usable = false,
        }
        result
    }

    async fn exchange_with_approval(
        &mut self,
        request: Request,
        limit: Duration,
    ) -> std::result::Result<Result<Response>, Elapsed> {
        let approval = self.approval.clone().filter(|a| !a.sent.get());
        let mut exchange = pin!(timeout(limit, self.exchange(request)));
        match approval {
            None => exchange.await,
            Some(a) => tokio::select! {
                biased;
                result = &mut exchange => result,
                () = sleep(APPROVAL_AFTER) => {
                    a.sent.set(true);
                    (a.notify)();
                    exchange.await
                }
            },
        }
    }

    async fn exchange(&mut self, mut request: Request) -> Result<Response> {
        self.sequence += 1;
        request.headers.set("CSeq", self.sequence.to_string());
        request.headers.set("Content-Length", "");
        if request.headers.get("User-Agent").is_none() {
            request.headers.set("User-Agent", USER_AGENT);
        }
        let bytes = request.to_bytes()?;
        self.usable = false;
        self.link.write(&bytes).await?;
        self.usable = true;
        loop {
            let Some(response) = self.link.read(Response::parse).await? else {
                let message = "receiver closed the connection";
                return Err(Error::new(ErrorKind::Unreachable, message));
            };
            let sequence = response
                .headers
                .get("CSeq")
                .and_then(|s| s.trim().parse().ok());
            if sequence.is_none_or(|s: u32| s >= self.sequence) {
                return Ok(response);
            }
        }
    }
}

pub(crate) fn check(response: Response, what: &str) -> Result<Response> {
    if response.is_success() {
        return Ok(response);
    }
    let kind = match response.status {
        401 | 403 | 470 => ErrorKind::WrongCode,
        _ => ErrorKind::Other,
    };
    let message = format!("{what} failed: {} {}", response.status, response.reason);
    Err(Error::new(kind, message))
}
