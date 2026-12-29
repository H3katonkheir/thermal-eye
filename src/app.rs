//! The widget: custom window chrome, notices, and what fits in the window.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, ColorImage, Context, FontId, Key, Pos2, Rangef, Rect, Response, Role, ScrollArea, Sense, Stroke, StrokeKind,
    TextureFilter, TextureHandle, TextureOptions, Ui, Vec2, ViewportCommand, WindowLevel, pos2, vec2,
};

use crate::bridge::Command;
use crate::config::{self, Config};
use crate::controls::*;
use crate::graph::{self, Limit, Line, Measure, Plot};
use crate::history::{Series, Stats};
use crate::logo;
use crate::manifest;
use crate::model::{Component, Core, Extra, Kind, Link, Monitor, Row, Unit, UpdateState};
use crate::theme::*;
use crate::tray::Tray;
use crate::update;
use crate::window::{self, Place};

pub const INITIAL_HEIGHT: f32 = 294.0;

const NOTICE_H: f32 = 40.0;
const GRAPH_CONTROLS_H: f32 = 40.0;
const GRAPH_PLOT_H: f32 = 206.0;
const GRAPH_TIP_H: f32 = 32.0;
const BOTTOM_PAD: f32 = 8.0;
/// Space kept free around the window when it grows towards the screen height.
const SCREEN_MARGIN: f32 = 90.0;

/// The spans of the history, and how wide each is in the selector.
const SPANS: [(&str, u32, f32); 7] = [
    ("Live", 1, 33.0),
    ("1m", 60, 26.0),
    ("5m", 300, 26.0),
    ("15m", 900, 31.0),
    ("1h", 3600, 24.0),
    ("6h", 21600, 24.0),
    ("24h", 86400, 31.0),
];
const LEAST_GRAPH_SECONDS: u32 = 60;
/// How near its warning a component has to come for the graph to mark its limits, in °C.
const LIMIT_MARGIN: f32 = 5.0;
/// How long a warning stays after the last hot reading, so that a temperature
/// hovering around a limit does not make it flicker.
const WARNING_HOLD: u32 = 10;
const COPIED_NOTE_TIME: Duration = Duration::from_secs(3);
const UNDO_TIME: Duration = Duration::from_secs(10);

/// The temperatures a row can show, in column order.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    Avg,
    Hot,
    Max,
    Cool,
    Min,
}

impl Reading {
    const ALL: [Self; 5] = [Self::Avg, Self::Hot, Self::Max, Self::Cool, Self::Min];

    fn title(self) -> &'static str {
        match self {
            Self::Avg => "Avg",
            Self::Hot => "Hot",
            Self::Max => "Max",
            Self::Cool => "Cool",
            Self::Min => "Min",
        }
    }

    fn help(self) -> &'static str {
        match self {
            Self::Avg => "Average of the sensors right now",
            Self::Hot => "Hottest sensor right now",
            Self::Max => "Highest reading in the selected span",
            Self::Cool => "Coolest sensor right now",
            Self::Min => "Lowest reading in the selected span",
        }
    }

    /// Covers the selected span. Live has none, so there it would repeat a current reading.
    fn needs_span(self) -> bool {
        matches!(self, Self::Max | Self::Min)
    }

    /// The setting that turns the column on. Avg has none: it always shows.
    fn setting(self, columns: &mut config::Columns) -> Option<&mut bool> {
        match self {
            Self::Avg => None,
            Self::Hot => Some(&mut columns.hot),
            Self::Max => Some(&mut columns.max),
            Self::Cool => Some(&mut columns.cool),
            Self::Min => Some(&mut columns.min),
        }
    }

    fn shown(self, config: &Config) -> bool {
        let on = self.setting(&mut config.columns.clone()).is_none_or(|on| *on);
        on && !(self.needs_span() && is_live(config))
    }
}

/// Measurements that differ between the full and compact views.
struct Sizes {
    title_h: f32,
    header_h: f32,
    row_h: f32,
    /// The line a row's numbers stand on, and the middle of the strips under them.
    baseline: f32,
    strips_y: f32,
    strip_h: f32,
    /// Text sizes: a component's name, its average, and its other numbers.
    title: f32,
    hero: f32,
    other: f32,
    name: f32,
    /// Left edge of the temperatures, and right edge of the first.
    temps: f32,
    first: f32,
    step: f32,
    gap: f32,
    usage: f32,
    margin: f32,
}

