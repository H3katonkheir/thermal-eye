//! Starts the sensor helper for the app, the scheduled task and the installer: in its own
//! folder, with the machine's own environment, and ending when this process does.

use std::path::Path;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, GetCurrentProcess, GetExitCodeProcess, INFINITE, PROCESS_INFORMATION,
    STARTUPINFOW, WaitForSingleObject,
};
use windows::core::{HSTRING, PWSTR, Result};

use crate::bridge::{Handle, helper_path};

/// Comes first on the command line. The rest is for the helper.
pub const FLAG: &str = "--helper";

/// Runs the helper if this copy of the app was started for that, and returns its exit code.
pub fn run() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    args.next().filter(|first| first == FLAG)?;
    let arguments: Vec<_> = args.map(|arg| arg.to_string_lossy().into_owned()).collect();

    // Without this, a helper that hangs stays behind when the scheduler stops the task. That
    // does no harm, so it is no reason to stop here. It is never let go, because that would
    // end this process as well.
    std::mem::forget(leash(unsafe { GetCurrentProcess() }));
    let code = helper_path().and_then(|helper| run_to_end(&helper, &arguments.join(" ")).ok());
    Some(code.map_or(1, |code| code as i32))
}

/// Ends the process, and what it starts from now on, once the handle that comes back is
/// closed. Windows does that if this process ends first.
pub fn leash(process: HANDLE) -> Result<Handle> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    unsafe {
        let job = Handle(CreateJobObjectW(None, None)?);
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )?;
        AssignProcessToJobObject(job.0, process)?;
        Ok(job)
    }
}

/// Runs a program in its own folder with the machine's own environment, and returns its
/// exit code.
fn run_to_end(program: &Path, arguments: &str) -> Result<u32> {
    let folder = HSTRING::from(program.parent().unwrap_or(program));
    let program = HSTRING::from(program);
    let mut command: Vec<u16> = format!("\"{program}\" {arguments}").encode_utf16().chain(Some(0)).collect();
    let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut started = PROCESS_INFORMATION::default();
    unsafe {
        let mut environment = std::ptr::null_mut();
        CreateEnvironmentBlock(&mut environment, None, false)?;
        let created = CreateProcessW(
            &program,
            Some(PWSTR(command.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_UNICODE_ENVIRONMENT,
            Some(environment),
            &folder,
            &startup,
            &mut started,
        );
        let _ = DestroyEnvironmentBlock(environment);
        created?;

        let (process, _thread) = (Handle(started.hProcess), Handle(started.hThread));
        WaitForSingleObject(process.0, INFINITE);
        let mut code = 0;
        GetExitCodeProcess(process.0, &mut code)?;
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    #[test]
    fn a_program_gets_the_machines_own_environment_and_its_exit_code_comes_back() {
        let cmd = Path::new(&std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        assert_eq!(run_to_end(&cmd, "/c exit 7").unwrap(), 7);
        assert_eq!(run_to_end(&cmd, "/c if not defined SystemRoot exit 1").unwrap(), 0);
        // Cargo sets this one for its tests.
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        assert_eq!(run_to_end(&cmd, "/c if defined CARGO_MANIFEST_DIR exit 1").unwrap(), 0);
        assert!(run_to_end(&cmd.with_file_name("missing.exe"), "").is_err());
    }

    #[test]
    fn a_process_on_a_leash_ends_when_let_go() {
        // Waits for a key that never comes.
        let mut stuck = Command::new("cmd").args(["/c", "pause"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let leash = leash(HANDLE(stuck.as_raw_handle())).unwrap();
        let mut has_ended = |within: Duration| {
            let start = Instant::now();
            while start.elapsed() < within {
                if stuck.try_wait().unwrap().is_some() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        assert!(!has_ended(Duration::from_millis(300)));
        drop(leash);
        assert!(has_ended(Duration::from_secs(10)));
    }
}
