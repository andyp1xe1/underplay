use std::net::SocketAddr;

use crate::airplay::discovery::Advertisement;
use crate::airplay::features::Features;
use crate::airplay::pairings::Lookup;
use crate::error::{Error, ErrorKind, Result};

#[derive(Debug, Clone)]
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
        let label = self.label();
        let message = match &self.advertised {
            Some(a) if a.home_only => format!(
                "{label} accepts only members of its Apple Home; in the Home app, under Home \
                 Settings > Speakers & TV, set Allow Speaker & TV Access to \"Anyone On the \
                 Same Network\""
            ),
            Some(a) if a.owner_only => format!(
                "{label} accepts only its own user; on that Mac, under System Settings > \
                 General > AirDrop & Handoff, set Allow AirPlay for to \"Anyone on the same \
                 network\""
            ),
            _ => return Ok(()),
        };
        Err(Error::new(ErrorKind::NotAllowed, message))
    }
}
