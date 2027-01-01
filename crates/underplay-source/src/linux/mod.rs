#[cfg(feature = "screen")]
mod lent;
#[cfg(feature = "screen")]
pub(crate) mod screen;
#[cfg(feature = "speaker")]
pub(crate) mod speaker;

pub(crate) fn supported() -> Vec<crate::Virtual> {
    let all: &[(crate::Virtual, bool)] = &[
        #[cfg(feature = "screen")]
        (crate::Virtual::Screen, screen::is_virtual_supported()),
        #[cfg(feature = "speaker")]
        (crate::Virtual::Speaker, speaker::is_supported()),
    ];
    let supported = all.iter().filter(|(_, is_supported)| *is_supported);
    supported.map(|(device, _)| *device).collect()
}
