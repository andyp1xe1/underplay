// Qt knows the colours of applications, but not whether the taskbar is dark, which is a separate
// setting. Menus are dark only in applications that allow it with a function of `uxtheme.dll` that is
// exported without a name.

use windows::core::{w, Owned, Result, PCSTR, PCWSTR};
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Registry::{
    RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_NOTIFY,
    KEY_READ, REG_NOTIFY_CHANGE_LAST_SET, RRF_RT_REG_DWORD,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};

use super::app::Look;

const COLOURS: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
const IS_BAR_LIGHT: PCWSTR = w!("SystemUsesLightTheme");

/// `SetPreferredAppMode`, since Windows 10 1903.
const SET_MENU_COLOURS: usize = 135;
const LIKE_APPLICATIONS: i32 = 1;

pub fn prepare() {
    unsafe {
        let library = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32);
        let set = library
            .ok()
            .and_then(|library| GetProcAddress(library, PCSTR(SET_MENU_COLOURS as *const u8)));
        if let Some(set) = set {
            let set: extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            set(LIKE_APPLICATIONS);
        }
    }
}

#[allow(clippy::disallowed_methods)]
pub fn watch(changed: impl FnMut(Look) + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(e) = follow(changed) {
            eprintln!("{e}");
        }
    });
}

fn follow(mut changed: impl FnMut(Look)) -> Result<()> {
    let mut colours = HKEY::default();
    unsafe {
        let access = KEY_READ | KEY_NOTIFY;
        RegOpenKeyExW(HKEY_CURRENT_USER, COLOURS, None, access, &mut colours).ok()?;
        let colours = Owned::new(colours);
        let event = Owned::new(CreateEventW(None, false, false, None)?);
        loop {
            let what = REG_NOTIFY_CHANGE_LAST_SET;
            RegNotifyChangeKeyValue(*colours, false, what, Some(*event), true).ok()?;
            changed(Look {
                is_dark: None,
                is_bar_dark: is_bar_dark(*colours),
                accent: None,
            });
            if WaitForSingleObject(*event, INFINITE) != WAIT_OBJECT_0 {
                return Err(windows::core::Error::from_thread());
            }
        }
    }
}

fn is_bar_dark(colours: HKEY) -> Option<bool> {
    let mut is_light = 0u32;
    let mut size = size_of::<u32>() as u32;
    let value = Some((&raw mut is_light).cast());
    let kind = RRF_RT_REG_DWORD;
    let read = unsafe {
        RegGetValueW(
            colours,
            None,
            IS_BAR_LIGHT,
            kind,
            None,
            value,
            Some(&mut size),
        )
    };
    read.is_ok().then_some(is_light == 0)
}