const FULL: Sizes = Sizes {
    title_h: 38.0,
    header_h: 28.0,
    row_h: 44.0,
    baseline: 22.0,
    strips_y: 33.0,
    strip_h: 4.0,
    title: LARGE,
    hero: HERO,
    other: LARGE,
    name: 24.0,
    temps: 236.0,
    first: 276.0,
    step: 48.0,
    gap: 28.0,
    usage: 98.0,
    margin: 26.0,
};

const COMPACT: Sizes = Sizes {
    title_h: 36.0,
    header_h: 18.0,
    row_h: 30.0,
    baseline: 17.5,
    strips_y: 24.5,
    strip_h: 3.0,
    title: MEDIUM,
    hero: LARGE,
    other: MEDIUM,
    name: 14.0,
    temps: 80.0,
    first: 112.0,
    step: 38.0,
    gap: 20.0,
    usage: 76.0,
    margin: 14.0,
};

/// Where things sit across the window, which is as wide as the columns shown need.
struct Grid {
    size: &'static Sizes,
    width: f32,
    /// The temperature columns shown, each with its right edge.
    temps: Vec<(Reading, f32)>,
    /// What the temperature strips cover: all of those columns.
    strip: Rangef,
    usage: Rangef,
}

impl Grid {
    fn new(config: &Config) -> Self {
        let size = if config.compact { &COMPACT } else { &FULL };
        let shown = Reading::ALL.into_iter().filter(|reading| reading.shown(config));
        let mut temps: Vec<(Reading, f32)> =
            shown.enumerate().map(|(index, reading)| (reading, size.first + size.step * index as f32)).collect();
        // Avg alone still gets the room of two, as the title and settings need it.
        if let [(_, x)] = temps.as_mut_slice() {
            *x += size.step;
        }
        let last = temps[temps.len() - 1].1;
        let usage = Rangef::new(last + size.gap, last + size.gap + size.usage);
        Self { size, width: usage.max + size.margin, temps, strip: Rangef::new(size.temps, last), usage }
    }
}

fn is_live(config: &Config) -> bool {
    config.window_seconds == SPANS[0].1
}

fn span_name(config: &Config) -> &'static str {
    SPANS.iter().find(|(_, seconds, _)| *seconds == config.window_seconds).map_or("", |(name, ..)| name)
}

/// The window's width for the chosen view and columns.
pub fn window_width(config: &Config) -> f32 {
    Grid::new(config).width
}

pub struct ThermalEye {
    monitor: Arc<Mutex<Monitor>>,
    commands: Sender<Command>,
    config: Config,
    saved: Config,
    last_save: Instant,
    logo: TextureHandle,
    heat_ramp: TextureHandle,
    settings_open: bool,
    requested_size: Vec2,
    /// Where the window is. Absent in tests, unless they say.
    place: Option<Place>,
    /// Where the user left the window, and where it went from there to fit its screen.
    moved: Option<(Pos2, Pos2)>,
    /// Just updated, and the user has not dismissed the notice yet.
    just_updated: bool,
    copied_at: Option<Instant>,
    /// The history as it was before being cleared, for a moment.
    cleared: Option<(Instant, Vec<Series>)>,
    /// The row under the pointer, which the graph picks out.
    pointed: Option<String>,
    /// The notification area icon. Absent in tests.
    tray: Option<Tray>,
}

