//! Runs the sensor helper and feeds its stream into the [`Monitor`].
//!
//! The UI stays an ordinary process. Only the helper is elevated, it is started
//! through the normal UAC prompt, and data flows one way: helper to UI, over a
//! pipe the UI owns. Closing the UI breaks the pipe, which ends the helper.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_PIPE_CONNECTED, HANDLE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_INBOUND, ReadFile,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{Error, PCWSTR, w};

use crate::autostart;
use crate::driver;
use crate::logfile;
use crate::model::{Link, Monitor};
use crate::update;
use crate::window;

const HELPER: &str = "thermal-eye-sensors.exe";
const CONNECT_TIMEOUT_MS: u32 = 30_000;
/// The task needs no one to answer a prompt, so silence means it is not working.
const TASK_CONNECT_TIMEOUT_MS: u32 = 10_000;
const DRIVER_CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// The helper sends a line every second, so a longer gap means it is stuck.
const SILENCE_LIMIT: Duration = Duration::from_secs(15);
/// After a failure, start a fresh helper on its own a few times, so a crash does
/// not leave the widget dark until someone clicks Reconnect.
const RESTART_DELAY: Duration = Duration::from_secs(5);
const MAX_RESTARTS: u32 = 3;
/// A helper that ran this long before failing was working, so its restart count
/// resets and the next failure is treated as the first again.
const STEADY: Duration = Duration::from_secs(600);

#[derive(Clone, Copy)]
pub enum Command {
    /// Start, or restart, the helper with full hardware access.
    Connect,
    /// Turn "Start with Windows" on or off.
    SetAutostart(bool),
    /// Show where to get the driver.
    OpenDriverPage,
    /// Show what changed in the running version.
    OpenReleaseNotes,
    CheckForUpdate,
    InstallUpdate,
    SetAutomaticUpdates(bool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Launch {
    /// Through the scheduled task: elevated, with no prompt.
    Task,
    /// Through the UAC prompt.
    Elevated,
    /// As an ordinary process. GPU and usage figures still work.
    Plain,
}

enum Ended {
    /// The user declined the UAC prompt.
    Declined,
    /// The user asked for a fresh connection.
    Restart,
    /// The scheduled task did not produce a helper.
    TaskFailed,
    Failed(String),
}

struct Shared {
    monitor: Arc<Mutex<Monitor>>,
    ctx: egui::Context,
    updates: Sender<update::Request>,
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut Monitor)) {
        change(&mut self.monitor.lock().unwrap());
        self.ctx.request_repaint();
    }

    /// Carries out a request that does not affect the helper connection.
    fn handle(&self, command: Command) {
        match command {
            Command::Connect => {}
            Command::OpenDriverPage => window::open_url(driver::DOWNLOAD_PAGE),
            Command::OpenReleaseNotes => window::open_url(&update::release_notes_url()),
            Command::CheckForUpdate => drop(self.updates.send(update::Request::Check)),
            Command::InstallUpdate => drop(self.updates.send(update::Request::Install)),
            Command::SetAutomaticUpdates(on) => drop(self.updates.send(update::Request::SetAutomatic(on))),
            Command::SetAutostart(enable) => {
                if autostart::set(enable) {
                    self.update(|monitor| monitor.autostart = enable);
                }
            }
        }
    }
}

/// Blocks until the user asks to connect, carrying out any other commands
/// meanwhile. Returns `false` if the command channel has closed (app quitting).
fn wait_for_connect(shared: &Shared, inbox: &Receiver<Command>) -> bool {
    loop {
        match inbox.recv() {
            Ok(Command::Connect) => return true,
            Ok(command) => shared.handle(command),
            Err(_) => return false,
        }
    }
}

