#[cfg(feature = "screen")]
pub(crate) mod screen;
#[cfg(feature = "speaker")]
pub(crate) mod speaker;

pub(crate) fn supported() -> crate::Result<Vec<crate::Capability>> {
    Ok(Vec::new())
}