impl ThermalEye {
    pub fn new(ctx: &Context, monitor: Arc<Mutex<Monitor>>, commands: Sender<Command>, mut config: Config) -> Self {
        // Taken first, so that recording the version below counts as unsaved.
        let saved = config.clone();
        // No record means a fresh install, which has nothing to announce.
        let just_updated = config.seen_version.as_deref().is_some_and(|seen| manifest::is_newer(update::CURRENT_VERSION, seen));
        if !just_updated {
            config.seen_version = Some(update::CURRENT_VERSION.to_owned());
        }
        let mark = logo::decode(logo::MARK);
        let size = [mark.width as usize, mark.height as usize];
        let image = ColorImage::from_rgba_unmultiplied(size, &mark.rgba);
        // Mipmaps: the mark is drawn far smaller than it is stored.
        let filtering = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));
        Self {
            monitor,
            commands,
            saved,
            config,
            last_save: Instant::now(),
            logo: ctx.load_texture("logo", image, filtering),
            heat_ramp: heat_ramp(ctx),
            settings_open: false,
            requested_size: Vec2::ZERO,
            place: None,
            moved: None,
            just_updated,
            copied_at: None,
            cleared: None,
            pointed: None,
            tray: None,
        }
    }

    pub fn with_tray(mut self, tray: Option<Tray>) -> Self {
        self.tray = tray;
        self
    }

    fn degrees(fahrenheit: bool, celsius: f32) -> f32 {
        if fahrenheit { celsius * 9.0 / 5.0 + 32.0 } else { celsius }
    }

    pub(crate) fn format_temp(fahrenheit: bool, celsius: f32) -> String {
        format!("{:.0}°", Self::degrees(fahrenheit, celsius))
    }

    fn temp(&self, celsius: f32) -> String {
        Self::format_temp(self.config.fahrenheit, celsius)
    }

    fn is_graphed(&self, key: &str) -> bool {
        config::contains(&self.config.graphed, key)
    }

    /// A sensor's colour comes from its place among those selected, which stays
    /// the same until it is taken off.
    fn series_color(&self, key: &str) -> Color32 {
        let place = self.config.graphed.iter().position(|k| k == key).unwrap_or(0);
        SERIES[place % SERIES.len()]
    }

    fn visible<'m>(&self, monitor: &'m Monitor) -> Vec<&'m Component> {
        let hidden = &self.config.hidden;
        monitor.components.iter().filter(|c| !config::contains(hidden, &c.key)).collect()
    }

    fn title_bar(&mut self, ui: &mut Ui, grid: &Grid) {
        let compact = self.config.compact;
        let (rect, response) = ui.allocate_exact_size(vec2(grid.width, grid.size.title_h), Sense::DRAG);
        if response.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }

        let height = 17.0;
        let mark = vec2(height * self.logo.aspect_ratio(), height);
        let mark = Rect::from_min_size(pos2(rect.left() + 12.0, rect.center().y - height / 2.0), mark);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(self.logo.id(), mark, uv, Color32::WHITE);
        let name = pos2(mark.right() + 9.0, baseline(rect.center().y, MEDIUM));
        write(ui.painter(), name, Align::Min, window::TITLE, strong(MEDIUM), TEXT);

        // The view's buttons, then the window's own. Left to right, as Tab goes through them.
        let side = 28.0;
        let (count, step, gap, caption_w) = if compact { (2.0, 30.0, 0.0, 34.0) } else { (4.0, 32.0, 6.0, 42.0) };
        let caption = vec2(caption_w, rect.height());
        let mut left = rect.right() - 2.0 * caption_w - gap - count * step;
        let mut next = || {
            left += step;
            Rect::from_min_size(pos2(left - step, rect.center().y - side / 2.0), Vec2::splat(side))
        };

        if !compact && icon_button(ui, next(), icon::GRAPH, 14.0, Some(self.config.graph_open), "Graph") {
            self.config.graph_open = !self.config.graph_open;
            // Settings cover the graph, so asking for it leaves them.
            if self.settings_open {
                (self.settings_open, self.config.graph_open) = (false, true);
            }
        }

        let (glyph, tip) = if compact { (icon::FULL, "Full view") } else { (icon::COMPACT, "Compact view") };
        if icon_button(ui, next(), glyph, 14.0, None, tip) {
            self.config.compact = !compact;
            // The compact view has no settings, so leaving it should not land in them.
            self.settings_open = false;
        }

        let on_top = self.config.always_on_top;
        let glyph = if on_top { icon::PINNED } else { icon::PIN };
        if icon_button(ui, next(), glyph, 14.0, Some(on_top), "Keep on top") {
            self.config.always_on_top = !on_top;
            let level = if on_top { WindowLevel::Normal } else { WindowLevel::AlwaysOnTop };
            ui.ctx().send_viewport_cmd(ViewportCommand::WindowLevel(level));
        }

        if !compact && icon_button(ui, next(), icon::SETTINGS, 14.0, Some(self.settings_open), "Settings") {
            self.settings_open = !self.settings_open;
        }

        let close = Rect::from_min_size(pos2(rect.right() - caption.x, rect.top()), caption);
        let to_tray = self.tray.as_ref().is_some_and(|tray| tray.is_only_way_back(&self.config));
        let tip = if to_tray { "Minimise to tray" } else { "Minimise" };
        if caption_button(ui, close.translate(vec2(-caption.x, 0.0)), icon::MINIMIZE, tip) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
            if to_tray {
                self.explain_tray();
            }
        }
        let tip = if self.closes_to_tray() { "Hide to tray" } else { "Close" };
        if caption_button(ui, close, icon::CLOSE, tip) {
            self.close(ui.ctx());
        }
    }

    fn closes_to_tray(&self) -> bool {
        self.config.close_to_tray && self.config.tray_icon && self.tray.is_some()
    }

    /// Hides to the tray when set to, and closes otherwise, including while the tray
    /// icon is missing, which would leave no way back to a hidden window.
    fn close(&mut self, ctx: &Context) {
        if self.closes_to_tray() && self.tray.as_ref().is_some_and(Tray::hide_window) {
            self.explain_tray();
            // Hidden windows may not be drawn, so this cannot wait for `persist`.
            self.save();
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// Says where the widget went, the first time that only the tray icon is left of
    /// it. Windows tucks new icons away, so otherwise it would seem to have quit.
    fn explain_tray(&mut self) {
        if let Some(tray) = &self.tray
            && !self.config.tray_explained
        {
            tray.explain();
            self.config.tray_explained = true;
        }
    }

    fn notice(&mut self, ui: &mut Ui, grid: &Grid, notice: Notice) {
        let (rect, _) = ui.allocate_exact_size(vec2(grid.width, NOTICE_H), Sense::hover());
        let bar = Rect::from_min_max(rect.min + vec2(10.0, 0.0), rect.max - vec2(10.0, 8.0));
        let y = bar.center().y;
        let painter = ui.painter();
        painter.rect_filled(bar, 6.0, HOVER);
        let (glyph_icon, color) = if notice.problem { (icon::WARNING, AMBER) } else { (icon::INFO, SOFT) };
        glyph(painter, pos2(bar.left() + 16.0, y), glyph_icon, 13.0, color);
        read_out(ui, bar, "notice", &notice.text);

        let close = Rect::from_center_size(pos2(bar.right() - 16.0, y), Vec2::splat(24.0));
        let mut right = if notice.dismissable { close.left() } else { bar.right() } - 4.0;
        let mut done = false;
        if let Some((label, command)) = notice.action {
            let width = text_width(ui, label, &strong(SMALL)) + 24.0;
            let place = Rect::from_min_max(pos2(right - width, y - 12.0), pos2(right, y + 12.0));
            if button(ui, place, label) {
                let _ = self.commands.send(command);
                done = true;
            }
            right = place.left() - 8.0;
        }
        if notice.dismissable {
            done |= icon_button(ui, close, icon::CLOSE, 9.0, None, "Dismiss");
        }
        let left = bar.left() + 30.0;
        fitted(ui, pos2(left, baseline(y, MEDIUM)), &notice.text, body(MEDIUM), TEXT, right - left);
        if done && notice.dismissable {
            self.just_updated = false;
            self.config.seen_version = Some(update::CURRENT_VERSION.to_owned());
        }
    }

    fn graph_lines(&self, monitor: &Monitor, seconds: u32, columns: usize) -> Vec<Line> {
        let metrics = &self.config.metrics;
        let line = |key: &str, name: &str, color: Color32, measure: Measure, id: usize| {
            let mut points = monitor.history.series(id).points(seconds, columns, measure == Measure::Hot);
            if measure != Measure::Usage {
                points.iter_mut().for_each(|point| *point = Self::degrees(self.config.fahrenheit, *point));
            }
            Line { key: key.to_owned(), name: name.to_owned(), measure, color, points }
        };
        // One sensor is its own hottest and average, so it takes whichever shows.
        let single = if metrics.high { Some(Measure::Hot) } else { metrics.avg.then_some(Measure::Avg) };
        let row_lines = |row: &Row, name: &str| {
            let color = self.series_color(&row.key);
            let temp = row.temp.zip(single).map(|(id, measure)| line(&row.key, name, color, measure, id));
            let usage = row.usage.filter(|_| metrics.usage).map(|id| line(&row.key, name, color, Measure::Usage, id));
            [temp, usage]
        };

        let mut lines: Vec<Option<Line>> = Vec::new();
        for component in self.visible(monitor) {
            let title = &component.title;
            if self.is_graphed(&component.key) {
                let color = component_color(component.kind);
                let of = |measure: Measure, id: usize| line(&component.key, title, color, measure, id);
                lines.push(metrics.avg.then(|| of(Measure::Avg, component.avg)));
                lines.push(metrics.high.then(|| of(Measure::Hot, component.high)));
                lines.push(component.usage.filter(|_| metrics.usage).map(|id| of(Measure::Usage, id)));
            }
            for row in component.rows.iter().filter(|row| self.is_graphed(&row.key)) {
                lines.extend(row_lines(row, &row.label));
            }
            for die in &component.dies {
                if self.is_graphed(&die.row.key) {
                    lines.extend(row_lines(&die.row, &die.row.label));
                }
                for core in die.cores.iter().filter(|core| metrics.usage && self.is_graphed(&core.key)) {
                    lines.push(Some(line(&core.key, &core.label, self.series_color(&core.key), Measure::Usage, core.usage)));
                }
            }
        }
        lines.into_iter().flatten().collect()
    }

    /// For each component on the graph, the highest of its limits that it came near.
    fn graph_limits(&self, monitor: &Monitor, seconds: u32) -> Vec<Limit> {
        let graphed = self.visible(monitor).into_iter().filter(|component| self.is_graphed(&component.key));
        let limits = graphed.filter_map(|component| {
            let highest = monitor.stats(component.high, seconds).high?;
            let limits = [(component.critical, "limit", RED), (component.warn, "warning", AMBER)];
            let (celsius, what, color) = limits.into_iter().find(|(celsius, ..)| highest >= celsius - LIMIT_MARGIN)?;
            let name = format!("{} {what} {}", component.title, self.temp(celsius));
            Some(Limit { name, value: Self::degrees(self.config.fahrenheit, celsius), color })
        });
        limits.collect()
    }

    fn graph_panel(&mut self, ui: &mut Ui, grid: &Grid, monitor: &Monitor) {
        let (controls, _) = ui.allocate_exact_size(vec2(grid.width, GRAPH_CONTROLS_H), Sense::hover());
        ui.painter().rect_filled(controls, 0.0, WELL);
        let mut x = controls.left() + 12.0;
        for measure in Measure::ALL {
            let metrics = &mut self.config.metrics;
            let on = match measure {
                Measure::Avg => &mut metrics.avg,
                Measure::Hot => &mut metrics.high,
                Measure::Usage => &mut metrics.usage,
            };
            let width = 40.0 + text_width(ui, measure.title(), &strong(SMALL));
            let rect = Rect::from_min_size(pos2(x, controls.bottom() - 30.0), vec2(width, 26.0));
            if graph::measure_button(ui, rect, measure, *on) {
                *on = !*on;
            }
            x += width + 4.0;
        }

        let (rect, _) = ui.allocate_exact_size(vec2(grid.width, GRAPH_PLOT_H), Sense::hover());
        ui.painter().rect_filled(rect, 0.0, WELL);
        let seconds = self.config.window_seconds.max(LEAST_GRAPH_SECONDS);
        let metrics = &self.config.metrics;
        let plot = Plot {
            lines: self.graph_lines(monitor, seconds, rect.width() as usize),
            hint: if metrics.avg || metrics.high || metrics.usage {
                "Click the circle at the end of a row to put it on the graph."
            } else {
                "Turn on Avg, Hot or Usage to see their lines."
            },
            limits: self.graph_limits(monitor, seconds),
            seconds,
            pointed: self.pointed.as_deref().filter(|key| self.is_graphed(key)),
        };
        graph::draw(ui, rect, &plot);
    }

    /// How to choose what the graph shows, until the user dismisses it.
    fn graph_tip(&mut self, ui: &mut Ui, grid: &Grid) {
        let (rect, _) = ui.allocate_exact_size(vec2(grid.width, GRAPH_TIP_H), Sense::hover());
        ui.painter().rect_filled(rect, 0.0, WELL);
        let y = rect.center().y - 3.0;
        let close = Rect::from_center_size(pos2(rect.right() - 22.0, y), Vec2::splat(24.0));
        let left = pos2(rect.left() + grid.size.name, baseline(y, SMALL));
        let text = "Click the circle at the end of a row to put it on the graph or take it off.";
        fitted(ui, left, text, body(SMALL), MUTED, close.left() - left.x - 8.0);
        if icon_button(ui, close, icon::CLOSE, 9.0, None, "Hide this tip") {
            self.config.graph_tip_dismissed = true;
        }
    }

    fn resize_to(&mut self, ctx: &Context, size: Vec2) {
        if size != self.requested_size {
            self.requested_size = size;
            self.stay_on_screen(ctx, size);
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        }
    }

    /// Moves the window over when growing would push it off its screen, as it would in
    /// a corner, and back to where the user had it once it fits there again.
    fn stay_on_screen(&mut self, ctx: &Context, size: Vec2) {
        // In the pixels that Windows places windows by.
        let Some(Place { window, screen }) = self.place else { return };
        let scale = ctx.pixels_per_point();
        let near = |a: Pos2, b: Pos2| a.distance(b) < 2.0;
        let home = self.moved.filter(|(_, there)| near(*there, window.min)).map_or(window.min, |(home, _)| home);
        // One left hanging over an edge is there on purpose.
        let within = screen.expand(1.0).contains_rect(window);
        let target = if within { home.min(screen.max - size * scale).max(screen.min).round() } else { window.min };
        self.moved = (!near(target, home)).then_some((home, target));
        if !near(target, window.min) {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(target / scale));
        }
    }

    /// Writes settings at most every few seconds.
    fn persist(&mut self) {
        if self.config != self.saved && self.last_save.elapsed() > Duration::from_secs(3) {
            self.save();
        }
    }

    fn save(&mut self) {
        self.config.save();
        self.saved = self.config.clone();
        self.last_save = Instant::now();
    }

    fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let shared = self.monitor.clone();
        let mut monitor = shared.lock().unwrap();

        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.painter().rect_filled(ui.max_rect(), 0.0, SURFACE);
        if ctx.input(|input| input.key_pressed(Key::Escape)) {
            self.settings_open = false;
        }

        let compact = self.config.compact;
        let settings = self.settings_open && !compact;
        let graph = self.config.graph_open && !compact && !settings;
        let tip = graph && !self.config.graph_tip_dismissed;
        let grid = Grid::new(&self.config);
        self.pointed = None;

        let mut history_pressed = false;

        let notice = current_notice(&monitor, compact).or_else(|| self.just_updated.then(updated_notice));
        let items = if settings { Vec::new() } else { self.items(&monitor) };
        let table_h: f32 = items.iter().map(|item| item.height(&grid)).sum();
        let mut fixed: f32 = [
            grid.size.title_h + BOTTOM_PAD,
            if notice.is_some() { NOTICE_H } else { 0.0 },
            if settings { 0.0 } else { grid.size.header_h },
            if graph { GRAPH_CONTROLS_H + GRAPH_PLOT_H } else { 0.0 },
            if tip { GRAPH_TIP_H } else { 0.0 },
        ]
        .iter()
        .sum();
        let screen = ctx.input(|i| i.viewport().monitor_size).map_or(1000.0, |s| s.y);
        let room = (screen - SCREEN_MARGIN - fixed).max(grid.size.row_h * 2.0);
        let visible_table_h = table_h.min(room);

        self.title_bar(ui, &grid);
        // The notice and the settings can both offer to install an update, so each has its own IDs.
        if let Some(notice) = notice {
            ui.push_id("notice", |ui| self.notice(ui, &grid, notice));
        }
        if settings {
            // Settings take the whole window, in place of the table and graph.
            fixed += ui.push_id("settings", |ui| self.settings_panel(ui, &grid, &monitor)).inner;
        } else {
            history_pressed = self.table_header(ui, &grid);
            ScrollArea::vertical().max_height(visible_table_h).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                for item in &items {
                    self.item(ui, &grid, &monitor, item);
                }
            });
            if graph {
                ui.add_space(BOTTOM_PAD);
                self.graph_panel(ui, &grid, &monitor);
            }
            if tip {
                self.graph_tip(ui, &grid);
            }
        }
        drop(items);

        if history_pressed {
            match self.cleared.take() {
                Some((_, history)) => monitor.history.restore(history),
                None => self.cleared = Some((Instant::now(), monitor.history.clear())),
            }
        }
        self.resize_to(&ctx, vec2(grid.width, (fixed + visible_table_h).ceil()));
        self.persist();
        if let Some(tray) = &self.tray {
            tray.sync(&self.config);
        }
        ctx.request_repaint_after(Duration::from_secs(2));
    }
}