/// Starts the background thread that keeps the helper running.
pub fn start(monitor: Arc<Mutex<Monitor>>, ctx: egui::Context, elevate: bool, check_updates: bool) -> Sender<Command> {
    let (commands, inbox) = channel();
    let updates = update::start(monitor.clone(), ctx.clone(), check_updates);
    let shared = Shared { monitor, ctx, updates };
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let enabled = autostart::is_enabled();
        shared.update(|monitor| monitor.autostart = enabled);

        let mut elevate = elevate;
        let mut try_task = true;
        let mut restarts = 0;
        // True while the current launch is an automatic retry the user did not ask
        // for, so recovery can refuse to raise a prompt in that case.
        let mut auto_retry = false;
        loop {
            let missing = !driver::is_installed();
            shared.update(|monitor| monitor.driver_missing = missing);
            if missing {
                logfile::write("PawnIO driver is not installed");
            }

            let task_ready = || helper_path().is_some_and(|helper| autostart::task_ready(&helper));
            let launch = match (elevate, try_task) {
                (false, _) => Launch::Plain,
                (true, true) if task_ready() => Launch::Task,
                (true, _) => Launch::Elevated,
            };
            // An automatic retry must never raise a prompt the user did not ask for:
            // if recovery now needs one (the scheduled task is gone or failed), wait
            // for the user rather than silently opening a UAC dialog.
            if launch == Launch::Elevated && auto_retry {
                shared.update(|monitor| monitor.link = Link::Lost("The sensor helper needs you to reconnect".into()));
                logfile::write("Automatic recovery would need a prompt; waiting for the user to reconnect");
                if !wait_for_connect(&shared, &inbox) {
                    return;
                }
                (elevate, try_task, restarts, auto_retry) = (true, true, 0, false);
                continue;
            }
            let link = if launch == Launch::Elevated { Link::AwaitingConsent } else { Link::Starting };
            let description = match launch {
                Launch::Task => "scheduled task",
                Launch::Elevated => "UAC prompt",
                Launch::Plain => "without elevation",
            };
            logfile::write(format!("Starting sensor helper: {description}"));
            shared.update(|monitor| {
                monitor.link = link;
                monitor.launch = description;
            });

            let started = Instant::now();
            match session(&shared, &inbox, launch) {
                Ended::Restart => (elevate, try_task, auto_retry) = (true, true, false),
                Ended::Declined => {
                    logfile::write("Permission prompt declined, continuing with limited sensors");
                    elevate = false;
                }
                Ended::TaskFailed => {
                    logfile::write("The scheduled task did not start the helper, falling back to a prompt");
                    try_task = false;
                }
                Ended::Failed(reason) => {
                    logfile::write(format!("Sensor helper problem: {reason}"));
                    shared.update(|monitor| monitor.link = Link::Lost(reason));
                    if started.elapsed() > STEADY {
                        restarts = 0;
                    }
                    // Restart on our own a few times, but only where no prompt is needed,
                    // so recovery never pops an unexpected UAC dialog.
                    let delay = if launch != Launch::Elevated && restarts < MAX_RESTARTS {
                        RESTART_DELAY
                    } else {
                        Duration::MAX
                    };
                    loop {
                        match inbox.recv_timeout(delay) {
                            Ok(Command::Connect) => {
                                (elevate, try_task, restarts, auto_retry) = (true, true, 0, false);
                                break;
                            }
                            Ok(command) => shared.handle(command),
                            Err(RecvTimeoutError::Timeout) => {
                                restarts += 1;
                                auto_retry = true;
                                logfile::write(format!("Restarting the sensor helper on its own (attempt {restarts})"));
                                break;
                            }
                            Err(RecvTimeoutError::Disconnected) => return,
                        }
                    }
                }
            }
        }
    });
    commands
}

/// Replays a stream captured with `thermal-eye-sensors --record`. Everything is
/// loaded at once so graphs are full, then the capture loops in real time.
pub fn replay(path: PathBuf, monitor: Arc<Mutex<Monitor>>, ctx: egui::Context) -> Sender<Command> {
    let (commands, _inbox) = channel();
    std::thread::spawn(move || {
        let Ok(data) = std::fs::read(path) else {
            monitor.lock().unwrap().link = Link::Lost("Could not read the capture".into());
            return;
        };
        let lines: Vec<&[u8]> = data.split(|&b| b == b'\n').filter(|l| !l.is_empty()).collect();
        {
            let mut monitor = monitor.lock().unwrap();
            lines.iter().for_each(|line| monitor.ingest(line));
        }
        for line in lines.iter().skip(1).cycle() {
            std::thread::sleep(Duration::from_secs(1));
            monitor.lock().unwrap().ingest(line);
            ctx.request_repaint();
        }
    });
    commands
}

fn helper_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let installed = dir.join(HELPER);
    if installed.exists() {
        return Some(installed);
    }
    // Running from target/{debug,release} during development.
    let dev = dir.parent()?.parent()?.join("sensors/bin/Release/net10.0-windows/win-x64").join(HELPER);
    dev.exists().then_some(dev)
}

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

pub struct Handle(pub HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub fn launch(path: &Path, parameters: &str, elevate: bool) -> Result<Handle, Error> {
    let file = wide(path);
    let parameters = wide(parameters);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: if elevate { w!("runas") } else { w!("open") },
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info)? };
    Ok(Handle(info.hProcess))
}

