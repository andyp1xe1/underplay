#[cfg(feature = "screen")]
mod lent;
#[cfg(feature = "screen")]
pub(crate) mod screen;
#[cfg(feature = "speaker")]
pub(crate) mod speaker;

pub(crate) fn supported() -> crate::Result<Vec<crate::Capability>> {
    let all: &[(crate::Capability, bool)] = &[
        #[cfg(feature = "screen")]
        (
            crate::Capability::VirtualScreen,
            screen::is_virtual_supported()?,
        ),
        #[cfg(feature = "speaker")]
        (crate::Capability::VirtualSpeaker, speaker::is_supported()),
    ];
    let supported = all.iter().filter(|(_, is_supported)| *is_supported);
    Ok(supported.map(|(capability, _)| *capability).collect())
}
