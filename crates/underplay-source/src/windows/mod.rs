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

pub(crate) fn missing_drivers() -> Vec<crate::Driver> {
    let all = [
        #[cfg(feature = "screen")]
        (crate::Driver::Screen, virtual_screen::DRIVER),
        #[cfg(feature = "speaker")]
        (crate::Driver::Speaker, virtual_speaker::DRIVER),
    ];
    let missing = all.into_iter().filter(|(_, id)| driver::path(id).is_none());
    missing.map(|(driver, _)| driver).collect()
}
