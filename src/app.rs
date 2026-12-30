//! The widget: custom window chrome, notices, and what fits in the window.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::gui_zoom::kb_shortcuts::{ZOOM_IN, ZOOM_IN_SECONDARY, ZOOM_OUT, ZOOM_RESET};
use eframe::egui::{
    self, Align, Color32, ColorImage, Context, CornerRadius, FontId, Key, Pos2, Rangef, Rect, Response, Role, ScrollArea, Sense,
    Stroke, StrokeKind, TextureFilter, TextureHandle, TextureOptions, Ui, Vec2, ViewportCommand, WindowLevel, pos2, vec2,
};

use crate::bridge::Command;
use crate::config::{self, Config};
use crate::controls::*;
use crate::day::Moment;
use crate::driver::PawnIo;
use crate::graph::{self, Line, Measure, Plot, Threshold};
use crate::history::Series;
use crate::logo;
use crate::manifest;
use crate::model::{Closest, Component, Core, Extra, Kind, Limit, Link, Monitor, POWER, Power, Row, Unit, UpdateState};
use crate::record;
use crate::theme::*;
use crate::tray::Tray;
use crate::update;
use crate::window::{self, Place};

pub const INITIAL_HEIGHT: f32 = 344.0;

const NOTICE_H: f32 = 40.0;
const GRAPH_CONTROLS_H: f32 = 40.0;
const GRAPH_PLOT_H: f32 = 206.0;
const GRAPH_TIP_H: f32 = 32.0;
const BOTTOM_PAD: f32 = 8.0;
/// Space kept free around the window when it grows towards the screen height.
const SCREEN_MARGIN: f32 = 90.0;

/// Zoom levels, in percent. How far it goes up also depends on the screen.
const LEAST_ZOOM: u32 = 70;
const MOST_ZOOM: u32 = 300;
const ZOOM_STEP: u32 = 10;
/// What the full view needs with every column, a notice, the graph with power, and two rows.
/// The rest scrolls. A second notice takes the place of one of the rows.
const LEAST_ROOM: Vec2 = vec2(
    620.0,
    FULL.title_h
        + NOTICE_H
        + FULL.header_h
        + 2.0 * FULL.row_h
        + GRAPH_CONTROLS_H
        + GRAPH_PLOT_H
        + graph::EXTRA_LANE_H
        + GRAPH_TIP_H
        + BOTTOM_PAD,
);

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
/// How near its warning a sensor has to come for the graph to mark its limits, in °C.
const LIMIT_MARGIN: f32 = 5.0;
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
    header_h: 34.0,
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
    header_h: 27.0,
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

