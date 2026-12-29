// The application starts itself again as administrator with `INSTALL`. Its folder `drivers` contains
// `speaker.msi`, the installer of Synchronous Audio Router, and in `screen` the files of SudoVDA and
// `nefconc.exe`.
//
// SudoVDA is signed with a certificate of its author, which Windows must be told to trust.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use cordless::{missing_drivers, Driver};
use windows::core::{w, Error, Owned, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_CANCELLED;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    GetExitCodeProcess, WaitForSingleObject, CREATE_NO_WINDOW, INFINITE,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};

use super::{are_missing, Outcome};

const INSTALL: &str = "--install-drivers";
const HARDWARE: &str = r"root\sudomaker\sudovda";
const DISPLAY_CLASS: &str = "4D36E968-E325-11CE-BFC1-08002BE10318";
const START_CHECKS: u32 = 50;
const START_PAUSE: Duration = Duration::from_millis(200);

pub fn install() -> Outcome {
    match run_as_administrator() {
        Ok(0) => Outcome::Installed,
        Ok(_) => Outcome::Failed,
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Outcome::Declined,
        Err(e) => {
            eprintln!("{e}");
            Outcome::Failed
        }
    }
}

fn run_as_administrator() -> Result<u32> {
    let program = std::env::current_exe().map_err(Error::from)?;
    let program: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
    let arguments = HSTRING::from(INSTALL);
    let mut start = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        ..Default::default()
    };
    let mut code = 0;
    unsafe {
        ShellExecuteExW(&mut start)?;
        let process = Owned::new(start.hProcess);
        WaitForSingleObject(*process, INFINITE);
        GetExitCodeProcess(*process, &mut code)?;
    }
    Ok(code)
}

pub fn install_as_administrator() -> Option<i32> {
    if std::env::args().nth(1)? != INSTALL {
        return None;
    }
    let folder = std::env::current_exe().ok()?.parent()?.join("drivers");
    for driver in missing_drivers() {
        match driver {
            Driver::Screen => install_screen(&folder.join("screen")),
            Driver::Speaker => install_speaker(&folder.join("speaker.msi")),
            _ => {}
        }
    }
    Some(i32::from(!start()))
}

#[allow(clippy::disallowed_methods)]
fn start() -> bool {
    (0..START_CHECKS).any(|_| {
        let is_ready = !are_missing();
        if !is_ready {
            std::thread::sleep(START_PAUSE);
        }
        is_ready
    })
}

fn install_speaker(installer: &Path) {
    let options = ["/qn".as_ref(), "/norestart".as_ref()];
    let installer = ["/i".as_ref(), installer.as_os_str()];
    run(&system("msiexec.exe"), installer.into_iter().chain(options));
}

fn install_screen(folder: &Path) {
    let certificate = folder.join("sudovda.cer");
    for store in ["root", "TrustedPublisher"] {
        let options = ["-addstore", "-f", store].map(OsStr::new);
        let certificate = [certificate.as_os_str()];
        run(
            &system("certutil.exe"),
            options.into_iter().chain(certificate),
        );
    }
    let tool = folder.join("nefconc.exe");
    let device = ["--hardware-id", HARDWARE, "--class-guid", DISPLAY_CLASS];
    let remove = ["--remove-device-node"].into_iter().chain(device);
    run(&tool, remove.map(OsStr::new));
    let create = ["--create-device-node", "--class-name", "Display"];
    run(&tool, create.into_iter().chain(device).map(OsStr::new));
    let driver = folder.join("SudoVDA.inf");
    let install = ["--install-driver".as_ref(), "--inf-path".as_ref()];
    run(&tool, install.into_iter().chain([driver.as_os_str()]));
}

fn run<'a>(program: &Path, arguments: impl Iterator<Item = &'a OsStr>) {
    let mut command = Command::new(program);
    command.args(arguments).creation_flags(CREATE_NO_WINDOW.0);
    match command.status() {
        Ok(status) => eprintln!("{}: {status}", program.display()),
        Err(e) => eprintln!("{}: {e}", program.display()),
    }
}

fn system(program: &str) -> PathBuf {
    let mut folder = [0; 260];
    let length = unsafe { GetSystemDirectoryW(Some(&mut folder)) } as usize;
    let folder = String::from_utf16_lossy(folder.get(..length).unwrap_or_default());
    Path::new(&folder).join(program)
}
