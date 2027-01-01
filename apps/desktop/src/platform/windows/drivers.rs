// The application starts itself again as administrator with `INSTALL`, and its uninstaller starts it
// with `REMOVE`. Its folder `drivers` contains
// `speaker.msi`, the installer of Synchronous Audio Router, and in `screen` the files of SudoVDA and
// `nefconc.exe`.
//
// SudoVDA is signed with a certificate of its author, which Windows must be told to trust.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

use underplay::{supported, Capability};
use windows::core::{w, Error, Owned, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_CANCELLED;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    GetExitCodeProcess, WaitForSingleObject, CREATE_NO_WINDOW, INFINITE,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};

use crate::platform::Outcome;

const ALL: [Capability; 2] = [Capability::VirtualScreen, Capability::VirtualSpeaker];
const INSTALL: &str = "--install-drivers";
const REMOVE: &str = "--remove-drivers";
const DEVICE: [&str; 4] = [
    "--hardware-id",
    r"root\sudomaker\sudovda",
    "--class-guid",
    "4D36E968-E325-11CE-BFC1-08002BE10318",
];
// SHA-1 of `sudovda.cer`.
const CERTIFICATE: &str = "3c918fc73525ad8b1521b6db26b71f694277cc49";
const STORES: [&str; 2] = ["root", "TrustedPublisher"];
const START_CHECKS: u32 = 50;
const START_PAUSE: Duration = Duration::from_millis(200);

pub fn install() -> Outcome {
    match run_as_administrator() {
        Ok(0) => Outcome::Installed,
        Ok(_) => Outcome::Failed,
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Outcome::Declined,
        Err(e) => {
            log::warn!("{e}");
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

pub fn act_as_administrator() -> Option<ExitCode> {
    let act = match std::env::args().nth(1)?.as_str() {
        INSTALL => install_missing,
        REMOVE => remove,
        _ => return None,
    };
    let folder = std::env::current_exe().ok()?.parent()?.join("drivers");
    Some(ExitCode::from(u8::from(!act(&folder))))
}

fn install_missing(folder: &Path) -> bool {
    let Ok(supported) = supported() else {
        return false;
    };
    if !supported.contains(&Capability::VirtualScreen) {
        install_screen(&folder.join("screen"));
    }
    if !supported.contains(&Capability::VirtualSpeaker) {
        install_speaker(&folder.join("speaker.msi"));
    }
    start()
}

fn remove(folder: &Path) -> bool {
    remove_speaker(&folder.join("speaker.msi"));
    remove_screen(&folder.join("screen"));
    supported().is_ok_and(|supported| ALL.iter().all(|device| !supported.contains(device)))
}

#[allow(clippy::disallowed_methods)]
fn start() -> bool {
    (0..START_CHECKS).any(|_| {
        let is_ready =
            supported().is_ok_and(|supported| ALL.iter().all(|device| supported.contains(device)));
        if !is_ready {
            std::thread::sleep(START_PAUSE);
        }
        is_ready
    })
}

fn install_speaker(installer: &Path) {
    run_installer("/i", installer);
}

fn remove_speaker(installer: &Path) {
    run_installer("/x", installer);
}

fn run_installer(action: &str, installer: &Path) {
    let options = ["/qn", "/norestart"].map(OsStr::new);
    let action = [action.as_ref(), installer.as_os_str()];
    run(&system("msiexec.exe"), action.into_iter().chain(options));
}

fn install_screen(folder: &Path) {
    let certificate = folder.join("sudovda.cer");
    for store in STORES {
        let options = ["-addstore", "-f", store].map(OsStr::new);
        let certificate = [certificate.as_os_str()];
        run(
            &system("certutil.exe"),
            options.into_iter().chain(certificate),
        );
    }
    let tool = folder.join("nefconc.exe");
    remove_device(&tool);
    let create = ["--create-device-node", "--class-name", "Display"];
    run(&tool, create.into_iter().chain(DEVICE).map(OsStr::new));
    run_driver_file(&tool, "--install-driver", folder);
}

fn remove_screen(folder: &Path) {
    let tool = folder.join("nefconc.exe");
    remove_device(&tool);
    run_driver_file(&tool, "--uninstall-driver", folder);
    for store in STORES {
        let options = ["-delstore", store, CERTIFICATE].map(OsStr::new);
        run(&system("certutil.exe"), options.into_iter());
    }
}

fn remove_device(tool: &Path) {
    let remove = ["--remove-device-node"].into_iter().chain(DEVICE);
    run(tool, remove.map(OsStr::new));
}

fn run_driver_file(tool: &Path, action: &str, folder: &Path) {
    let file = folder.join("SudoVDA.inf");
    let action = [action.as_ref(), "--inf-path".as_ref(), file.as_os_str()];
    run(tool, action.into_iter());
}

fn run<'a>(program: &Path, arguments: impl Iterator<Item = &'a OsStr>) {
    let mut command = Command::new(program);
    command.args(arguments).creation_flags(CREATE_NO_WINDOW.0);
    let program = program.file_name().unwrap_or_default().to_string_lossy();
    match command.status() {
        Ok(status) => log::info!("{program}: {status}"),
        Err(e) => log::warn!("{program}: {e}"),
    }
}

fn system(program: &str) -> PathBuf {
    let mut folder = [0; 260];
    let length = unsafe { GetSystemDirectoryW(Some(&mut folder)) } as usize;
    let folder = String::from_utf16_lossy(folder.get(..length).unwrap_or_default());
    Path::new(&folder).join(program)
}