impl eframe::App for ThermalEye {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        SURFACE.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.place = window::place(frame);
        if let Some(place) = self.place {
            self.config.position = Some(place.window.min.into());
        }
        self.draw(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save();
        // Removes the icon now: one left behind lingers until the mouse passes over it.
        self.tray = None;
    }
}

/// A message across the top of the window, and the button that deals with it.
struct Notice {
    text: String,
    action: Option<(&'static str, Command)>,
    /// Something is wrong, rather than under way or on offer.
    problem: bool,
    dismissable: bool,
}

impl Notice {
    fn new(problem: bool, text: impl Into<String>, action: Option<(&'static str, Command)>) -> Self {
        Self { text: text.into(), action, problem, dismissable: false }
    }
}

/// Shown once after an update, until it is opened or dismissed.
fn updated_notice() -> Notice {
    let text = format!("Updated to version {}", update::CURRENT_VERSION);
    Notice { dismissable: true, ..Notice::new(false, text, Some(("What's new", Command::OpenReleaseNotes))) }
}

/// Sensor problems come first: an update can wait, missing readings cannot.
/// The compact view is narrower, so it gets the short wording.
fn current_notice(monitor: &Monitor, compact: bool) -> Option<Notice> {
    let fit = |short: &str, long: &str| if compact { short } else { long }.to_owned();
    let sensors = match &monitor.link {
        Link::Connected { elevated: true } if monitor.driver_missing => {
            let text = fit("Some sensors need PawnIO", "CPU, RAM and board temperatures need the PawnIO driver");
            Some(Notice::new(true, text, Some(("Get PawnIO", Command::OpenDriverPage))))
        }
        Link::Connected { elevated: true } if monitor.components.is_empty() => Some(Notice::new(false, "Reading sensors…", None)),
        Link::Connected { elevated: true } => None,
        Link::Connected { elevated: false } => {
            let text = fit("Some sensors need admin access", "CPU, RAM and board temperatures need admin access");
            Some(Notice::new(true, text, Some(("Grant access", Command::Connect))))
        }
        Link::Starting => Some(Notice::new(false, "Starting sensors…", None)),
        Link::AwaitingConsent => Some(Notice::new(false, "Waiting for the Windows permission prompt…", None)),
        Link::Lost(reason) => Some(Notice::new(true, reason.clone(), Some(("Reconnect", Command::Connect)))),
    };
    sensors.or_else(|| match &monitor.update {
        UpdateState::Ready(version) => {
            let text = fit(&format!("Update {version} ready"), &format!("Version {version} is ready to install"));
            Some(Notice::new(false, text, Some(("Install", Command::InstallUpdate))))
        }
        UpdateState::Installing(version) => Some(Notice::new(false, format!("Installing {version}…"), None)),
        _ => None,
    })
}

fn text_width(ui: &Ui, text: &str, font: &FontId) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE).size().x
}

/// Shortens text with an ellipsis until it fits `max_width` as drawn in `font`.
fn fit_text(ui: &Ui, text: &str, font: &FontId, max_width: f32) -> String {
    if text_width(ui, text, font) <= max_width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let cut = |kept: usize| format!("{}…", chars[..kept].iter().collect::<String>().trim_end());
    // The most characters that still fit with the ellipsis.
    let (mut fits, mut too_many) = (0, chars.len());
    while too_many - fits > 1 {
        let middle = (fits + too_many) / 2;
        if text_width(ui, &cut(middle), font) <= max_width {
            fits = middle;
        } else {
            too_many = middle;
        }
    }
    cut(fits)
}

/// Writes text, shortened to `max_width`. Pointing at shortened text shows all of
/// it. Returns the area it takes.
fn fitted(ui: &Ui, pos: Pos2, text: &str, font: FontId, color: Color32, max_width: f32) -> Rect {
    let shown = fit_text(ui, text, &font, max_width);
    let rect = write(ui.painter(), pos, Align::Min, &shown, font, color);
    if shown != text {
        explain(ui, rect, text, text);
    }
    rect
}

#[path = "app_table.rs"]
mod table;

#[path = "app_settings.rs"]
mod settings;

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