/// How many times larger than usual everything is.
pub fn zoom_factor(config: &Config) -> f32 {
    config.zoom.clamp(LEAST_ZOOM, MOST_ZOOM) as f32 / 100.0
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
    /// The zoom of the last frame, which that size and this frame's input go by.
    drawn_zoom: f32,
    /// The most zoom that still fits the screen, in percent.
    most_zoom: u32,
    /// Where the window is. Absent in tests, unless they say.
    place: Option<Place>,
    /// Just updated, and the user has not dismissed the notice yet.
    just_updated: bool,
    copied_at: Option<Instant>,
    /// The history as it was before being cleared, for a moment, and when it was cleared
    /// the time before.
    cleared: Option<(Instant, Vec<Series>, Option<i64>)>,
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
        // The zoom shortcuts are handled here, as the window has to follow.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        let drawn_zoom = ctx.zoom_factor();
        ctx.set_zoom_factor(zoom_factor(&config));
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
            drawn_zoom,
            most_zoom: MOST_ZOOM,
            place: None,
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

    /// Doesn't pass off what is usual as something the part says itself.
    pub(crate) fn format_limit(fahrenheit: bool, limit: Limit) -> String {
        format!("limit {}{}", if limit.typical { "about " } else { "" }, Self::format_temp(fahrenheit, limit.max))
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

    /// What the PC draws, if that is known and not hidden.
    fn visible_power<'m>(&self, monitor: &'m Monitor) -> Option<&'m Power> {
        known_power(monitor).filter(|_| !config::contains(&self.config.hidden, POWER))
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
        let full = &notice.wordings[0];
        read_out(ui, bar, "notice", full);

        let close = Rect::from_center_size(pos2(bar.right() - 16.0, y), Vec2::splat(24.0));
        let mut right = if notice.closes == Closes::Never { bar.right() } else { close.left() } - 4.0;
        if let Some((label, command)) = notice.action {
            let width = text_width(ui, label, &strong(SMALL)) + 24.0;
            let place = Rect::from_min_max(pos2(right - width, y - 12.0), pos2(right, y + 12.0));
            if button(ui, place, label) {
                self.ask_for(command);
                if notice.closes == Closes::WhenSeen {
                    self.saw_update();
                }
            }
            right = place.left() - 8.0;
        }
        if notice.closes != Closes::Never && icon_button(ui, close, icon::CLOSE, 9.0, None, notice.closes.label()) {
            match notice.closes {
                Closes::ForGood(key) => self.config.dismissed.push(key.to_owned()),
                _ => self.saw_update(),
            }
        }
        let left = bar.left() + 30.0;
        let (font, room) = (body(MEDIUM), right - left);
        let fits = |wording: &&String| text_width(ui, wording, &font) <= room;
        let wording = notice.wordings.iter().find(fits).or(notice.wordings.last()).unwrap();
        let shown = fit_text(ui, wording, &font, room);
        let place = write(ui.painter(), pos2(left, baseline(y, MEDIUM)), Align::Min, &shown, font, TEXT);
        if shown != *full {
            explain(ui, place, "notice", full);
        }
    }

    fn saw_update(&mut self) {
        self.just_updated = false;
        self.config.seen_version = Some(update::CURRENT_VERSION.to_owned());
    }

    fn ask_for(&mut self, command: Command) {
        if matches!(command, Command::Connect) {
            // Someone who wants access after all can be asked for it again.
            self.config.dismissed.retain(|key| key != config::NO_ACCESS);
        }
        let _ = self.commands.send(command);
    }

    fn graph_lines(&self, monitor: &Monitor, seconds: u32, columns: usize) -> Vec<Line> {
        let mut lines = self.selected_lines(monitor);
        for (line, id) in &mut lines {
            line.points = monitor.history.series(*id).points(seconds, columns, line.measure == Measure::Hot);
            if matches!(line.measure, Measure::Avg | Measure::Hot) {
                line.points.iter_mut().for_each(|point| *point = Self::degrees(self.config.fahrenheit, *point));
            }
        }
        lines.into_iter().map(|(line, _)| line).collect()
    }

    /// The lines that the graph has, still without points, and the series that each shows.
    fn selected_lines(&self, monitor: &Monitor) -> Vec<(Line, usize)> {
        let metrics = &self.config.metrics;
        let line = |key: &str, name: &str, color: Color32, measure: Measure, id: usize| {
            (Line { key: key.to_owned(), name: name.to_owned(), measure, color, points: Vec::new() }, id)
        };
        // One sensor is its own hottest and average, so it takes whichever shows.
        let single = if metrics.high { Some(Measure::Hot) } else { metrics.avg.then_some(Measure::Avg) };

        let mut lines: Vec<Option<(Line, usize)>> = Vec::new();
        for component in self.visible(monitor) {
            let title = &component.title;
            if self.is_graphed(&component.key) {
                let color = component_color(component.kind);
                let of = |measure: Measure, id: usize| line(&component.key, title, color, measure, id);
                lines.push(metrics.avg.then(|| of(Measure::Avg, component.avg)));
                lines.push(metrics.high.then(|| of(Measure::Hot, component.high)));
                lines.push(component.usage.filter(|_| metrics.usage).map(|id| of(Measure::Usage, id)));
                lines.push(component.power.filter(|_| metrics.power).map(|id| of(Measure::Power, id)));
            }
            for part in component.parts().filter(|part| self.is_graphed(part.key)) {
                let name = component.name_of(&part);
                let of = |measure: Measure, id: usize| line(part.key, &name, self.series_color(part.key), measure, id);
                lines.push(part.temp.zip(single).map(|(id, measure)| of(measure, id)));
                lines.push(part.usage.filter(|_| metrics.usage).map(|id| of(Measure::Usage, id)));
                lines.push(part.power.filter(|_| metrics.power).map(|id| of(Measure::Power, id)));
            }
        }
        let total = self.visible_power(monitor).filter(|_| metrics.power && self.is_graphed(POWER));
        lines.push(total.map(|power| line(POWER, power::TOGETHER, POWER_COLOR, Measure::Power, power.total)));
        lines.into_iter().flatten().collect()
    }

    /// What to select while the graph has no lines, which leaves its plot out. Goes by what is
    /// selected, as readings can also be missing for a moment: at the start, or once cleared.
    fn graph_hint(&self, monitor: &Monitor) -> Option<&'static str> {
        let metrics = &self.config.metrics;
        let starting = monitor.components.is_empty();
        let has_power = metrics.power && (starting || monitor.power.is_some());
        let is_on = metrics.avg || metrics.high || metrics.usage || has_power;
        let total = monitor.power.is_some() && self.is_graphed(POWER) && !config::contains(&self.config.hidden, POWER);
        let has_graphed =
            |component: &&Component| self.is_graphed(&component.key) || component.parts().any(|part| self.is_graphed(part.key));
        let is_picked = if starting {
            // No telling yet what is in the PC.
            !self.config.graphed.is_empty()
        } else {
            total || self.visible(monitor).iter().any(has_graphed)
        };
        match (is_on, is_picked) {
            (true, true) if starting || (total && has_power) || !self.selected_lines(monitor).is_empty() => None,
            // Such as a core, which has no temperature on most CPUs.
            (true, true) => Some("Turn on another kind of line to see the rows you picked."),
            (true, false) => Some("Click the circle at the end of a row to put it on the graph."),
            (false, true) => Some("Turn on Avg, Hot, Usage or Power to see their lines."),
            (false, false) => Some("Turn on Avg, Hot, Usage or Power, then click the circle at the end of a row."),
        }
    }

    /// The limit or else the warning that each thing on the graph came near.
    fn graph_thresholds(&self, monitor: &Monitor, seconds: u32) -> Vec<Threshold> {
        let peak = |id: usize| Some((monitor.stats(id, seconds).high?, monitor.limit(id)?));
        let mut peaks = Vec::new();
        for component in self.visible(monitor) {
            if self.is_graphed(&component.key) {
                // Its line is as high as whichever sensor is hottest.
                let hottest = component.probes.iter().filter_map(|probe| peak(probe.temp)).max_by(|a, b| a.0.total_cmp(&b.0));
                peaks.extend(hottest.map(|peak| (component.title.clone(), peak)));
            }
            let parts = component.parts().filter(|part| self.is_graphed(part.key));
            peaks.extend(parts.filter_map(|part| Some((component.name_of(&part), peak(part.temp?)?))));
        }

        let fahrenheit = self.config.fahrenheit;
        let mut thresholds: Vec<Threshold> = Vec::new();
        for (name, (celsius, limit)) in peaks {
            let (at, what, color) = if celsius >= limit.max - LIMIT_MARGIN {
                (limit.max, Self::format_limit(fahrenheit, limit), RED)
            } else if celsius >= limit.warn - LIMIT_MARGIN {
                (limit.warn, format!("warning {}", self.temp(limit.warn)), AMBER)
            } else {
                continue;
            };
            let value = Self::degrees(fahrenheit, at);
            // Sensors of one part mostly share theirs.
            if !thresholds.iter().any(|threshold| threshold.value == value) {
                thresholds.push(Threshold { name: format!("{name} {what}"), value, color });
            }
        }
        thresholds
    }

    /// Power makes the graph taller instead of taking room from the rest of it.
    fn plot_height(&self, monitor: &Monitor) -> f32 {
        let metrics = &self.config.metrics;
        let others = metrics.avg || metrics.high || metrics.usage;
        let extra = metrics.power && others && known_power(monitor).is_some();
        GRAPH_PLOT_H + if extra { graph::EXTRA_LANE_H } else { 0.0 }
    }

    /// The buttons for the kinds of line, over the plot or else the hint in its place.
    fn graph_panel(&mut self, ui: &mut Ui, grid: &Grid, monitor: &Monitor, hint: Option<&str>) {
        let (controls, _) = ui.allocate_exact_size(vec2(grid.width, GRAPH_CONTROLS_H), Sense::hover());
        ui.painter().rect_filled(controls, 0.0, WELL);
        let mut x = controls.left() + 12.0;
        for measure in Measure::ALL.into_iter().filter(|measure| *measure != Measure::Power || known_power(monitor).is_some()) {
            let metrics = &mut self.config.metrics;
            let on = match measure {
                Measure::Avg => &mut metrics.avg,
                Measure::Hot => &mut metrics.high,
                Measure::Usage => &mut metrics.usage,
                Measure::Power => &mut metrics.power,
            };
            let width = 40.0 + text_width(ui, measure.title(), &strong(SMALL));
            let rect = Rect::from_min_size(pos2(x, controls.bottom() - 30.0), vec2(width, 26.0));
            if graph::measure_button(ui, rect, measure, *on) {
                *on = !*on;
            }
            x += width + 4.0;
        }

        if let Some(hint) = hint {
            let (rect, _) = ui.allocate_exact_size(vec2(grid.width, GRAPH_TIP_H), Sense::hover());
            Self::graph_note(ui, grid, rect, hint, rect.right() - 12.0);
            return;
        }
        let (rect, _) = ui.allocate_exact_size(vec2(grid.width, self.plot_height(monitor)), Sense::hover());
        ui.painter().rect_filled(rect, 0.0, WELL);
        let seconds = self.config.window_seconds.max(LEAST_GRAPH_SECONDS);
        let plot = Plot {
            lines: self.graph_lines(monitor, seconds, rect.width() as usize),
            thresholds: self.graph_thresholds(monitor, seconds),
            labels: self.config.graph_labels,
            fahrenheit: self.config.fahrenheit,
            seconds,
            pointed: self.pointed.as_deref().filter(|key| self.is_graphed(key)),
        };
        graph::draw(ui, rect, &plot);
    }

    /// How to choose what the graph shows, until the user dismisses it.
    fn graph_tip(&mut self, ui: &mut Ui, grid: &Grid) {
        let (rect, _) = ui.allocate_exact_size(vec2(grid.width, GRAPH_TIP_H), Sense::hover());
        let close = Rect::from_center_size(pos2(rect.right() - 22.0, rect.center().y - 3.0), Vec2::splat(24.0));
        let text = "Click the circle at the end of a row to put it on the graph or take it off.";
        Self::graph_note(ui, grid, rect, text, close.left() - 8.0);
        if icon_button(ui, close, icon::CLOSE, 9.0, None, "Hide this tip") {
            self.config.graph_tip_dismissed = true;
        }
    }

    /// A line of help in the graph's area, up to `end`.
    fn graph_note(ui: &Ui, grid: &Grid, rect: Rect, text: &str, end: f32) {
        ui.painter().rect_filled(rect, 0.0, WELL);
        read_out(ui, rect.with_max_x(end), "graph note", text);
        let left = pos2(rect.left() + grid.size.name, baseline(rect.center().y - 3.0, SMALL));
        fitted(ui, left, text, body(SMALL), MUTED, end - left.x);
    }

    fn resize_to(&mut self, ctx: &Context, size: Vec2) {
        let zoom = ctx.zoom_factor();
        if (size, zoom) != (self.requested_size, self.drawn_zoom) {
            (self.requested_size, self.drawn_zoom) = (size, zoom);
            self.stay_on_screen(ctx, size);
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        }
    }

    /// Keeps the zoom within what fits `screen`, given in points as they are without zoom.
    /// Only looks when the app starts and when the zoom changes: following the window from
    /// screen to screen could resize it back onto the one it came from.
    fn limit_zoom(&mut self, ctx: &Context, screen: Option<Vec2>) {
        if let Some(screen) = screen {
            let most = ((screen - Vec2::splat(SCREEN_MARGIN)) / LEAST_ROOM).min_elem() * 100.0;
            // Never less than it is without zoom.
            self.most_zoom = (most as u32 / ZOOM_STEP * ZOOM_STEP).clamp(100, MOST_ZOOM);
        }
        self.config.zoom = self.config.zoom.clamp(LEAST_ZOOM, self.most_zoom);
        ctx.set_zoom_factor(zoom_factor(&self.config));
    }

    fn zoom_with_keyboard(&mut self, ctx: &Context) {
        let pressed = |shortcut| ctx.input_mut(|input| input.consume_shortcut(shortcut));
        // On many keyboards + is Shift and =, so that works without Shift too.
        if pressed(&ZOOM_IN) || pressed(&ZOOM_IN_SECONDARY) {
            self.config.zoom += ZOOM_STEP;
        }
        if pressed(&ZOOM_OUT) {
            self.config.zoom -= ZOOM_STEP;
        }
        if pressed(&ZOOM_RESET) {
            self.config.zoom = 100;
        }
    }

    /// Moves the window over when growing would push it off its screen, as it would in
    /// a corner, and back to where the user had it once it fits there again.
    fn stay_on_screen(&mut self, ctx: &Context, size: Vec2) {
        // In the pixels that Windows places windows by.
        let Some(Place { window, screen }) = self.place else { return };
        let scale = ctx.pixels_per_point();
        let near = |a: Pos2, b: Pos2| a.distance(b) < 2.0;
        let moved = self.config.moved.map(|places| places.map(Pos2::from));
        let home = moved.filter(|[_, there]| near(*there, window.min)).map_or(window.min, |[home, _]| home);
        // One left hanging over an edge is there on purpose.
        let within = screen.expand(1.0).contains_rect(window);
        let target = if within { home.min(screen.max - size * scale).max(screen.min).round() } else { window.min };
        self.config.moved = (!near(target, home)).then(|| [home.into(), target.into()]);
        if !near(target, window.min) {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(target / scale));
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
        let zoom = self.config.zoom;
        self.zoom_with_keyboard(&ctx);

        let compact = self.config.compact;
        let settings = self.settings_open && !compact;
        let graph = self.config.graph_open && !compact && !settings;
        let hint = if graph { self.graph_hint(&monitor) } else { None };
        // The hint says as much.
        let tip = graph && hint.is_none() && !self.config.graph_tip_dismissed;
        let grid = Grid::new(&self.config);
        // The window cuts off what reaches past it, so help wraps to stay inside.
        ctx.global_style_mut(|style| style.spacing.tooltip_width = grid.width - 28.0);
        self.pointed = None;

        let mut history_pressed = false;

        // One about the sensors and one about updates at most, so that neither hides the other.
        let sensors = sensor_notice(&monitor).filter(|notice| !notice.is_among(&self.config.dismissed));
        let notices = [sensors, update_notice(&monitor, self.just_updated)];
        let items = if settings { Vec::new() } else { self.items(&monitor) };
        let table_h: f32 = items.iter().map(|item| item.height(&grid)).sum();
        let mut fixed: f32 = [
            grid.size.title_h + BOTTOM_PAD,
            NOTICE_H * notices.iter().flatten().count() as f32,
            if settings { 0.0 } else { grid.size.header_h },
            match (graph, hint) {
                (true, None) => GRAPH_CONTROLS_H + self.plot_height(&monitor),
                (true, Some(_)) => GRAPH_CONTROLS_H + GRAPH_TIP_H,
                (false, _) => 0.0,
            },
            if tip { GRAPH_TIP_H } else { 0.0 },
        ]
        .iter()
        .sum();
        // Measured before this frame, so by the zoom of the last one.
        let screen = ctx.input(|i| i.viewport().monitor_size).map(|size| size * self.drawn_zoom);
        let first_frame = self.requested_size == Vec2::ZERO;
        let room = ((screen.map_or(1000.0, |size| size.y) - SCREEN_MARGIN) / ctx.zoom_factor() - fixed).max(grid.size.row_h);
        let visible_table_h = table_h.min(room);

        self.title_bar(ui, &grid);
        // The notices and the settings can offer the same thing, so each has its own IDs.
        for (index, notice) in notices.into_iter().enumerate() {
            if let Some(notice) = notice {
                ui.push_id(("notice", index), |ui| self.notice(ui, &grid, notice));
            }
        }
        if settings {
            // Settings take the whole window, in place of the table and graph.
            let area = ScrollArea::vertical().id_salt("settings").max_height(room).auto_shrink([false, true]);
            fixed += area.show(ui, |ui| self.settings_panel(ui, &grid, &monitor)).inner.min(room);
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
                self.graph_panel(ui, &grid, &monitor, hint);
            }
            if tip {
                self.graph_tip(ui, &grid);
            }
        }
        drop(items);

        if history_pressed {
            match self.cleared.take() {
                Some((_, history, before)) => {
                    monitor.history.restore(history);
                    self.config.cleared = before;
                }
                None => {
                    let before = self.config.cleared.replace(Moment::now().number());
                    self.cleared = Some((Instant::now(), monitor.history.clear(), before));
                }
            }
            // Or what was saved until then would be back after a restart.
            monitor.cleared = self.config.cleared;
        }
        // The next frame is the first with another zoom.
        if first_frame || self.config.zoom != zoom {
            self.limit_zoom(&ctx, screen);
        }
        self.resize_to(&ctx, vec2(grid.width, (fixed + visible_table_h).ceil()));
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

    /// Writes changed settings, at most once a second. Unlike `ui`, this also runs
    /// while the window is minimised or hidden.
    fn logic(&mut self, _ctx: &Context, _frame: &mut eframe::Frame) {
        if self.config != self.saved && self.last_save.elapsed() > Duration::from_secs(1) {
            self.save();
        }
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
        self.monitor.lock().unwrap().recorder.close();
        record::store(&self.monitor);
        // Removes the icon now: one left behind lingers until the mouse passes over it.
        self.tray = None;
    }
}

