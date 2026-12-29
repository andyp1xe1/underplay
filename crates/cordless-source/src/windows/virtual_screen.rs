// Interface of the SudoVDA driver: `Common/Include/sudovda-ioctl.h` (MIT or CC0).
//
// The driver removes all of its screens if no process has sent `KEEP_ALIVE` for some seconds.

use std::time::Duration;

use tokio::time::{interval, sleep, timeout, Interval};
use windows::core::{Owned, BOOL, GUID};
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig, SetDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS, SDC_APPLY, SDC_TOPOLOGY_EXTEND,
};
use windows::Win32::Foundation::{HANDLE, LPARAM, LUID, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};

use super::driver::{open, request};
use crate::{Error, Result};

pub(super) const DRIVER: GUID = GUID::from_u128(0xe5bcc234_1e0c_418a_a0d4_ef8b7501414d);
const ADD: u32 = 0x22_2000;
const REMOVE: u32 = 0x22_2004;
const GET_TIMEOUT: u32 = 0x22_200C;
const KEEP_ALIVE: u32 = 0x22_2220;
const NAME_BYTES: usize = 14;
const NAME: &str = "Cordless";

const POLL: Duration = Duration::from_millis(20);
// Windows needs this long to use a new screen by itself. If it does not, the desktop is not
// extended.
const APPEARS_WITHIN: Duration = Duration::from_secs(1);
const EXTENDS_WITHIN: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq)]
struct Target {
    adapter: LUID,
    id: u32,
}

pub(super) struct VirtualScreen {
    driver: Owned<HANDLE>,
    id: [u8; 16],
    target: Target,
}

impl VirtualScreen {
    pub(super) fn add((width, height): (u32, u32), fps: u32) -> Result<VirtualScreen> {
        let driver = open(&DRIVER, "SudoVDA")?;
        let id = id(std::process::id());
        let mut screen = Vec::new();
        for number in [width, height, fps] {
            screen.extend(number.to_le_bytes());
        }
        screen.extend(id);
        for text in [NAME, NAME] {
            let mut text = text.as_bytes().to_vec();
            text.resize(NAME_BYTES, 0);
            screen.extend(text);
        }
        let mut answer = [0; 12];
        request(*driver, ADD, &screen, &mut answer)?;
        let [a, b, c, d, e, f, g, h, i, j, k, l] = answer;
        let target = Target {
            adapter: LUID {
                LowPart: u32::from_le_bytes([a, b, c, d]),
                HighPart: i32::from_le_bytes([e, f, g, h]),
            },
            id: u32::from_le_bytes([i, j, k, l]),
        };
        Ok(VirtualScreen { driver, id, target })
    }

    fn keep_alive(&self) {
        if let Err(e) = request(*self.driver, KEEP_ALIVE, &[], &mut []) {
            warn!("virtual screen: {e}");
        }
    }

    pub(super) async fn stay(&self) {
        let mut interval = self.keep_alive_interval();
        loop {
            interval.tick().await;
            self.keep_alive();
        }
    }

    fn keep_alive_interval(&self) -> Interval {
        let mut answer = [0; 8];
        let known = request(*self.driver, GET_TIMEOUT, &[], &mut answer).is_ok();
        let [a, b, c, d, ..] = answer;
        let seconds = u32::from_le_bytes([a, b, c, d]);
        let seconds = if known { seconds.clamp(1, 60) } else { 1 };
        interval(Duration::from_secs(seconds.into()) / 4)
    }

    pub(super) async fn monitor(&self) -> Result<HMONITOR> {
        if let Ok(monitor) = timeout(APPEARS_WITHIN, self.wait()).await {
            return Ok(monitor);
        }
        let result = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
        if result != 0 {
            warn!("cannot extend the desktop: error {result}");
        }
        let missing = |_| Error::Failed("Windows does not use the new screen".into());
        timeout(EXTENDS_WITHIN, self.wait()).await.map_err(missing)
    }

    async fn wait(&self) -> HMONITOR {
        loop {
            self.keep_alive();
            if let Some(monitor) = extended(self.target).and_then(|name| find(&name)) {
                return monitor;
            }
            sleep(POLL).await;
        }
    }
}

impl Drop for VirtualScreen {
    fn drop(&mut self) {
        if let Err(e) = request(*self.driver, REMOVE, &self.id, &mut []) {
            warn!("cannot remove the virtual screen: {e}");
        }
    }
}

fn id(process: u32) -> [u8; 16] {
    let mut id = *b"\0\0\0\0cordless-tv\0";
    id[..4].copy_from_slice(&process.to_le_bytes());
    id
}

fn active_paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    let (mut paths, mut modes) = (0, 0);
    unsafe {
        let _ = GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes);
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        let (path_data, mode_data) = (path.as_mut_ptr(), mode.as_mut_ptr());
        let result = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths,
            path_data,
            &mut modes,
            mode_data,
            None,
        );
        path.truncate(if result.is_ok() { paths as usize } else { 0 });
        path
    }
}

fn extended(target: Target) -> Option<[u16; 32]> {
    let paths = active_paths();
    let is_target = |p: &&DISPLAYCONFIG_PATH_INFO| {
        let (adapter, id) = (p.targetInfo.adapterId, p.targetInfo.id);
        Target { adapter, id } == target
    };
    let source = paths.iter().find(is_target)?.sourceInfo;
    let is_same = |p: &&DISPLAYCONFIG_PATH_INFO| {
        p.sourceInfo.adapterId == source.adapterId && p.sourceInfo.id == source.id
    };
    if paths.iter().filter(is_same).count() > 1 {
        return None;
    }
    let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
    name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
    name.header.size = size_of_val(&name) as u32;
    name.header.adapterId = source.adapterId;
    name.header.id = source.id;
    let result = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
    (result == 0).then_some(name.viewGdiDeviceName)
}

struct Search {
    name: [u16; 32],
    found: Option<HMONITOR>,
}

fn find(name: &[u16; 32]) -> Option<HMONITOR> {
    let mut search = Search {
        name: *name,
        found: None,
    };
    let state = LPARAM(&raw mut search as isize);
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(compare), state) };
    search.found
}

unsafe extern "system" fn compare(monitor: HMONITOR, _: HDC, _: *mut RECT, search: LPARAM) -> BOOL {
    let search = &mut *(search.0 as *mut Search);
    let mut about = MONITORINFOEXW::default();
    about.monitorInfo.cbSize = size_of_val(&about) as u32;
    let known = GetMonitorInfoW(monitor, (&raw mut about).cast()).as_bool();
    if known && about.szDevice == search.name {
        search.found = Some(monitor);
    }
    search.found.is_none().into()
}
