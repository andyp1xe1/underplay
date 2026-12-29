#[cfg(feature = "screen")]
#[allow(unsafe_code)]
mod choice;
#[allow(unsafe_code)]
mod driver;
#[cfg(feature = "speaker")]
mod ring;
#[cfg(feature = "screen")]
#[allow(unsafe_code)]
pub(crate) mod screen;
#[cfg(feature = "speaker")]
#[allow(unsafe_code)]
pub(crate) mod speaker;
#[cfg(feature = "screen")]
#[allow(unsafe_code)]
mod virtual_screen;