fn session(shared: &Shared, inbox: &Receiver<Command>, launch: Launch) -> Ended {
    let Some(helper) = helper_path() else {
        return Ended::Failed(format!("{HELPER} is missing from the app folder"));
    };

    let short_name = if launch == Launch::Task {
        autostart::PIPE.to_owned()
    } else {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        format!("thermal-eye-{}-{stamp}", std::process::id())
    };
    let full_name = wide(format!(r"\\.\pipe\{short_name}"));

    let pipe = unsafe {
        CreateNamedPipeW(
            PCWSTR(full_name.as_ptr()),
            PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            1 << 20,
            0,
            None,
        )
    };
    if pipe.is_invalid() {
        return match launch {
            Launch::Task => Ended::TaskFailed,
            _ => Ended::Failed("Could not create the sensor pipe".into()),
        };
    }
    let pipe = Handle(pipe);

    let process = if launch == Launch::Task {
        if !autostart::run_task() {
            return Ended::TaskFailed;
        }
        None
    } else {
        match self::launch(&helper, &format!("--pipe {short_name}"), launch == Launch::Elevated) {
            Ok(process) => Some(process),
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ended::Declined,
            Err(e) => return Ended::Failed(format!("Could not start the sensor helper: {}", e.message())),
        }
    };

    let Ok(event) = (unsafe { CreateEventW(None, true, false, None) }) else {
        return Ended::Failed("Could not create a wait event".into());
    };
    let event = Handle(event);
    let mut overlapped = OVERLAPPED { hEvent: event.0, ..Default::default() };

    match unsafe { ConnectNamedPipe(pipe.0, Some(&mut overlapped)) } {
        Ok(()) => {}
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => {}
        Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
            let wait = unsafe {
                match &process {
                    Some(process) => WaitForMultipleObjects(&[event.0, process.0], false, CONNECT_TIMEOUT_MS),
                    None => WaitForSingleObject(event.0, TASK_CONNECT_TIMEOUT_MS),
                }
            };
            if wait != WAIT_OBJECT_0 {
                let mut ignored = 0;
                unsafe {
                    let _ = CancelIoEx(pipe.0, Some(&overlapped));
                    let _ = GetOverlappedResult(pipe.0, &overlapped, &mut ignored, true);
                }
                return match launch {
                    Launch::Task => Ended::TaskFailed,
                    _ => Ended::Failed("The sensor helper did not connect".into()),
                };
            }
        }
        Err(e) => return Ended::Failed(format!("Pipe error: {}", e.message())),
    }

    read_stream(shared, inbox, &pipe, &event, &mut overlapped)
}

fn read_stream(
    shared: &Shared,
    inbox: &Receiver<Command>,
    pipe: &Handle,
    event: &Handle,
    overlapped: &mut OVERLAPPED,
) -> Ended {
    const LOST: &str = "The sensor helper stopped";
    let mut chunk = vec![0u8; 64 * 1024];
    let mut line = Vec::with_capacity(64 * 1024);
    let mut next_driver_check = Instant::now();
    let mut last_data = Instant::now();

    let stop_reading = |overlapped: &OVERLAPPED| {
        let mut ignored = 0;
        unsafe {
            let _ = CancelIoEx(pipe.0, Some(overlapped));
            let _ = GetOverlappedResult(pipe.0, overlapped, &mut ignored, true);
        }
    };

    loop {
        let started = unsafe { ReadFile(pipe.0, Some(&mut chunk), None, Some(overlapped)) };
        if let Err(e) = started {
            let code = e.code();
            if code != ERROR_IO_PENDING.to_hresult() && code != ERROR_MORE_DATA.to_hresult() {
                return Ended::Failed(LOST.into());
            }
        }

        // Wait in short slices so a reconnect request is not stuck behind a read.
        loop {
            let wait = unsafe { WaitForSingleObject(event.0, 200) };
            if wait != WAIT_TIMEOUT {
                break;
            }
            match inbox.try_recv() {
                Err(TryRecvError::Empty) => {}
                Ok(Command::Connect) | Err(TryRecvError::Disconnected) => {
                    stop_reading(overlapped);
                    return Ended::Restart;
                }
                Ok(command) => shared.handle(command),
            }

            // The helper only finds the driver at startup, so a driver installed
            // while the widget is open needs a fresh helper.
            if Instant::now() >= next_driver_check {
                next_driver_check = Instant::now() + DRIVER_CHECK_INTERVAL;
                if shared.monitor.lock().unwrap().driver_missing && driver::is_installed() {
                    stop_reading(overlapped);
                    return Ended::Restart;
                }
            }

            // A helper that is still connected but has gone quiet is stuck; drop it
            // so the supervisor can start a fresh one instead of showing stale data.
            if last_data.elapsed() > SILENCE_LIMIT {
                stop_reading(overlapped);
                return Ended::Failed("The sensor helper stopped responding".into());
            }
        }

        let mut received = 0u32;
        if let Err(e) = unsafe { GetOverlappedResult(pipe.0, overlapped, &mut received, false) } {
            if e.code() != ERROR_MORE_DATA.to_hresult() {
                return Ended::Failed(LOST.into());
            }
        }

        last_data = Instant::now();
        for &byte in &chunk[..received as usize] {
            if byte == b'\n' {
                shared.update(|monitor| monitor.ingest(&line));
                line.clear();
            } else {
                line.push(byte);
            }
        }
    }
}
