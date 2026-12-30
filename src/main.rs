#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autostart;
mod bridge;
mod config;
mod controls;
mod day;
mod diagnostics;
mod driver;
mod energy;
mod graph;
mod history;
mod launcher;
mod letters;
mod logfile;
mod logo;
mod manifest;
mod model;
mod past;
mod record;
mod theme;
mod topology;
mod tray;
mod update;
mod window;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui::{ViewportBuilder, ViewportCommand, vec2};

use app::{INITIAL_HEIGHT, ThermalEye};
use bridge::Elevation;
use config::Config;
use model::Monitor;
use topology::Topology;
use tray::Tray;

fn main() -> eframe::Result {
    if let Some(code) = launcher::run() {
        std::process::exit(code);
    }
    if let Some(enable) = autostart_request() {
        std::process::exit(if autostart::set(enable) { 0 } else { 1 });
    }

    let replay = replay_path();
    if replay.is_none() && !window::claim_single_instance() {
        return Ok(());
    }

    logfile::init();
    logfile::write(format!("Thermal Eye {} on {}", update::CURRENT_VERSION, diagnostics::windows_version()));

    let config = Config::load();
    let icon = logo::decode(logo::ICON);
    // The app sets the zoom once there is a window, so this one has to include it.
    let size = vec2(app::window_width(&config), INITIAL_HEIGHT) * app::zoom_factor(&config);

    let mut viewport = ViewportBuilder::default()
        .with_title(window::TITLE)
        .with_icon(Arc::new(icon))
        .with_decorations(false)
        .with_resizable(false)
        .with_inner_size(size);
    if config.always_on_top {
        viewport = viewport.with_always_on_top();
    }
    // Hidden before the window first shows, so the button never flashes up. The tray
    // thread puts it back if the icon cannot be added, and keeps it in step later.
    if config.hide_taskbar_button && config.tray_icon {
        viewport = viewport.with_taskbar(false);
    }
    let check_updates = config.check_updates;
    let position = config.position.filter(|p| window::is_on_screen(*p));

    let options = eframe::NativeOptions {
        viewport,
        centered: position.is_none(),
        ..Default::default()
    };

    eframe::run_native(
        window::TITLE,
        options,
        Box::new(move |creation| {
            theme::install_fonts(&creation.egui_ctx);
            theme::install_style(&creation.egui_ctx);
            window::round_corners(creation);
            if let Some(position) = position {
                window::move_to(creation, position);
            }
            if config.start_minimized {
                creation.egui_ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            }

            let ctx = creation.egui_ctx.clone();
            let mut monitor = Monitor::new(Topology::read());
            // A replay is not of this PC, or not of now.
            let is_replay = replay.is_some();
            if !is_replay {
                monitor.energy = record::init();
                monitor.recorder.on = config.keep_readings;
                monitor.cleared = config.cleared;
                monitor.recorder.format = record::Format::of_region();
            }
            let monitor = Arc::new(Mutex::new(monitor));
            let elevation = if flag("--no-elevate") {
                Elevation::None
            } else if config.asks_for_access() {
                Elevation::Ask
            } else {
                Elevation::Quiet
            };
            let commands = match replay {
                Some(path) => bridge::replay(path, monitor.clone(), ctx.clone()),
                None => bridge::start(monitor.clone(), ctx.clone(), elevation, check_updates),
            };
            if !is_replay {
                letters::follow(monitor.clone(), ctx.clone());
            }
            let tray = Tray::start(monitor.clone(), &config, window::handle(creation));
            Ok(Box::new(ThermalEye::new(&ctx, monitor, commands, config).with_tray(tray)))
        }),
    )
}

/// `--autostart on|off` changes the setting without opening the window.
fn autostart_request() -> Option<bool> {
    let mut args = std::env::args_os().skip(1);
    args.find(|arg| arg == "--autostart")?;
    Some(args.next()? == "on")
}

fn flag(name: &str) -> bool {
    std::env::args_os().skip(1).any(|arg| arg == name)
}

/// `--replay <file>` shows a capture made with `thermal-eye-sensors --record`.
fn replay_path() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    args.find(|arg| arg == "--replay")?;
    args.next().map(PathBuf::from)
}
