// Interface of the Synchronous Audio Router driver: `SynchronousAudioRouter/sar.h` and
// `driver/docs/behavior.md`, sections 5, 6 and 9 (MIT).
//
// This process is the clock of its speakers: a stream advances when `position` is written.

use std::ffi::c_void;
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::{Owned, GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS,
};
use windows::Win32::Foundation::{
    ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateWaitableTimerExW, SetEvent, SetWaitableTimer, WaitForMultipleObjects,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS,
};
use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};

use super::ring::{Registers, FRAMES};
use crate::speaker::{Pcm, Speaker, SAMPLE_RATE};
use crate::{Error, Result};

const DRIVER: GUID = GUID::from_u128(0xc16e8d6c_c4cc_4c76_b11c_79b8414ea968);
const SET_BUFFER_LAYOUT: u32 = 0x22_C007;
const CREATE_ENDPOINT: u32 = 0x22_C00B;
const WAIT_FOR_EVENTS: u32 = 0x22_C00C;
const PLAYBACK: u32 = 2;
const MAX_NAME: usize = 63;

const PERIOD: Duration = Duration::from_millis(10);
// The Windows audio engine requires a buffer of two periods and refills one when it is read.
// Periods read in quick succession return old sound.
const MIN_PERIODS_IN_BUFFER: u32 = 2;
const MAX_BEHIND: Duration = Duration::from_millis(5);

const AREA: u32 = 1 << 20;
const SAMPLE_BYTES: u32 = 2;
const CHANNELS: u32 = 2;

pub(crate) struct OpenSpeaker {
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl OpenSpeaker {
    #[allow(clippy::disallowed_methods)]
    pub(crate) fn new(speaker: Speaker<'_>, output: Sender<Pcm>) -> Result<OpenSpeaker> {
        let Speaker::Virtual(name) = speaker else {
            let message = "existing speakers are not implemented on Windows";
            return Err(Error::Unavailable(message.into()));
        };
        let stop = Arc::new(Event::new().map_err(failed)?);
        let (ready, started) = mpsc::channel();
        let (name, stopped) = (name.to_owned(), stop.clone());
        let run = move || match Endpoint::new(&name) {
            Ok(endpoint) => {
                let _ = ready.send(Ok(()));
                if let Err(e) = endpoint.run(&output, &stopped) {
                    warn!("virtual speaker: {e}");
                }
            }
            Err(e) => drop(ready.send(Err(e))),
        };
        let thread = std::thread::Builder::new()
            .name("cordless-speaker".into())
            .spawn(run)
            .map_err(|e| Error::Failed(format!("cannot start a thread: {e}")))?;
        let open = OpenSpeaker {
            stop,
            thread: Some(thread),
        };
        let ended = |_| Err(Error::Failed("the speaker thread ended".into()));
        started.recv().unwrap_or_else(ended)?;
        Ok(open)
    }
}

impl Drop for OpenSpeaker {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn failed(e: windows::core::Error) -> Error {
    Error::Failed(e.to_string())
}

struct Event(Owned<HANDLE>);

unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    fn new() -> windows::core::Result<Event> {
        unsafe { Ok(Event(Owned::new(CreateEventW(None, true, false, None)?))) }
    }

