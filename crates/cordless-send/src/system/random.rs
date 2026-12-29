use ring::rand::SecureRandom as _;

use super::crypto::{Error, Result};

pub(crate) trait Random {
    fn fill(&mut self, out: &mut [u8]) -> Result<()>;
}

impl dyn Random + '_ {
    pub(crate) fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut out = [0; N];
        self.fill(&mut out)?;
        Ok(out)
    }
}

pub(crate) struct SystemRandom;

impl Random for SystemRandom {
    #[allow(clippy::disallowed_methods)]
    fn fill(&mut self, out: &mut [u8]) -> Result<()> {
        ring::rand::SystemRandom::new()
            .fill(out)
            .map_err(|_| Error("system random number generator failed"))
    }
}

#[cfg(any(test, feature = "fake"))]
pub(crate) struct Seeded(pub(crate) u64);

#[cfg(any(test, feature = "fake"))]
impl Random for Seeded {
    fn fill(&mut self, out: &mut [u8]) -> Result<()> {
        for chunk in out.chunks_mut(64) {
            self.0 += 1;
            let hash = super::crypto::sha512(&[&self.0.to_le_bytes()]);
            chunk.copy_from_slice(&hash[..chunk.len()]);
        }
        Ok(())
    }
}
