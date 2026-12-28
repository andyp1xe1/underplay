use std::net::SocketAddr;

use crate::airplay::discovery::Advertisement;
use crate::airplay::features::Features;
use crate::airplay::pairings::Lookup;
use crate::error::{Error, ErrorKind, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) addr: SocketAddr,
    pub(crate) advertised: Option<Advertisement>,
}

impl Target {
    pub(crate) fn label(&self) -> String {
        match &self.advertised {
            Some(a) => a.name.clone(),
            None => self.addr.to_string(),
        }
    }

    pub(crate) fn lookup(&self) -> Lookup<'_> {
        let a = self.advertised.as_ref();
        Lookup {
            public_key: a.and_then(|a| a.public_key.as_deref()),
            device_id: a.and_then(|a| a.device_id.as_deref()),
            name: a.map(|a| a.name.as_str()),
            address: self.addr.ip(),
        }
    }

    pub(crate) fn features(&self) -> Option<Features> {
        self.advertised.as_ref()?.features
    }

    pub(crate) fn check_access(&self) -> Result<()> {
        let (kind, who) = match &self.advertised {
            Some(a) if a.home_only => (ErrorKind::HomeMembersOnly, "members of its Apple Home"),
            Some(a) if a.owner_only => (ErrorKind::OwnerOnly, "its own user"),
            _ => return Ok(()),
        };
        let message = format!("{} accepts only {who}", self.label());
        Err(Error::new(kind, message))
    }
}
