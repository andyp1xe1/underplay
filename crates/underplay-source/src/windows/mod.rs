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

pub(crate) fn supported() -> Vec<crate::Virtual> {
    let all: &[(crate::Virtual, windows::core::GUID)] = &[
        #[cfg(feature = "screen")]
        (crate::Virtual::Screen, virtual_screen::DRIVER),
        #[cfg(feature = "speaker")]
        (crate::Virtual::Speaker, virtual_speaker::DRIVER),
    ];
    let supported = all.iter().filter(|(_, id)| driver::path(id).is_some());
    supported.map(|(device, _)| *device).collect()
}