/// What the PC draws, once a reading has come in.
fn known_power(monitor: &Monitor) -> Option<&Power> {
    monitor.power.as_ref().filter(|power| monitor.history.series(power.total).has_data())
}

/// A message across the top of the window, and the button that deals with it.
struct Notice {
    /// The same thing in fewer and fewer words. The first that fits is shown.
    wordings: Vec<String>,
    action: Option<(&'static str, Command)>,
    /// Something is wrong, rather than under way or on offer.
    problem: bool,
    closes: Closes,
}

/// Whether the user can close a notice, and what that means.
#[derive(Clone, Copy, PartialEq)]
enum Closes {
    /// It goes once what it says is over.
    Never,
    /// News, which pressing its button deals with as well.
    WhenSeen,
    /// They know, and can live with it. The settings go on saying it. Comes with its
    /// name in `Config::dismissed`.
    ForGood(&'static str),
}

impl Closes {
    fn label(self) -> &'static str {
        match self {
            // That goes for the prompt at every start as well.
            Closes::ForGood(config::NO_ACCESS) => "Don't ask again",
            Closes::ForGood(_) => "Don't show again",
            _ => "Dismiss",
        }
    }
}

impl Notice {
    fn new(problem: bool, wordings: &[&str], action: Option<(&'static str, Command)>) -> Self {
        let wordings = wordings.iter().map(|&wording| wording.to_owned()).collect();
        Self { wordings, action, problem, closes: Closes::Never }
    }

    fn is_among(&self, dismissed: &[String]) -> bool {
        matches!(self.closes, Closes::ForGood(key) if config::contains(dismissed, key))
    }
}

/// What stands between the user and their readings, and what to do about it.
fn sensor_notice(monitor: &Monitor) -> Option<Notice> {
    let lacks = |key, wordings: &[&str], action| {
        Some(Notice { closes: Closes::ForGood(key), ..Notice::new(true, wordings, Some(action)) })
    };
    match &monitor.link {
        Link::Starting => Some(Notice::new(false, &["Starting sensors…"], None)),
        Link::AwaitingConsent => {
            Some(Notice::new(false, &["Waiting for the Windows permission prompt…", "Waiting for permission…"], None))
        }
        Link::Lost(reason) => Some(Notice::new(true, &[reason, "No readings"], Some(("Reconnect", Command::Connect)))),
        Link::Connected { elevated: false } => {
            let wordings = [
                "CPU, RAM and board temperatures need admin access",
                "Some temperatures need admin access",
                "Needs admin access",
                "Needs admin",
            ];
            lacks(config::NO_ACCESS, &wordings, ("Grant access", Command::Connect))
        }
        Link::Connected { elevated: true } => {
            let get = ("Get PawnIO", Command::OpenDriverPage);
            match monitor.pawnio {
                PawnIo::Missing => {
                    let wordings = [
                        "CPU, RAM and board temperatures need the PawnIO driver",
                        "Some temperatures need the PawnIO driver",
                        "Needs PawnIO",
                        "No PawnIO",
                    ];
                    lacks(config::NO_DRIVER, &wordings, get)
                }
                PawnIo::Outdated => {
                    let wordings = [
                        "CPU, RAM and board temperatures need a newer PawnIO",
                        "Some temperatures need a newer PawnIO",
                        "PawnIO is too old",
                        "Old PawnIO",
                    ];
                    lacks(config::NO_DRIVER, &wordings, get)
                }
                PawnIo::Installed if monitor.components.is_empty() => Some(Notice::new(false, &["Reading sensors…"], None)),
                PawnIo::Installed if monitor.cpu_stays_blank() => {
                    let wordings = ["No CPU temperature is coming in", "No CPU temperature", "No CPU temp"];
                    lacks(config::NO_CPU_TEMPERATURE, &wordings, ("What helps", Command::OpenHelp))
                }
                PawnIo::Installed => None,
            }
        }
    }
}

/// An update to install, or else the one that was, until its news is opened or closed.
fn update_notice(monitor: &Monitor, just_updated: bool) -> Option<Notice> {
    match &monitor.update {
        UpdateState::Ready(new) => {
            let wordings = [&format!("Version {new} is ready to install"), &format!("Update {new} ready"), "Update ready"];
            Some(Notice::new(false, &wordings, Some(("Install", Command::InstallUpdate))))
        }
        UpdateState::Installing(new) => Some(Notice::new(false, &[&format!("Installing {new}…")], None)),
        _ if just_updated => {
            let new = update::CURRENT_VERSION;
            let wordings = [&format!("Updated to version {new}"), &format!("Updated to {new}"), "Updated"];
            let news = Some(("What's new", Command::OpenReleaseNotes));
            Some(Notice { closes: Closes::WhenSeen, ..Notice::new(false, &wordings, news) })
        }
        _ => None,
    }
}

#[path = "app_power.rs"]
mod power;

#[path = "app_table.rs"]
mod table;

#[path = "app_settings.rs"]
mod settings;

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
