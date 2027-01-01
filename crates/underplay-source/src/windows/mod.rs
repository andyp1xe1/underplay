#[cfg(feature = "screen")]
#[allow(unsafe_code)]
mod choice;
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
    let drivers: &[(crate::Capability, windows::core::GUID)] = &[
        #[cfg(feature = "screen")]
        (crate::Capability::VirtualScreen, virtual_screen::DRIVER),
        #[cfg(feature = "speaker")]
        (crate::Capability::VirtualSpeaker, virtual_speaker::DRIVER),
    ];
    let installed = drivers.iter().filter(|(_, id)| driver::path(id).is_some());
    let installed = installed.map(|(capability, _)| *capability);
    let pointer = cfg!(feature = "screen").then_some(crate::Capability::LivePointer);
    Ok(installed.chain(pointer).collect())
}
