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