    fn set(&self) {
        let _ = unsafe { SetEvent(*self.0) };
    }
}

fn open_driver() -> Result<Owned<HANDLE>> {
    let missing = || Error::Unavailable("Synchronous Audio Router is not installed".into());
    let (mut length, present) = (0, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
    unsafe {
        let none = PCWSTR::null();
        if CM_Get_Device_Interface_List_SizeW(&mut length, &DRIVER, none, present) != CR_SUCCESS {
            return Err(missing());
        }
        let mut path = vec![0; length as usize];
        let result = CM_Get_Device_Interface_ListW(&DRIVER, none, &mut path, present);
        if result != CR_SUCCESS || path.first().is_none_or(|&c| c == 0) {
            return Err(missing());
        }
        let access = (GENERIC_READ | GENERIC_WRITE).0;
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        let path = PCWSTR(path.as_ptr());
        let handle = CreateFileW(
            path,
            access,
            share,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            None,
        );
        handle
            .map(|handle| Owned::new(handle))
            .map_err(|e| Error::Unavailable(format!("Synchronous Audio Router: {e}")))
    }
}

fn request(driver: HANDLE, code: u32, input: &[u8], output: &mut [u8]) -> Result<()> {
    unsafe {
        let done = Event::new().map_err(failed)?;
        let mut state = OVERLAPPED {
            hEvent: *done.0,
            ..OVERLAPPED::default()
        };
        let started = DeviceIoControl(
            driver,
            code,
            Some(input.as_ptr().cast()),
            input.len() as u32,
            Some(output.as_mut_ptr().cast()),
            output.len() as u32,
            None,
            Some(&mut state),
        );
        match started {
            Err(e) if e.code() != ERROR_IO_PENDING.to_hresult() => Err(failed(e)),
            _ => GetOverlappedResult(driver, &state, &mut 0, true).map_err(failed),
        }
    }
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn text(value: &str) -> Vec<u8> {
    let mut units: Vec<u16> = value.encode_utf16().take(MAX_NAME).collect();
    units.resize(MAX_NAME + 1, 0);
    units.iter().flat_map(|u| u.to_le_bytes()).collect()
}

struct Section {
    start: *const u8,
    registers: *mut u32,
    area: usize,
}

impl Section {
    fn new(driver: HANDLE) -> Result<Section> {
        let period = FRAMES as u32 * SAMPLE_BYTES;
        let layout = [
            AREA,
            period,
            SAMPLE_RATE,
            SAMPLE_BYTES,
            MIN_PERIODS_IN_BUFFER,
        ];
        let mut answer = [0; 16];
        request(driver, SET_BUFFER_LAYOUT, &words(&layout), &mut answer)?;
        let [a, b, c, d, e, f, g, h, .., i, j, k, l] = answer;
        let start = u64::from_le_bytes([a, b, c, d, e, f, g, h]) as *mut u8;
        let area = u32::from_le_bytes([i, j, k, l]) as usize;
        Ok(Section {
            start,
            registers: unsafe { start.add(area) }.cast(),
            area,
        })
    }

    fn registers(&self) -> Registers {
        let read = |index: usize| unsafe { self.registers.add(index).read_volatile() };
        Registers {
            generation: read(0),
            position: read(1) as usize,
            offset: read(3) as usize,
            size: read(4) as usize,
            notifications: read(5),
            channels: read(6) as usize,
        }
    }

    fn set_position(&self, position: usize) {
        unsafe { self.registers.add(1).write_volatile(position as u32) };
    }

    fn sample(&self, at: usize) -> i16 {
        assert!(at + 2 <= self.area);
        unsafe { self.start.add(at).cast::<i16>().read_volatile() }
    }
}

struct Endpoint {
    clients: ClientEvents,
    section: Section,
    _driver: Owned<HANDLE>,
}

impl Endpoint {
    fn new(name: &str) -> Result<Endpoint> {
        let driver = open_driver()?;
        let section = Section::new(*driver)?;
        let mut endpoint = words(&[PLAYBACK, 0, CHANNELS]);
        endpoint.extend(text(&format!("cordless {name}")));
        endpoint.extend(text(name));
        request(*driver, CREATE_ENDPOINT, &endpoint, &mut [])?;
        Ok(Endpoint {
            clients: ClientEvents::new(*driver).map_err(failed)?,
            section,
            _driver: driver,
        })
    }

    #[allow(clippy::disallowed_methods)]
    fn run(mut self, output: &Sender<Pcm>, stop: &Event) -> windows::core::Result<()> {
        let timer = unsafe {
            let flags = CREATE_WAITABLE_TIMER_HIGH_RESOLUTION;
            let access = TIMER_ALL_ACCESS.0;
            Owned::new(CreateWaitableTimerExW(None, PCWSTR::null(), flags, access)?)
        };
        let mut next = Instant::now();
        loop {
            let left = next.saturating_duration_since(Instant::now());
            let due = -(left.as_nanos() as i64 / 100);
            let wake = unsafe {
                SetWaitableTimer(*timer, &due, 0, None, None, false)?;
                WaitForMultipleObjects(&[*stop.0, *timer], false, INFINITE)
            };
            if wake == WAIT_OBJECT_0 {
                return Ok(());
            }
            let now = Instant::now();
            if now.saturating_duration_since(next) > MAX_BEHIND {
                next = now;
            }
            self.period(next, output)?;
            next += PERIOD;
        }
    }

    fn period(&mut self, time: Instant, output: &Sender<Pcm>) -> windows::core::Result<()> {
        self.clients.collect()?;
        let registers = self.section.registers();
        let Some(step) = registers.step(self.section.area) else {
            return Ok(());
        };
        let samples = step.samples.iter();
        let samples = samples.map(|pair| pair.map(|at| self.section.sample(at)));
        let samples = samples.collect();
        if self.section.registers().generation != registers.generation {
            return Ok(());
        }
        self.section.set_position(step.position);
        if step.notify {
            self.clients.notify();
        }
        let _ = output.send((samples, time));
        Ok(())
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ClientEvent {
    handle: u64,
    generation: u32,
    index: u32,
}

struct ClientEvents {
    driver: HANDLE,
    received: Box<[ClientEvent; 8]>,
    state: Box<OVERLAPPED>,
    is_waiting: bool,
    current: Option<Event>,
    _done: Event,
}

impl ClientEvents {
    fn new(driver: HANDLE) -> windows::core::Result<ClientEvents> {
        let done = Event::new()?;
        Ok(ClientEvents {
            driver,
            received: Box::default(),
            state: Box::new(OVERLAPPED {
                hEvent: *done.0,
                ..OVERLAPPED::default()
            }),
            is_waiting: false,
            current: None,
            _done: done,
        })
    }

    fn collect(&mut self) -> windows::core::Result<()> {
        loop {
            if !self.is_waiting {
                self.wait()?;
            }
            let mut bytes = 0;
            let result =
                unsafe { GetOverlappedResult(self.driver, &*self.state, &mut bytes, false) };
            if result.is_err() {
                return Ok(());
            }
            self.is_waiting = false;
            let count = bytes as usize / size_of::<ClientEvent>();
            for event in self.received.iter().take(count) {
                let handle = HANDLE(event.handle as *mut c_void);
                self.current = Some(Event(unsafe { Owned::new(handle) }));
            }
        }
    }

    fn wait(&mut self) -> windows::core::Result<()> {
        let started = unsafe {
            DeviceIoControl(
                self.driver,
                WAIT_FOR_EVENTS,
                None,
                0,
                Some(self.received.as_mut_ptr().cast()),
                size_of_val(&*self.received) as u32,
                None,
                Some(&mut *self.state),
            )
        };
        match started {
            Err(e) if e.code() != ERROR_IO_PENDING.to_hresult() => Err(e),
            _ => {
                self.is_waiting = true;
                Ok(())
            }
        }
    }

    fn notify(&self) {
        if let Some(event) = &self.current {
            event.set();
        }
    }
}

impl Drop for ClientEvents {
    fn drop(&mut self) {
        if self.is_waiting {
            unsafe {
                let _ = CancelIoEx(self.driver, Some(&*self.state));
                let _ = GetOverlappedResult(self.driver, &*self.state, &mut 0, true);
            }
        }
    }
}
