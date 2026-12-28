#[cfg(feature = "speaker")]
mod ring;
#[cfg(feature = "screen")]
#[path = "../unsupported/screen.rs"]
pub(crate) mod screen;
#[cfg(feature = "speaker")]
#[allow(unsafe_code)]
pub(crate) mod speaker;
