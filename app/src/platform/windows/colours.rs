// The taskbar and applications have separate settings for dark and light. Menus are dark only in
// applications that allow it with a function of `uxtheme.dll` that is exported without a name.

use windows::core::{w, Error, Owned, Result, PCSTR, PCWSTR};
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Registry::{
    RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_NOTIFY,
    KEY_READ, REG_NOTIFY_CHANGE_LAST_SET, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};

use crate::platform::Look;

const THEME: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
const ARE_APPS_LIGHT: PCWSTR = w!("AppsUseLightTheme");
const IS_BAR_LIGHT: PCWSTR = w!("SystemUsesLightTheme");
const ACCENT: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent");
/// Eight colours from light to dark, each with red, green, blue and an unused byte.
const PALETTE: PCWSTR = w!("AccentPalette");
const ON_DARK: usize = 1;
const ON_LIGHT: usize = 4;

/// `SetPreferredAppMode`, since Windows 10 1903.
const SET_MENU_COLOURS: usize = 135;
const LIKE_APPLICATIONS: i32 = 1;

pub fn allow_dark_menus() {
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

pub fn look() -> Look {
    let is_dark = |setting| number(THEME, setting) == Some(0);
    let are_apps_dark = is_dark(ARE_APPS_LIGHT);
    let shade = if are_apps_dark { ON_DARK } else { ON_LIGHT };
    let accent = palette().map(|colours| colours[shade]);
    Look {
        is_dark: are_apps_dark,
        is_bar_dark: is_dark(IS_BAR_LIGHT),
        accent: accent.map(|[red, green, blue, _]| format!("#{red:02x}{green:02x}{blue:02x}")),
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
    unsafe {
        let keys = [open(THEME)?, open(ACCENT)?];
        let event = Owned::new(CreateEventW(None, false, false, None)?);
        loop {
            for key in &keys {
                let what = REG_NOTIFY_CHANGE_LAST_SET;
                RegNotifyChangeKeyValue(**key, false, what, Some(*event), true).ok()?;
            }
            changed(look());
            if WaitForSingleObject(*event, INFINITE) != WAIT_OBJECT_0 {
                return Err(Error::from_thread());
            }
        }
    }
}

fn open(path: PCWSTR) -> Result<Owned<HKEY>> {
    let mut key = HKEY::default();
    unsafe {
        let access = KEY_READ | KEY_NOTIFY;
        RegOpenKeyExW(HKEY_CURRENT_USER, path, None, access, &mut key).ok()?;
        Ok(Owned::new(key))
    }
}

fn number(path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = size_of_val(&value) as u32;
    let (user, kind) = (HKEY_CURRENT_USER, RRF_RT_REG_DWORD);
    let to = Some((&raw mut value).cast());
    let read = unsafe { RegGetValueW(user, path, name, kind, None, to, Some(&mut size)) };
    read.is_ok().then_some(value)
}

fn palette() -> Option<[[u8; 4]; 8]> {
    let mut value = [[0; 4]; 8];
    let mut size = size_of_val(&value) as u32;
    let (user, kind) = (HKEY_CURRENT_USER, RRF_RT_REG_BINARY);
    let to = Some((&raw mut value).cast());
    let read = unsafe { RegGetValueW(user, ACCENT, PALETTE, kind, None, to, Some(&mut size)) };
    (read.is_ok() && size as usize == size_of_val(&value)).then_some(value)
}
