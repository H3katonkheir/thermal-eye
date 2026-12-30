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
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{Error, PCWSTR, w};

use crate::autostart;
use crate::driver::{self, GraphicsDriver, PawnIo};
use crate::launcher;
use crate::logfile;
use crate::model::{Link, Monitor};
use crate::record;
use crate::update;
use crate::window;

const HELPER: &str = "thermal-eye-sensors.exe";
const CONNECT_TIMEOUT_MS: u32 = 30_000;
/// How long to wait for the helper before looking at other requests.
const SLICE_MS: u32 = 200;
const DRIVER_CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// Readings older than this no longer count as current. The helper sends some every second.
const STALE: Duration = Duration::from_secs(15);
/// A helper this quiet is stuck. It has to be this long because the helper looks for the
/// hardware before its first line, and waits for each hard disk to spin up after sleep.
const STUCK_MS: u32 = 120_000;
/// After a failure, a fresh helper starts by itself a few times, so that a crash does
/// not leave the widget dark until someone clicks Reconnect.
const RESTART_DELAY: Duration = Duration::from_secs(5);
const MAX_RESTARTS: u32 = 3;
/// A helper that ran this long was working, so its failure is the first again.
const STEADY: Duration = Duration::from_secs(600);

#[derive(Clone, Copy)]
pub enum Command {
    /// Start, or restart, the helper with full hardware access.
    Connect,
    /// Turn "Start with Windows" on or off.
    SetAutostart(bool),
    /// Show where to get the driver.
    OpenDriverPage,
    /// Show what to do about missing CPU temperatures.
    OpenHelp,
    /// Show where to report a problem.
    OpenReportPage,
    /// Show what changed in the running version.
    OpenReleaseNotes,
    CheckForUpdate,
    InstallUpdate,
    SetAutomaticUpdates(bool),
    /// Keep readings on disk from now on, or stop.
    KeepReadings(bool),
    /// Show the folder with those.
    OpenReadings,
}

/// How far to go for administrator rights, which most temperatures need.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Elevation {
    /// Do without.
    None,
    /// Take them if that needs no prompt, for someone who does not want to be asked.
    Quiet,
    /// Ask for them if need be.
    Ask,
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
    Reconnect,
    /// PawnIO arrived, which the helper only looks for when it starts.
    DriverInstalled,
    /// The helper goes on asking the graphics driver that is gone.
    GraphicsUpdated,
    /// The scheduled task did not produce a helper.
    TaskFailed,
    Failed(String),
    /// The app is closing.
    Closing,
}

/// How to start the helper, or `None` if that would take a prompt nobody asked for.
fn choose(elevation: Elevation, try_task: bool, restarts: u32, task_ready: impl FnOnce() -> bool) -> Option<Launch> {
    match elevation {
        Elevation::None => Some(Launch::Plain),
        _ if try_task && task_ready() => Some(Launch::Task),
        Elevation::Quiet => Some(Launch::Plain),
        Elevation::Ask => (restarts == 0).then_some(Launch::Elevated),
    }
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

    /// Stops presenting the last readings as current. The next ones put that right.
    fn pause(&self) {
        let mut monitor = self.monitor.lock().unwrap();
        if matches!(monitor.link, Link::Connected { .. }) {
            monitor.link = Link::Starting;
            self.ctx.request_repaint();
        }
    }

    /// Carries out a request that does not affect the helper connection.
    fn handle(&self, command: Command) {
        match command {
            Command::Connect => {}
            Command::OpenDriverPage => window::open_url(driver::DOWNLOAD_PAGE),
            Command::OpenHelp => window::open_url(update::HELP_PAGE),
            Command::OpenReportPage => window::open_url(update::REPORT_PAGE),
            Command::OpenReleaseNotes => window::open_url(&update::release_notes_url()),
            Command::CheckForUpdate => drop(self.updates.send(update::Request::Check)),
            Command::InstallUpdate => drop(self.updates.send(update::Request::Install)),
            Command::SetAutomaticUpdates(on) => drop(self.updates.send(update::Request::SetAutomatic(on))),
            Command::KeepReadings(on) => self.update(|monitor| monitor.recorder.on = on),
            Command::OpenReadings => {
                if let Some(folder) = record::folder() {
                    window::open(folder.as_os_str());
                }
            }
            Command::SetAutostart(enable) => {
                if autostart::set(enable) {
                    self.update(|monitor| monitor.autostart = enable);
                }
            }
        }
    }
}

