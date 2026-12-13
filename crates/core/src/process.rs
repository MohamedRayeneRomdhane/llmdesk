use std::path::Path;
use std::process::{Command, Stdio};

use crate::paths;

/// A command that runs without a window and without input, for asking a tool something.
pub fn quiet(program: &Path) -> Command {
    let mut command = if paths::is_script(program) {
        let mut command = Command::new("cmd.exe");
        command.arg("/d").arg("/c").arg(program);
        command
    } else {
        Command::new(program)
    };
    command.stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Whether a process is running. `started` is its creation time as a Windows FILETIME, which tells
/// the original process apart from a later one that got the same id.
#[cfg(windows)]
pub fn is_running(pid: u32, started: Option<u64>) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    // SAFETY: the handle is checked before use and closed once; out pointers are valid locals.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code = 0;
        let alive = GetExitCodeProcess(handle, &mut code) != 0 && code == STILL_ACTIVE as u32;
        let [mut created, mut exited, mut kernel, mut user]: [FILETIME; 4] = std::mem::zeroed();
        let timed = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) != 0;
        CloseHandle(handle);
        let created = u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime);
        alive && started.is_none_or(|expected| timed && created == expected)
    }
}

#[cfg(not(windows))]
pub fn is_running(_pid: u32, _started: Option<u64>) -> bool {
    false
}
