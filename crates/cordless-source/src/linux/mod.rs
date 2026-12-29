#[cfg(feature = "screen")]
mod lent;
#[cfg(feature = "screen")]
pub(crate) mod screen;
#[cfg(feature = "speaker")]
pub(crate) mod speaker;

pub(crate) fn missing_drivers() -> Vec<crate::Driver> {
    Vec::new()
}