/// Starts the background thread that keeps the helper running.
pub fn start(monitor: Arc<Mutex<Monitor>>, ctx: egui::Context, elevation: Elevation, check_updates: bool) -> Sender<Command> {
    let (commands, inbox) = channel();
    let updates = update::start(monitor.clone(), ctx.clone(), check_updates);
    let shared = Shared { monitor, ctx, updates };
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let enabled = autostart::is_enabled();
        shared.update(|monitor| monitor.autostart = enabled);

        let mut graphics = GraphicsDriver::new();
        let mut elevation = elevation;
        let mut try_task = true;
        // Starts in a row that nobody asked for. None of these may raise a prompt.
        let mut restarts = 0;
        loop {
            let pawnio = PawnIo::find();
            shared.update(|monitor| monitor.pawnio = pawnio);
            match pawnio {
                PawnIo::Missing => logfile::write("PawnIO driver is not installed"),
                PawnIo::Outdated => logfile::write("PawnIO driver is out of date"),
                PawnIo::Installed => {}
            }

            let task_ready = || helper_path().is_some_and(|helper| autostart::task_ready(&helper));
            let launch = choose(elevation, try_task, restarts, task_ready);
            let started = Instant::now();
            let ended = match launch {
                Some(launch) => session(&shared, &inbox, launch, &mut graphics),
                None => Ended::Failed("The sensor helper needs you to reconnect".into()),
            };

            let reason = match ended {
                Ended::Closing => return,
                Ended::Reconnect => {
                    (elevation, try_task, restarts) = (Elevation::Ask, true, 0);
                    continue;
                }
                Ended::DriverInstalled => {
                    (try_task, restarts) = (true, 0);
                    continue;
                }
                Ended::GraphicsUpdated => {
                    logfile::write("The graphics driver was updated, starting a fresh helper");
                    restarts = restarts.max(1);
                    continue;
                }
                Ended::Declined => {
                    logfile::write("Permission prompt declined, continuing with limited sensors");
                    elevation = Elevation::None;
                    continue;
                }
                Ended::TaskFailed if restarts == 0 => {
                    logfile::write("The scheduled task did not start the helper, trying without it");
                    try_task = false;
                    continue;
                }
                Ended::TaskFailed => "The sensor helper did not start".into(),
                Ended::Failed(reason) => reason,
            };

            logfile::write(format!("Sensor helper problem: {reason}"));
            shared.update(|monitor| monitor.link = Link::Lost(reason));
            if started.elapsed() > STEADY {
                restarts = 0;
            }
            let prompts = matches!(launch, None | Some(Launch::Elevated));
            let delay = if prompts || restarts == MAX_RESTARTS { Duration::MAX } else { RESTART_DELAY };
            loop {
                match inbox.recv_timeout(delay) {
                    Ok(Command::Connect) => {
                        (elevation, try_task, restarts) = (Elevation::Ask, true, 0);
                        break;
                    }
                    Ok(command) => shared.handle(command),
                    Err(RecvTimeoutError::Timeout) => {
                        restarts += 1;
                        logfile::write(format!("Restarting the sensor helper by itself (attempt {restarts})"));
                        break;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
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

pub fn helper_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let installed = dir.join(HELPER);
    if installed.exists() {
        return Some(installed);
    }
    // Running from target/{debug,release} during development.
    let target = dir.parent().filter(|parent| parent.ends_with("target"))?;
    let dev = target.parent()?.join("sensors/bin/Release/net10.0-windows/win-x64").join(HELPER);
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

/// The app's end of the pipe.
struct Pipe(HANDLE);

impl Pipe {
    fn create(name: &str) -> Option<Self> {
        let name = wide(format!(r"\\.\pipe\{name}"));
        // The helper of a window that was only just closed holds the name for another second.
        for _ in 0..15 {
            let pipe = unsafe {
                CreateNamedPipeW(
                    PCWSTR(name.as_ptr()),
                    PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    1,
                    0,
                    1 << 20,
                    0,
                    None,
                )
            };
            if !pipe.is_invalid() {
                return Some(Self(pipe));
            }
            std::thread::sleep(Duration::from_millis(SLICE_MS.into()));
        }
        None
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        // Without the disconnect, a stuck helper would keep the name taken, and the task
        // has no other name to give to the next one.
        unsafe {
            let _ = DisconnectNamedPipe(self.0);
            let _ = CloseHandle(self.0);
        }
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

fn session(shared: &Shared, inbox: &Receiver<Command>, launch: Launch, graphics: &mut GraphicsDriver) -> Ended {
    let description = match launch {
        Launch::Task => "scheduled task",
        Launch::Elevated => "UAC prompt",
        Launch::Plain => "without elevation",
    };
    logfile::write(format!("Starting sensor helper: {description}"));
    shared.update(|monitor| {
        monitor.link = if launch == Launch::Elevated { Link::AwaitingConsent } else { Link::Starting };
        monitor.launch = description;
    });

    let Some(helper) = helper_path() else {
        return Ended::Failed(format!("{HELPER} is missing from the app folder"));
    };
    let name = if launch == Launch::Task {
        autostart::PIPE.to_owned()
    } else {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        format!("thermal-eye-{}-{stamp}", std::process::id())
    };
    let Some(pipe) = Pipe::create(&name) else {
        return match launch {
            Launch::Task => Ended::TaskFailed,
            _ => Ended::Failed("Could not create the sensor pipe".into()),
        };
    };

    let arguments = format!("--pipe {name}");
    let started = match launch {
        Launch::Task if autostart::run_task() => Ok(None),
        Launch::Task => return Ended::TaskFailed,
        Launch::Elevated => std::env::current_exe()
            .map_err(Error::from)
            .and_then(|app| self::launch(&app, &format!("{} {arguments}", launcher::FLAG), true))
            .map(Some),
        Launch::Plain => self::launch(&helper, &arguments, false).map(Some),
    };
    let process = match started {
        Ok(process) => process,
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ended::Declined,
        Err(e) => return Ended::Failed(format!("Could not start the sensor helper: {}", e.message())),
    };
    // Without administrator rights nothing else ends one that hangs, and it has nothing to
    // put away, so it goes when this does.
    let _leash = process.as_ref().filter(|_| launch == Launch::Plain).map(|process| launcher::leash(process.0));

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
                    None => WaitForSingleObject(event.0, CONNECT_TIMEOUT_MS),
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

    read_stream(shared, inbox, &pipe, &event, &mut overlapped, graphics)
}

fn read_stream(
    shared: &Shared,
    inbox: &Receiver<Command>,
    pipe: &Pipe,
    event: &Handle,
    overlapped: &mut OVERLAPPED,
    graphics: &mut GraphicsDriver,
) -> Ended {
    const LOST: &str = "The sensor helper stopped";
    let mut chunk = vec![0u8; 64 * 1024];
    let mut line = Vec::with_capacity(64 * 1024);
    let mut next_driver_check = Instant::now();
    let mut driver_seen = false;
    // While the PC sleeps the clock runs on, but waiting does not. Readings go by the clock,
    // because they get old either way. The helper goes by the waiting, because it sleeps too.
    let mut last_data = Instant::now();
    let mut waited = 0;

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
            let wait = unsafe { WaitForSingleObject(event.0, SLICE_MS) };
            if wait != WAIT_TIMEOUT {
                break;
            }
            match inbox.try_recv() {
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    stop_reading(overlapped);
                    return Ended::Closing;
                }
                Ok(Command::Connect) => {
                    stop_reading(overlapped);
                    return Ended::Reconnect;
                }
                Ok(command) => shared.handle(command),
            }

            // The helper only finds the driver at startup, so a driver installed
            // while the widget is open needs a fresh helper.
            if Instant::now() >= next_driver_check {
                next_driver_check = Instant::now() + DRIVER_CHECK_INTERVAL;
                if shared.monitor.lock().unwrap().lacks_driver() && PawnIo::find() == PawnIo::Installed {
                    // At the first look its setup may still be busy.
                    if std::mem::replace(&mut driver_seen, true) {
                        stop_reading(overlapped);
                        return Ended::DriverInstalled;
                    }
                }
                if graphics.was_replaced() {
                    stop_reading(overlapped);
                    return Ended::GraphicsUpdated;
                }
            }

            if last_data.elapsed() > STALE {
                shared.pause();
            }
            waited += SLICE_MS;
            if waited > STUCK_MS {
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
        waited = 0;
        for &byte in &chunk[..received as usize] {
            if byte == b'\n' {
                shared.update(|monitor| monitor.ingest(&line));
                record::store(&shared.monitor);
                line.clear();
            } else {
                line.push(byte);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::Topology;

    #[test]
    fn readings_from_before_a_pause_are_not_current_until_new_ones_arrive() {
        let monitor = Arc::new(Mutex::new(Monitor::new(Topology::default())));
        let shared = Shared { monitor: monitor.clone(), ctx: egui::Context::default(), updates: channel().0 };
        let is_connected = || matches!(monitor.lock().unwrap().link, Link::Connected { elevated: true });

        shared.update(|monitor| monitor.ingest(br#"{"t":"schema","admin":true,"hardware":[],"sensors":[]}"#));
        assert!(is_connected());
        shared.pause();
        assert!(!is_connected());
        shared.update(|monitor| monitor.ingest(br#"{"t":"values","v":[]}"#));
        assert!(is_connected());
    }

    #[test]
    fn a_restart_nobody_asked_for_never_raises_a_prompt() {
        for try_task in [true, false] {
            for task_ready in [true, false] {
                for restarts in 1..=MAX_RESTARTS {
                    assert_ne!(choose(Elevation::Ask, try_task, restarts, || task_ready), Some(Launch::Elevated));
                }
            }
        }
        assert_eq!(choose(Elevation::Ask, true, 1, || true), Some(Launch::Task));
        assert_eq!(choose(Elevation::Ask, true, 0, || false), Some(Launch::Elevated), "the user is there to answer");
        assert_eq!(choose(Elevation::None, true, 1, || true), Some(Launch::Plain), "a declined prompt stays declined");
    }

    #[test]
    fn someone_who_does_not_want_a_prompt_gets_what_there_is_without() {
        assert_eq!(choose(Elevation::Quiet, true, 0, || true), Some(Launch::Task));
        assert_eq!(choose(Elevation::Quiet, true, 0, || false), Some(Launch::Plain));
        assert_eq!(choose(Elevation::Quiet, false, 0, || true), Some(Launch::Plain), "the task did not work");
        assert_eq!(choose(Elevation::Quiet, true, 2, || false), Some(Launch::Plain), "and it recovers by itself");
    }

    #[test]
    fn the_pipe_name_is_free_again_while_a_stuck_helper_still_holds_its_end() {
        let name = format!("thermal-eye-test-{}", std::process::id());
        let pipe = Pipe::create(&name).unwrap();
        let helper = std::fs::OpenOptions::new().write(true).open(format!(r"\\.\pipe\{name}")).unwrap();
        drop(pipe);
        assert!(Pipe::create(&name).is_some());
        drop(helper);
    }
}
