#[cfg(feature = "screen")]
#[allow(unsafe_code)]
mod choice;
#[cfg(any(feature = "screen", feature = "speaker"))]
#[allow(unsafe_code)]
mod driver;
#[cfg(feature = "speaker")]
#[allow(unsafe_code)]
mod existing_speaker;
#[cfg(feature = "speaker")]
mod ring;
#[cfg(feature = "screen")]
#[allow(unsafe_code)]
pub(crate) mod screen;
#[cfg(feature = "speaker")]
pub(crate) mod speaker;
#[cfg(feature = "screen")]
#[allow(unsafe_code)]
mod virtual_screen;
#[cfg(feature = "speaker")]
#[allow(unsafe_code)]
mod virtual_speaker;

pub(crate) fn supported() -> crate::Result<Vec<crate::Capability>> {
    let all: &[(crate::Capability, bool)] = &[
        #[cfg(feature = "screen")]
        (
            crate::Capability::VirtualScreen,
            driver::path(&virtual_screen::DRIVER).is_some(),
        ),
        #[cfg(feature = "screen")]
        (crate::Capability::LivePointer, true),
        #[cfg(feature = "speaker")]
        (
            crate::Capability::VirtualSpeaker,
            driver::path(&virtual_speaker::DRIVER).is_some(),
        ),
    ];
    let supported = all.iter().filter(|(_, is_supported)| *is_supported);
    Ok(supported.map(|(capability, _)| *capability).collect())
}
