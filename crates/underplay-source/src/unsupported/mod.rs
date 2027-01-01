#[cfg(feature = "screen")]
pub(crate) mod screen;
#[cfg(feature = "speaker")]
pub(crate) mod speaker;

pub(crate) fn supported() -> Vec<crate::Virtual> {
    Vec::new()
}
