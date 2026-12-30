//! Runs the real widget code headlessly, clicking it the way a user would.

use std::sync::mpsc::{Receiver, channel};

use eframe::egui::accesskit::{Action, ActionRequest, Node, NodeId, TreeId};
use eframe::egui::output::OutputEvent;
use eframe::egui::{Event, Modifiers, PointerButton, RawInput, Shape, ViewportId};

use super::table::{Item, extra_values, frequency};
use super::*;
use crate::day::Moment;
use crate::topology::{L3Domain, Topology};

const SCHEMA: &[u8] = include_bytes!("../tests/fixtures/schema.json");

/// Window widths with the default columns: Avg, Hot and Max.
const WIDTH: f32 = 524.0;
const COMPACT_WIDTH: f32 = 298.0;
const LIVE: u32 = 1;
const NO_LINES: config::Metrics = config::Metrics { high: false, avg: false, usage: false, power: false };
/// Every temperature sensor of the CPU, as they read while the driver is blocked.
const NO_CPU: [(&str, f32); 5] = [
    ("/amdcpu/0/temperature/2", 0.0),
    ("/amdcpu/0/temperature/3", 0.0),
    ("/amdcpu/0/temperature/4", 0.0),
    ("/amdcpu/0/temperature/5", 0.0),
    ("/amdcpu/0/temperature/6", 0.0),
];

/// Which of Hot, Max, Cool and Min to show.
fn shown(hot: bool, max: bool, cool: bool, min: bool) -> config::Columns {
    config::Columns { hot, max, cool, min }
}

fn keys(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|key| key.to_string()).collect()
}

/// One sample in which every sensor reads the same, but for the limits that some report.
fn sample(value: f32) -> Vec<u8> {
    sample_with(value, &[])
}

/// The same, with sensors by their ID that read something else.
fn sample_with(value: f32, others: &[(&str, f32)]) -> Vec<u8> {
    let schema: serde_json::Value = serde_json::from_slice(SCHEMA).unwrap();
    let read = |sensor: &serde_json::Value| match sensor["name"].as_str().unwrap() {
        "Thermal Sensor High Limit" => 55.0,
        "Thermal Sensor Critical High Limit" => 85.0,
        "Warning Temperature" => 84.0,
        "Critical Temperature" => 89.0,
        _ => others.iter().find(|(id, _)| sensor["id"] == *id).map_or(value, |(_, other)| *other),
    };
    let values: Vec<f32> = schema["sensors"].as_array().unwrap().iter().map(read).collect();
    serde_json::json!({ "t": "values", "v": values }).to_string().into_bytes()
}

/// Text, and the part of it left visible by its clip rect, as when a scroll area hides rows.
fn collect_text(shape: &Shape, clip: Rect, into: &mut Vec<(String, Rect)>) {
    match shape {
        // A copy in one colour is only the edge around a text.
        Shape::Text(text) if text.override_text_color.is_none() => {
            let shown = text.visual_bounding_rect().intersect(clip);
            if shown.is_positive() {
                into.push((text.galley.text().to_owned(), shown));
            }
        }
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect_text(shape, clip, into)),
        _ => {}
    }
}

/// The same sample for long enough to be warned about.
fn lasting(monitor: &mut Monitor, sample: &[u8]) {
    (0..10).for_each(|_| monitor.ingest(sample));
}

struct Harness {
    ctx: Context,
    app: ThermalEye,
    inbox: Receiver<Command>,
    monitor: Arc<Mutex<Monitor>>,
    commands: Vec<ViewportCommand>,
    copied: Vec<String>,
    /// Names of the controls that got the keyboard focus.
    focused: Vec<String>,
    /// What a screen reader finds in the window: each thing's role and words.
    spoken: Vec<(NodeId, Role, String)>,
    /// Every piece of text drawn in the last frame, and where.
    drawn: Vec<(String, Rect)>,
    screen_height: f32,
    seconds: f64,
}

impl Harness {
    /// Healthy, with five samples of every sensor at 45.
    fn new(config: Config) -> Self {
        let topology = Topology {
            cores: (0..16).map(|core| vec![core * 2, core * 2 + 1]).collect(),
            l3: vec![
                L3Domain { processors: (0..16).collect(), size_mb: 96 },
                L3Domain { processors: (16..32).collect(), size_mb: 32 },
            ],
        };
        let mut monitor = Monitor::new(topology);
        monitor.ingest(SCHEMA);
        (0..5).for_each(|_| monitor.ingest(&sample(45.0)));
        monitor.link = Link::Connected { elevated: true };

        let ctx = Context::default();
        install_fonts(&ctx);
        ctx.run_ui(RawInput::default(), |_| {}).textures_delta.clear();
        let monitor = Arc::new(Mutex::new(monitor));
        let (sender, inbox) = channel();
        let app = ThermalEye::new(&ctx, monitor.clone(), sender, config);
        let mut harness = Self {
            ctx,
            app,
            inbox,
            monitor,
            commands: Vec::new(),
            copied: Vec::new(),
            focused: Vec::new(),
            spoken: Vec::new(),
            drawn: Vec::new(),
            screen_height: 1400.0,
            seconds: 0.0,
        };
        harness.frame(Vec::new());
        harness.frame(Vec::new());
        harness
    }

    fn frame(&mut self, events: Vec<Event>) {
        // The window as last sized, or room to spare before the first frame.
        let width = if self.width() > 0.0 { self.width() } else { 800.0 };
        self.seconds += 1.0 / 60.0;
        // As in the app, a new zoom only shows in the input of the frame after.
        let zoom = self.ctx.zoom_factor();
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, self.screen_height / zoom))),
            time: Some(self.seconds),
            events,
            ..Default::default()
        };
        let info = input.viewports.entry(ViewportId::ROOT).or_default();
        info.monitor_size = Some(vec2(2560.0, self.screen_height) / zoom);

        let app = &mut self.app;
        let mut output = self.ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        self.drawn.clear();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, clipped.clip_rect, &mut self.drawn);
        }
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.copied.push(text.clone());
            }
        }
        for event in &output.platform_output.events {
            if let OutputEvent::FocusGained(info) = event {
                self.focused.push(info.label.clone().unwrap_or_default());
            }
        }
        if let Some(update) = &output.platform_output.accesskit_update {
            let words = |node: &Node| node.label().or(node.value()).unwrap_or_default().to_owned();
            self.spoken = update.nodes.iter().map(|(id, node)| (*id, node.role(), words(node))).collect();
        }
        if let Some(viewport) = output.viewport_output.get(&ViewportId::ROOT) {
            self.commands.extend(viewport.commands.iter().cloned());
        }
    }

    /// Changes something about the PC, as the helper or updater would.
    fn after(&mut self, change: impl FnOnce(&mut Monitor)) {
        change(&mut self.monitor.lock().unwrap());
        self.frame(Vec::new());
    }

    /// Asks for something the way a screen reader does, which need not be a click.
    fn ask(&mut self, words: &str, action: Action) {
        let (target_node, ..) = *self.spoken.iter().find(|(.., spoken)| spoken.starts_with(words)).expect("not found");
        let request = ActionRequest { action, target_tree: TreeId::ROOT, target_node, data: None };
        self.frame(vec![Event::AccessKitActionRequest(request)]);
    }

    fn press(&mut self, pos: Pos2, pressed: bool) {
        self.frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }

    fn click(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        self.press(pos, true);
        self.press(pos, false);
        // One frame to ask for the new size, and one to draw at it.
        (0..2).for_each(|_| self.frame(Vec::new()));
    }

    /// Clicks the first of this text on screen.
    fn click_text(&mut self, text: &str) {
        self.click(self.find(text).center());
    }

    fn click_icon(&mut self, icon: char) {
        self.click_text(&icon.to_string());
    }

    fn key(&mut self, key: Key) {
        self.key_with(key, Modifiers::NONE);
    }

    fn key_with(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
    }

    /// Presses Ctrl and a key, and waits for the window to follow.
    fn ctrl(&mut self, key: Key) {
        self.key_with(key, Modifiers::CTRL | Modifiers::COMMAND);
        self.frame(Vec::new());
    }

    fn zoom(&self) -> (u32, f32) {
        (self.app.config.zoom, self.ctx.zoom_factor())
    }

    /// Rests the pointer somewhere, with tooltips set to appear at once.
    fn hover(&mut self, pos: Pos2) {
        self.ctx.global_style_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        // A click hides tooltips for a moment.
        self.seconds += 1.0;
        (0..4).for_each(|_| self.frame(vec![Event::PointerMoved(pos)]));
    }

    /// Where every piece of this text is, from the top down.
    fn all(&self, text: &str) -> Vec<Rect> {
        self.drawn.iter().filter(|(drawn, _)| drawn == text).map(|(_, rect)| *rect).collect()
    }

    fn find(&self, text: &str) -> Rect {
        self.all(text).first().copied().unwrap_or_else(|| panic!("{text:?} is not among {:?}", self.drawn))
    }

    fn shows(&self, text: &str) -> bool {
        !self.all(text).is_empty()
    }

    fn shows_part(&self, part: &str) -> bool {
        self.drawn.iter().any(|(text, _)| text.contains(part))
    }

    /// The circle at the end of the row with this name.
    fn dot(&self, name: &str) -> Pos2 {
        pos2(self.width() - FULL.margin / 2.0, self.find(name).center().y)
    }

    /// The middle of the temperature strip of the row with this name.
    fn strip(&self, name: &str) -> Pos2 {
        let (title, grid) = (self.find(name).center().y, Grid::new(&self.app.config));
        pos2(grid.strip.center(), title + grid.size.strips_y - grid.size.baseline + 5.0)
    }

    /// The middle of the graph's plot, above the tip if that shows.
    fn plot(&self) -> Rect {
        let tip = if self.app.config.graph_tip_dismissed { 0.0 } else { GRAPH_TIP_H };
        let bottom = self.height() - BOTTOM_PAD - tip;
        Rect::from_min_max(pos2(0.0, bottom - GRAPH_PLOT_H), pos2(self.width(), bottom))
    }

    /// The name and kind of every line on the graph.
    fn lines(&self) -> Vec<(String, Measure)> {
        let monitor = self.monitor.lock().unwrap();
        self.app.graph_lines(&monitor, 60, 100).into_iter().map(|line| (line.name, line.measure)).collect()
    }

    fn open_settings(&mut self) {
        self.click_icon(icon::SETTINGS);
        assert!(self.app.settings_open);
    }

    fn height(&self) -> f32 {
        self.app.requested_size.y
    }

    fn width(&self) -> f32 {
        self.app.requested_size.x
    }
}

// The title bar and the window.

#[test]
fn compact_mode_shrinks_the_window_and_can_be_left_again() {
    let mut widget = Harness::new(Config::default());
    let full = widget.height();

    widget.click_icon(icon::COMPACT);
    assert!(widget.app.config.compact);
    assert_eq!(widget.width(), COMPACT_WIDTH);
    assert!(widget.height() < full);

    widget.click_icon(icon::FULL);
    assert!(!widget.app.config.compact);
    assert_eq!((widget.width(), widget.height()), (WIDTH, full));
}

#[test]
fn pin_minimise_and_close_reach_the_window() {
    let mut widget = Harness::new(Config::default());
    widget.click_icon(icon::PIN);
    assert!(widget.app.config.always_on_top && widget.shows(&icon::PINNED.to_string()));
    widget.click_icon(icon::MINIMIZE);
    widget.click_icon(icon::CLOSE);
    for wanted in
        [ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop), ViewportCommand::Minimized(true), ViewportCommand::Close]
    {
        assert!(widget.commands.contains(&wanted), "{wanted:?} was not sent");
    }
}

#[test]
fn dragging_the_title_bar_moves_the_window() {
    let mut widget = Harness::new(Config::default());
    let (start, end) = (pos2(200.0, 20.0), pos2(240.0, 24.0));
    widget.frame(vec![Event::PointerMoved(start)]);
    widget.press(start, true);
    widget.frame(vec![Event::PointerMoved(end)]);
    widget.frame(vec![Event::PointerMoved(end)]);
    assert!(widget.commands.contains(&ViewportCommand::StartDrag));
}

#[test]
fn the_window_opens_at_the_height_it_will_have() {
    assert_eq!(Harness::new(Config::default()).height(), INITIAL_HEIGHT);
}

/// A screen of 1000 × 800 with a taskbar, and the window somewhere on it.
fn placed(widget: &Harness, left: f32, top: f32) -> Option<Place> {
    let window = Rect::from_min_size(pos2(left, top), widget.app.requested_size);
    Some(Place { window, screen: Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 760.0)) })
}

#[test]
fn a_window_in_a_corner_makes_room_to_grow_and_goes_back() {
    let mut widget = Harness::new(Config { compact: true, ..Config::default() });
    let corner = pos2(1000.0 - COMPACT_WIDTH, 760.0 - widget.height());
    widget.app.place = placed(&widget, corner.x, corner.y);
    widget.click_icon(icon::FULL);
    let moved = pos2(1000.0 - WIDTH, 760.0 - widget.height());
    assert!(widget.commands.contains(&ViewportCommand::OuterPosition(moved)));

    widget.app.place = placed(&widget, moved.x, moved.y);
    widget.commands.clear();
    widget.click_icon(icon::COMPACT);
    assert!(widget.commands.contains(&ViewportCommand::OuterPosition(corner)));
}

#[test]
fn a_window_that_made_room_still_goes_back_after_a_restart() {
    let mut widget = Harness::new(Config::default());
    let corner = pos2(1000.0 - WIDTH, 760.0 - INITIAL_HEIGHT);
    widget.app.place = placed(&widget, corner.x, corner.y);
    widget.click_icon(icon::GRAPH);
    let moved = pos2(corner.x, 760.0 - widget.height());

    let mut widget = Harness::new(widget.app.config.clone());
    widget.app.place = placed(&widget, moved.x, moved.y);
    widget.click_icon(icon::GRAPH);
    assert!(widget.commands.contains(&ViewportCommand::OuterPosition(corner)));
}

#[test]
fn a_window_moved_since_it_grew_stays_where_it_is() {
    let mut widget = Harness::new(Config::default());
    widget.app.place = placed(&widget, 400.0, 760.0 - INITIAL_HEIGHT);
    widget.click_icon(icon::GRAPH);
    widget.app.place = placed(&widget, 100.0, 20.0);
    widget.commands.clear();
    widget.click_icon(icon::GRAPH);
    assert!(!widget.commands.iter().any(|command| matches!(command, ViewportCommand::OuterPosition(_))));
}

#[test]
fn a_window_left_hanging_over_an_edge_is_not_pulled_in() {
    let mut widget = Harness::new(Config::default());
    widget.app.place = placed(&widget, 900.0, 100.0);
    widget.click_icon(icon::GRAPH);
    assert!(!widget.commands.iter().any(|command| matches!(command, ViewportCommand::OuterPosition(_))));
}

#[test]
fn a_tall_window_is_capped_to_the_screen_and_scrolls() {
    let expanded = keys(&["cpu", "gpu0", "ram", "storage", "system"]);
    let mut widget = Harness::new(Config { expanded, graph_open: true, ..Config::default() });
    widget.screen_height = 800.0;
    widget.frame(Vec::new());
    assert!(widget.height() <= 800.0 - SCREEN_MARGIN);
}

#[test]
fn ctrl_with_plus_minus_and_zero_zooms_the_whole_window() {
    let mut widget = Harness::new(Config::default());
    let size = widget.app.requested_size;
    for (key, percent) in
        [(Key::Plus, 110), (Key::Equals, 120), (Key::Minus, 110), (Key::Num0, 100), (Key::Minus, 90), (Key::Num0, 100)]
    {
        widget.commands.clear();
        widget.ctrl(key);
        assert_eq!(widget.zoom(), (percent, percent as f32 / 100.0));
        // The same size in points, asked for again now that points are larger.
        assert_eq!(widget.commands, [ViewportCommand::InnerSize(size)], "at {percent}%");
    }
    widget.key(Key::Plus);
    assert_eq!(widget.zoom().0, 100, "not without Ctrl");
}

#[test]
fn zoom_works_in_the_compact_view_and_is_kept() {
    let mut widget = Harness::new(Config { compact: true, ..Config::default() });
    widget.ctrl(Key::Plus);
    let mut widget = Harness::new(widget.app.config.clone());
    assert_eq!(widget.zoom(), (110, 1.1));
    widget.click_icon(icon::FULL);
    assert_eq!(widget.zoom(), (110, 1.1));
}

#[test]
fn zoom_stops_where_the_full_view_would_not_fit_the_screen() {
    let expanded = keys(&["cpu", "gpu0", "ram", "storage", "system"]);
    for screen_height in [600.0, 800.0, 1080.0, 1400.0, 2160.0] {
        let mut widget = Harness::new(Config { expanded: expanded.clone(), graph_open: true, ..Config::default() });
        widget.screen_height = screen_height;
        // As tall as it gets: two notices, and a graph with power.
        widget.app.config.metrics.power = true;
        widget.after(|monitor| {
            monitor.pawnio = PawnIo::Missing;
            monitor.update = UpdateState::Ready("10.10.10".into());
        });
        (0..40).for_each(|_| widget.ctrl(Key::Plus));
        let (percent, factor) = widget.zoom();
        assert!((100..=MOST_ZOOM).contains(&percent));
        for settings in [false, true] {
            widget.app.settings_open = settings;
            (0..3).for_each(|_| widget.frame(Vec::new()));
            let height = widget.height() * factor;
            // On the smallest screens it doesn't fit without zoom either.
            assert!(percent == 100 || height <= screen_height - SCREEN_MARGIN + factor, "{height} of {screen_height}");
        }
        (0..40).for_each(|_| widget.ctrl(Key::Minus));
        assert_eq!(widget.zoom().0, LEAST_ZOOM);
    }
}

#[test]
fn a_zoom_that_no_longer_fits_is_brought_back() {
    for (zoom, most) in [(0, LEAST_ZOOM), (100, 100), (250, 240), (u32::MAX, 240)] {
        assert_eq!(Harness::new(Config { zoom, ..Config::default() }).zoom(), (most, most as f32 / 100.0));
    }
}

#[test]
fn a_window_in_a_corner_makes_room_for_zoom_and_goes_back() {
    let mut widget = Harness::new(Config::default());
    let corner = pos2(1000.0 - WIDTH, 760.0 - INITIAL_HEIGHT);
    widget.app.place = placed(&widget, corner.x, corner.y);
    widget.ctrl(Key::Plus);
    let size = widget.app.requested_size * 1.1;
    let moved = (pos2(1000.0, 760.0) - size).round();
    assert!(widget.commands.contains(&ViewportCommand::OuterPosition(moved / 1.1)));

    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 760.0));
    widget.app.place = Some(Place { window: Rect::from_min_size(moved, size), screen });
    widget.commands.clear();
    widget.ctrl(Key::Num0);
    assert!(widget.commands.contains(&ViewportCommand::OuterPosition(corner)));
}

#[test]
fn the_title_clears_the_buttons_at_every_width() {
    for compact in [false, true] {
        for (hot, max, cool, min) in COLUMN_SETS {
            let widget = Harness::new(Config { compact, columns: shown(hot, max, cool, min), ..Config::default() });
            let button = widget.find(&if compact { icon::FULL } else { icon::GRAPH }.to_string());
            let title = widget.find(window::TITLE).right();
            assert!(
                title + 6.0 <= button.center().x - 14.0,
                "columns {hot} {max} {cool} {min}: the title runs under the buttons"
            );
        }
    }
}

#[test]
fn bundled_images_decode_with_the_expected_shape() {
    let mark = logo::decode(logo::MARK);
    assert!(mark.width > mark.height, "the title bar mark is wide");
    assert!(mark.rgba.chunks_exact(4).any(|pixel| pixel[3] == 0), "the mark has no background");

    let icon = logo::decode(logo::ICON);
    assert_eq!((icon.width, icon.height), (256, 256));
}

// The keyboard and screen readers.

#[test]
fn tab_goes_through_every_control_and_each_has_a_name() {
    let mut widget = Harness::new(Config { graph_open: true, ..Config::default() });
    (0..30).for_each(|_| widget.key(Key::Tab));
    let bar = ["Graph", "Compact view", "Keep on top", "Settings", "Minimise", "Close"];
    let spans = ["Live", "1m", "5m", "15m", "1h", "6h", "24h", "Clear the history"];
    let rows = [
        "CPU, average 45°, hottest 45°, usage 45%",
        "CPU on the graph",
        "GPU, average 45°, hottest 45°, usage 45%",
        "GPU on the graph",
        "RAM, average 45°, hottest 45°, usage 45%",
        "RAM on the graph",
        "Storage, average 45°, hottest 45°, usage 45%",
        "Storage on the graph",
        "System, average 45°, hottest 45°",
        "System on the graph",
        "Power, CPU and GPU only, now 90 W, 0 Wh in the last 5m",
        "Power on the graph",
    ];
    let graph = ["Avg", "Hot", "Usage", "Power"];
    let expected: Vec<&str> = [&bar[..], &spans, &rows, &graph].concat();
    assert_eq!(widget.focused, expected);
}

#[test]
fn a_screen_reader_finds_the_readings_and_what_can_be_pressed() {
    let expanded = keys(&["cpu", "gpu0", "ram", "storage", "system"]);
    let mut widget = Harness::new(Config { expanded, graph_open: true, ..Config::default() });
    widget.ctx.enable_accesskit();
    widget.after(|monitor| monitor.link = Link::Connected { elevated: false });
    let finds = |widget: &Harness, words: &str| widget.spoken.iter().any(|(.., spoken)| spoken == words);
    for words in [
        "CPU, RAM and board temperatures need admin access",
        "Tctl, now 45°",
        "CCD1, now 45°, usage 45%",
        "Core 16, usage 45%, 45 MHz",
        "Package 45 W, Avg clock 45 MHz",
        "Space 0 / 45 GB used · 45 GB free",
        "Graph of the last 5m",
    ] {
        assert!(finds(&widget, words), "{words:?} is not among {:?}", widget.spoken);
    }

    widget.open_settings();
    for words in ["Sensor access Limited: not running as administrator", "Columns Avg always shows", "Start with Windows"] {
        assert!(finds(&widget, words), "{words:?} is not among {:?}", widget.spoken);
    }
    let pressable = [Role::Button, Role::CheckBox, Role::RadioButton, Role::Switch];
    let nameless = widget.spoken.iter().filter(|(_, role, words)| pressable.contains(role) && words.is_empty());
    assert_eq!(nameless.count(), 0);
}

#[test]
fn a_screen_reader_opens_and_closes_a_row() {
    let mut widget = Harness::new(Config::default());
    widget.ctx.enable_accesskit();
    widget.frame(Vec::new());
    widget.ask("GPU,", Action::Expand);
    assert_eq!(widget.app.config.expanded, ["gpu0"]);
    widget.ask("GPU,", Action::Collapse);
    assert!(widget.app.config.expanded.is_empty());
}

#[test]
fn enter_presses_what_tab_reached() {
    let mut widget = Harness::new(Config::default());
    widget.key(Key::Tab);
    widget.key(Key::Enter);
    assert!(widget.app.config.graph_open);
}

// The table.

#[test]
fn clicking_a_component_opens_and_closes_its_sensors() {
    let mut widget = Harness::new(Config::default());
    let closed = widget.height();

    widget.click_text("GPU");
    assert_eq!(widget.app.config.expanded, ["gpu0"]);
    assert!(widget.height() > closed, "the window grows to fit the sensors");

    widget.click_text("GPU");
    assert!(widget.app.config.expanded.is_empty());
    assert_eq!(widget.height(), closed);
}

#[test]
fn the_cpu_lists_every_core_under_its_die() {
    let widget = Harness::new(Config { expanded: keys(&["cpu"]), ..Config::default() });
    let monitor = widget.monitor.lock().unwrap();
    let mut seen = Vec::new();
    for item in widget.app.items(&monitor) {
        match item {
            Item::Sensor(sensor) if sensor.die => seen.push((sensor.row.label.clone(), 0)),
            Item::Cores(cores, _) => seen.last_mut().unwrap().1 += cores.len(),
            _ => {}
        }
    }
    assert_eq!(seen, [("CCD1".to_owned(), 8), ("CCD2".to_owned(), 8)]);
}

#[test]
fn a_core_shows_its_usage_clock_and_power() {
    let mut widget = Harness::new(Config { expanded: keys(&["cpu"]), ..Config::default() });
    assert_eq!(widget.all("45.0 W").len(), 16);
    widget.hover(widget.find("16").center());
    assert!(widget.shows("Core 16: 45 MHz\nBetween 45 MHz and 45 MHz in the last 5m"));
}

#[test]
fn cores_with_no_clock_or_power_take_less_room() {
    let config = Config { expanded: keys(&["cpu"]), ..Config::default() };
    let full = Harness::new(config.clone()).height();
    let mut widget = Harness::new(config);
    widget.after(|monitor| {
        let missing = monitor.history.id("nothing");
        for core in monitor.components[0].dies.iter_mut().flat_map(|die| &mut die.cores) {
            (core.clock, core.power) = (Some(missing), None);
        }
    });
    assert_eq!(widget.height(), full - 2.0 * 2.0 * 13.5);
    widget.hover(widget.find("16").center());
    assert!(widget.shows("Core 16"), "there is nothing to add to its name");
}

#[test]
fn live_leaves_the_lowest_and_highest_clock_out() {
    let mut widget = Harness::new(Config { window_seconds: LIVE, expanded: keys(&["cpu"]), ..Config::default() });
    widget.hover(widget.find("16").center());
    assert!(widget.shows("Core 16: 45 MHz"));
}

#[test]
fn the_span_selector_changes_the_window() {
    let mut widget = Harness::new(Config::default());
    for (name, seconds, _) in SPANS {
        widget.click_text(name);
        assert_eq!(widget.app.config.window_seconds, seconds);
    }
}

#[test]
fn usage_shows_the_latest_reading_not_the_span_average() {
    let mut widget = Harness::new(Config::default());
    widget.after(|monitor| monitor.ingest(&sample(90.0)));
    assert!(widget.shows("90%"), "five samples at 45% and one at 90% average to 52%");
}

#[test]
fn storage_usage_is_explained_as_activity_not_space() {
    let mut widget = Harness::new(Config::default());
    let usage = Grid::new(&widget.app.config).usage.center();
    widget.hover(pos2(usage, widget.strip("Storage").y));
    assert!(widget.shows("How busy the busiest drive is right now.\nOpen the row to see how full each one is"));
}

#[test]
fn each_drive_shows_its_used_and_free_space_under_it() {
    // Every sensor reads 45, so each drive has 45 GB in total and 45 GB free.
    let widget = Harness::new(Config { expanded: keys(&["storage"]), ..Config::default() });
    assert!(widget.shows("0 / 45 GB used · 45 GB free"));
}

#[test]
fn a_single_sensor_leaves_hot_and_cool_to_its_component() {
    let config = Config { expanded: keys(&["gpu0"]), columns: shown(true, true, true, true), ..Config::default() };
    let widget = Harness::new(config);
    let line = widget.find("Hot Spot").center().y;
    let readings = widget.drawn.iter().filter(|(text, rect)| text == "45°" && (rect.center().y - line).abs() < 4.0);
    assert_eq!(readings.count(), 3, "now, highest and lowest");
}

#[test]
fn stopped_fans_are_hidden_but_a_gpu_in_zero_rpm_mode_is_not() {
    let mut monitor = Monitor::new(Topology::default());
    monitor.link = Link::Connected { elevated: true };
    let id = monitor.history.id("fan");
    monitor.history.set(id, 0.0);
    monitor.history.commit();
    let reading = |label: &str| Extra::Reading { label: label.into(), series: id, unit: Unit::Rpm };
    let extras = [reading("Sys fan 3"), reading("Fan")];
    assert_eq!(extra_values(&monitor, &extras), [("Fan".to_owned(), "0 RPM".to_owned())]);
}

#[test]
fn frequencies_switch_units_at_a_gigahertz() {
    assert_eq!(frequency(5520.0), "5.52 GHz");
    assert_eq!(frequency(138.4), "138 MHz");
}

#[test]
fn temperatures_use_a_plain_degree_sign() {
    let widget = Harness::new(Config::default());
    assert_eq!(widget.app.temp(52.4).as_bytes(), [b'5', b'2', 0xC2, 0xB0]);
}

// Temperatures that need attention.

#[test]
fn hovering_a_strip_shows_the_peak_and_the_limits() {
    let mut widget = Harness::new(Config::default());
    widget.after(|monitor| {
        monitor.ingest(&sample(60.0));
        monitor.ingest(&sample(50.0));
    });
    widget.hover(widget.strip("CPU"));
    assert!(widget.shows("Closest to its limit: Tctl at 50°\nIn the last 5m: Tctl at 60°\nWarning from 85°, limit 95°"));
}

#[test]
fn the_limits_follow_the_temperature_unit() {
    let mut widget = Harness::new(Config { fahrenheit: true, window_seconds: LIVE, ..Config::default() });
    widget.hover(widget.strip("CPU"));
    assert!(widget.shows("Closest to its limit: Tctl at 113°\nWarning from 185°, limit 203°"));
}

#[test]
fn the_limits_only_appear_over_the_strip_and_beside_it() {
    let mut widget = Harness::new(Config::default());
    widget.hover(widget.find("CPU").center());
    assert!(!widget.shows_part("Warning from"));

    let strip = widget.strip("CPU");
    widget.hover(strip);
    let tooltip = widget.drawn.iter().find(|(text, _)| text.contains("Warning from")).expect("no tooltip").1;
    assert!(tooltip.top() > strip.y && tooltip.top() - strip.y < 40.0, "the tooltip is at {tooltip:?}, the strip at {strip:?}");
}

#[test]
fn the_limits_fit_the_narrowest_window() {
    let columns = shown(false, false, false, false);
    let mut widget = Harness::new(Config { compact: true, columns, ..Config::default() });
    // A typical limit takes the most words.
    widget.hover(widget.strip("Storage"));
    let help = widget.drawn.iter().find(|(text, _)| text.contains("as is usual for")).expect("no tooltip").1;
    assert!(help.right() < widget.width(), "cut off at {help:?}");
}

#[test]
fn clicking_a_strip_still_opens_the_row() {
    let mut widget = Harness::new(Config::default());
    widget.click(widget.strip("CPU"));
    assert_eq!(widget.app.config.expanded, ["cpu"]);
}

#[test]
fn the_sensor_in_trouble_is_named_in_place_of_the_model() {
    let mut widget = Harness::new(Config::default());
    assert!(widget.shows("Ryzen 9 9950X3D"));
    widget.after(|monitor| lasting(monitor, &sample(88.0)));
    assert!(widget.shows("Tctl at 88°, limit 95°") && !widget.shows("Ryzen 9 9950X3D"));
    assert!(widget.shows("Core at 88°, limit about 90°"), "not a figure that the graphics card gives");
}

#[test]
fn only_the_name_gives_way_when_a_warning_is_too_long() {
    let mut widget = Harness::new(Config::default());
    let hot = sample_with(45.0, &[("/hdd/1/temperature/0", 62.0)]);
    widget.after(|monitor| lasting(monitor, &hot));
    let (shown, area) =
        widget.drawn.iter().find(|(text, _)| text.ends_with("… at 62°, limit about 60°")).expect("no warning").clone();
    assert!(shown.starts_with("WDC WD"));
    widget.hover(area.center());
    assert!(widget.shows("WDC WD40EZRX-00SPEB0 at 62°, limit about 60°"));
}

#[test]
fn figures_take_the_colour_of_the_sensor_they_came_from() {
    let widget = Harness::new(Config::default());
    let mut monitor = widget.monitor.lock().unwrap();
    // Fine for the SSD, but too much for the hard disk.
    monitor.ingest(&sample_with(40.0, &[("/nvme/3/temperature/0", 70.0), ("/hdd/1/temperature/0", 62.0)]));
    let storage = monitor.components.iter().find(|component| component.key == "storage").unwrap();
    let figure = |reading| widget.app.figure(&monitor, reading, storage);
    assert_eq!(figure(Reading::Hot), (Some(70.0), Heat::Normal));
    assert_eq!(figure(Reading::Avg).1, Heat::Normal, "one of four drives");
    let closest = monitor.closest(storage, |id| monitor.latest(id)).unwrap();
    assert_eq!((closest.celsius, Heat::of(closest.closeness())), (62.0, Heat::Critical));
}

#[test]
fn the_compact_view_marks_a_hot_component_with_an_icon() {
    let mut widget = Harness::new(Config { compact: true, ..Config::default() });
    let warning = icon::WARNING.to_string();
    assert!(!widget.shows(&warning));
    widget.after(|monitor| lasting(monitor, &sample_with(45.0, &[("/amdcpu/0/temperature/2", 88.0)])));
    let mark = widget.find(&warning);
    assert!((mark.center().y - widget.find("CPU").center().y).abs() < 3.0, "the icon is beside the name");
    widget.hover(mark.center());
    assert!(widget.shows("Tctl at 88°, limit 95°"));
}

#[test]
fn readings_go_blank_once_nothing_comes_in_but_the_history_stays() {
    let mut widget = Harness::new(Config { expanded: keys(&["cpu"]), graph_open: true, ..Config::default() });
    let (height, shown) = (widget.height(), widget.all("45°").len());
    widget.after(|monitor| monitor.link = Link::Lost("The sensor helper stopped".into()));
    assert_eq!(widget.height(), height + NOTICE_H, "nothing else moves");
    assert!(!widget.shows("45%") && !widget.shows_part("45 MHz"));
    // Max, for the five components and the three sensors of the CPU.
    assert_eq!(widget.all("45°").len(), 8, "of {shown} while connected");
    assert_eq!(widget.lines().len(), 4, "the graph keeps its lines");
}

// Clearing the history.

#[test]
fn clearing_the_history_forgets_highs_until_undone() {
    let mut widget = Harness::new(Config { expanded: keys(&["cpu"]), ..Config::default() });
    widget.after(|monitor| {
        monitor.ingest(&sample(60.0));
        monitor.ingest(&sample(30.0));
    });
    assert!(widget.shows("60°"));
    let height = widget.height();
    widget.click_icon(icon::CLEAR);
    assert!(!widget.shows("60°") && widget.shows("30°"), "only what is current stays");
    assert_eq!(widget.height(), height, "and no row drops out");

    widget.after(|monitor| monitor.ingest(&sample(20.0)));
    widget.click_text("Undo");
    assert!(widget.shows("60°") && widget.shows("20°"));
    assert!(!widget.shows("Undo"));
}

#[test]
fn a_cleared_history_stays_away_after_a_restart_unless_undone() {
    let mut widget = Harness::new(Config { cleared: Some(5), ..Config::default() });
    let before = Moment::now().number();
    widget.click_icon(icon::CLEAR);
    assert!(widget.app.config.cleared.unwrap() >= before);
    assert_eq!(widget.monitor.lock().unwrap().cleared, widget.app.config.cleared);
    widget.click_text("Undo");
    assert_eq!((widget.app.config.cleared, widget.monitor.lock().unwrap().cleared), (Some(5), Some(5)));
}

#[test]
fn undo_is_only_offered_for_a_moment() {
    let mut widget = Harness::new(Config::default());
    widget.click_icon(icon::CLEAR);
    assert!(widget.shows("Undo"));
    widget.app.cleared.as_mut().unwrap().0 -= UNDO_TIME;
    widget.frame(Vec::new());
    assert!(!widget.shows("Undo") && widget.app.cleared.is_none());
}

// Shortened text.

#[test]
fn hovering_shortened_text_shows_all_of_it() {
    const LONG: &str = "A graphics card with an extremely long product name";
    let mut widget = Harness::new(Config::default());
    widget.after(|monitor| monitor.components[1].subtitle = LONG.into());
    assert!(!widget.shows(LONG), "shortened until hovered");

    widget.hover(widget.find("GPU").center());
    assert!(!widget.shows(LONG), "only over the text itself");
    widget.hover(widget.find("GPU").center() + vec2(0.0, 16.0));
    assert!(widget.shows(LONG));
}

#[test]
fn hovering_text_that_fits_adds_nothing() {
    let mut widget = Harness::new(Config::default());
    widget.hover(widget.find("RX 9070 XT").center());
    assert_eq!(widget.all("RX 9070 XT").len(), 1);
}

#[test]
fn a_shortened_sensor_name_also_shows_in_full() {
    const LONG: &str = "A drive with a really very long model name";
    let mut widget = Harness::new(Config { expanded: keys(&["storage"]), ..Config::default() });
    // Two drives of the same model.
    widget.after(|monitor| [0, 2].iter().for_each(|&row| monitor.components[3].rows[row].label = LONG.into()));
    let short: Vec<_> = widget.drawn.iter().filter(|(text, _)| text.starts_with("A drive")).cloned().collect();
    assert_eq!(short.len(), 2);
    for (text, rect) in short {
        assert!(text.ends_with('…'));
        widget.hover(rect.center());
        assert!(widget.shows(LONG));
    }
}

#[test]
fn a_second_sensor_of_a_drive_keeps_its_number_in_view() {
    let widget = Harness::new(Config { expanded: keys(&["storage"]), ..Config::default() });
    assert!(widget.shows("sensor 2"));
}

#[test]
fn a_drive_has_its_letter_in_view_wherever_it_is_named() {
    const DRIVE: &str = "t:/hdd/1/temperature/0";
    for (hot, max, cool, min) in COLUMN_SETS {
        for compact in [false, true] {
            let columns = shown(hot, max, cool, min);
            let expanded = keys(&["storage"]);
            let config = Config { compact, columns, expanded, graph_open: true, graphed: keys(&[DRIVE]), ..Config::default() };
            let mut widget = Harness::new(config);
            widget.after(|monitor| {
                monitor.set_letters(vec![('C', 3), ('D', 0), ('E', 1), ('F', 2)]);
                lasting(monitor, &sample_with(45.0, &[("/hdd/1/temperature/0", 62.0)]));
            });
            widget.frame(Vec::new());
            let case = format!("columns {hot} {max} {cool} {min}, compact {compact}");
            assert_tidy(&widget, &case);
            if !compact {
                for name in ["C: K", "D: A", "E: W", "F: W"] {
                    assert!(widget.drawn.iter().any(|(text, _)| text.starts_with(name)), "{name} with {case}");
                }
            }
        }
    }
}

#[test]
fn names_stop_short_of_the_temperatures() {
    let expanded = keys(&["cpu", "gpu0", "ram", "storage", "system"]);
    let mut widget = Harness::new(Config { expanded, ..Config::default() });
    widget.after(|monitor| {
        monitor.components[1].subtitle = "A graphics card with an extremely long product name".into();
        monitor.components[3].rows[1].label = "A drive with a really very long model name".into();
    });
    // Whatever starts at the left edge, except readings that run on across the row.
    let labels = ["Package", "Avg clock", "Power", "Clock", "VRAM", "Fan", "In use", "Space"];
    let names = widget.drawn.iter().filter(|(text, rect)| {
        (rect.left() - FULL.name).abs() < 3.0 && text.chars().any(char::is_alphabetic) && !labels.contains(&text.as_str())
    });
    let mut count = 0;
    for (text, rect) in names {
        assert!(rect.right() <= FULL.temps - 9.5, "{text:?} ends at {}", rect.right());
        count += 1;
    }
    assert!(count > 20, "only {count} names");
}

#[test]
fn fit_text_only_shortens_what_does_not_fit() {
    let widget = Harness::new(Config::default());
    let mut output = widget.ctx.run_ui(Default::default(), |ui| {
        let font = body(11.0);
        assert_eq!(fit_text(ui, "RX 9070 XT", &font, 160.0), "RX 9070 XT");
        let long = "2 × A-DATA AX5U6000C3032G-BLABK";
        let shown = fit_text(ui, long, &font, 120.0);
        assert!(shown.ends_with('…') && shown.len() < long.len());
        assert!(text_width(ui, &shown, &font) <= 120.0);
        let one_more = format!("{}…", long.chars().take(shown.chars().count()).collect::<String>().trim_end());
        assert!(text_width(ui, &one_more, &font) > 120.0, "{shown:?} could have kept another character");
    });
    output.textures_delta.clear();
}

// The columns.

/// The column titles shown, in order.
fn titles(widget: &Harness) -> Vec<&'static str> {
    Reading::ALL.map(Reading::title).into_iter().filter(|title| widget.shows(title)).collect()
}

#[test]
fn the_default_widths_show_every_column() {
    assert_eq!(window_width(&Config::default()), WIDTH);
    assert_eq!(window_width(&Config { compact: true, ..Config::default() }), COMPACT_WIDTH);
}

#[test]
fn the_defaults_show_avg_hot_and_max() {
    assert_eq!(titles(&Harness::new(Config::default())), ["Avg", "Hot", "Max"]);
}

#[test]
fn max_and_min_show_in_every_span_but_live() {
    for compact in [false, true] {
        let config = Config { compact, columns: shown(true, true, true, true), ..Config::default() };
        assert_eq!(titles(&Harness::new(config.clone())), ["Avg", "Hot", "Max", "Cool", "Min"]);

        let live = Config { window_seconds: LIVE, ..config };
        assert_eq!(titles(&Harness::new(live.clone())), ["Avg", "Hot", "Cool"]);
        let narrow = Config { compact, columns: shown(true, false, true, false), ..Config::default() };
        assert_eq!(window_width(&live), window_width(&narrow), "and take no room there");
    }
}

#[test]
fn a_heading_says_what_time_its_column_covers() {
    for compact in [false, true] {
        // Under the headings, so not the button that selects the span.
        let times = |window_seconds: u32| {
            let config = Config { compact, window_seconds, columns: shown(true, true, true, true), ..Config::default() };
            let widget = Harness::new(config);
            let under = |title: &str| {
                let title = widget.find(title);
                let below =
                    |rect: &Rect| (rect.right() - title.right()).abs() < 3.0 && (6.0..18.0).contains(&(rect.top() - title.top()));
                widget.drawn.iter().find(|(_, rect)| below(rect)).map(|(text, _)| text.clone())
            };
            titles(&widget).into_iter().chain(["Usage"]).map(|title| under(title).unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(times(300), ["now", "now", "5m", "now", "5m", "now"]);
        assert_eq!(times(86400), ["now", "now", "24h", "now", "24h", "now"]);
        assert_eq!(times(LIVE), ["now"; 4]);
    }
}

#[test]
fn hidden_columns_narrow_the_window() {
    for (compact, full, step) in [(false, WIDTH, FULL.step), (true, COMPACT_WIDTH, COMPACT.step)] {
        let width = |columns| window_width(&Config { compact, columns, ..Config::default() });
        assert_eq!(width(shown(false, true, false, false)), full - step);
        assert_eq!(width(shown(true, false, false, false)), full - step);
        assert_eq!(width(shown(false, false, false, false)), full - step, "keeps room for one column");
        assert_eq!(width(shown(true, true, true, true)), full + 2.0 * step);
    }
}

#[test]
fn toggling_columns_resizes_the_window() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    assert_eq!(widget.width(), WIDTH);

    widget.click_text("Hot");
    assert!(!widget.app.config.columns.hot);
    assert_eq!(widget.width(), WIDTH - FULL.step);
    widget.click_text("Max");
    widget.click_text("Cool");
    widget.click_text("Min");
    assert_eq!(widget.app.config.columns, shown(false, false, true, true));
    assert_eq!(widget.width(), WIDTH);

    // Settings cover the table, so the columns show once they close.
    widget.click_text("Done");
    assert_eq!(titles(&widget), ["Avg", "Cool", "Min"]);
}

#[test]
fn columns_explain_themselves_in_the_table_and_the_settings() {
    let mut widget = Harness::new(Config::default());
    widget.hover(widget.find("Max").center());
    assert!(widget.shows("Highest reading in the selected span"));

    widget.open_settings();
    widget.hover(widget.find("Max").center());
    assert!(widget.shows("Highest reading in the selected span.\nLive has no span, so it leaves this out"));
}

#[test]
fn old_column_choices_are_not_read_with_their_new_meaning() {
    let old: Config = serde_json::from_str(r#"{"columns":{"min":true,"max":false}}"#).unwrap();
    assert_eq!(old.columns, config::Columns::default());
}

// The graph.

#[test]
fn the_graph_button_opens_the_graph_and_dots_choose_its_lines() {
    let mut widget = Harness::new(Config { graphed: Vec::new(), ..Config::default() });
    let closed = widget.height();
    widget.click_icon(icon::GRAPH);
    assert!(widget.app.config.graph_open);
    assert_eq!(widget.height(), closed + GRAPH_CONTROLS_H + GRAPH_TIP_H, "with nothing to draw yet");

    widget.click(widget.dot("RAM"));
    assert_eq!(widget.height(), closed + GRAPH_CONTROLS_H + GRAPH_PLOT_H);
    assert_eq!(widget.app.config.graphed, ["ram"]);
    assert_eq!(widget.lines(), [("RAM".to_owned(), Measure::Hot), ("RAM".to_owned(), Measure::Usage)]);
}

#[test]
fn a_dot_does_not_also_open_the_row() {
    let mut widget = Harness::new(Config { graph_open: true, graphed: Vec::new(), ..Config::default() });
    widget.click(widget.dot("CPU"));
    assert_eq!(widget.app.config.graphed, ["cpu"]);
    assert!(widget.app.config.expanded.is_empty());
}

#[test]
fn a_core_is_graphed_by_clicking_it_while_the_graph_is_open() {
    let mut widget = Harness::new(Config { expanded: keys(&["cpu"]), graphed: Vec::new(), ..Config::default() });
    widget.click_text("16");
    assert!(widget.app.config.graphed.is_empty(), "there is no graph to put it on");
    widget.click_icon(icon::GRAPH);
    widget.click_text("16");
    assert_eq!(widget.lines(), [("Core 16".to_owned(), Measure::Usage)]);
}

#[test]
fn the_kinds_of_line_can_be_turned_on_and_off() {
    let mut widget = Harness::new(Config { graph_open: true, graphed: keys(&["cpu"]), ..Config::default() });
    // The first of each is a column title.
    let click = |widget: &mut Harness, text: &str| widget.click(widget.all(text)[1].center());
    let kinds = |widget: &Harness| widget.lines().into_iter().map(|(_, measure)| measure).collect::<Vec<_>>();
    assert_eq!(kinds(&widget), [Measure::Hot, Measure::Usage]);
    click(&mut widget, "Avg");
    assert_eq!(kinds(&widget), [Measure::Avg, Measure::Hot, Measure::Usage]);
    // The row, and then the button.
    click(&mut widget, "Power");
    assert_eq!(kinds(&widget), Measure::ALL);
    click(&mut widget, "Power");
    click(&mut widget, "Hot");
    click(&mut widget, "Usage");
    assert_eq!(kinds(&widget), [Measure::Avg]);
    click(&mut widget, "Avg");
    assert!(widget.shows("Turn on Avg, Hot, Usage or Power to see their lines."));
}

#[test]
fn a_single_sensor_is_drawn_once_as_whichever_temperature_shows() {
    let kinds = |high: bool, avg: bool| {
        let metrics = config::Metrics { high, avg, ..NO_LINES };
        let widget = Harness::new(Config { metrics, ..Config::default() });
        let key = widget.monitor.lock().unwrap().components[1].rows[0].key.clone();
        let mut widget = widget;
        widget.app.config.graphed = vec![key];
        widget.lines().into_iter().map(|(_, measure)| measure).collect::<Vec<_>>()
    };
    assert_eq!(kinds(true, true), [Measure::Hot]);
    assert_eq!(kinds(false, true), [Measure::Avg]);
    assert_eq!(kinds(false, false), []);
}

#[test]
fn taking_a_sensor_off_the_graph_leaves_the_other_colours_alone() {
    let mut widget = Harness::new(Config { graphed: keys(&["core:1", "core:2", "core:3"]), ..Config::default() });
    let before = widget.app.series_color("core:3");
    config::toggle_place(&mut widget.app.config.graphed, "core:1");
    assert_eq!(widget.app.series_color("core:3"), before);
    assert!(!widget.app.is_graphed("core:1"));

    config::toggle_place(&mut widget.app.config.graphed, "core:4");
    assert_eq!(widget.app.series_color("core:4"), SERIES[0], "the free colour is used again");
}

#[test]
fn limits_are_only_drawn_once_a_component_comes_near() {
    let mut widget = Harness::new(Config { graph_open: true, graphed: keys(&["cpu"]), ..Config::default() });
    assert!(!widget.shows_part("CPU warning"));
    widget.after(|monitor| monitor.ingest(&sample(81.0)));
    assert!(widget.shows("CPU warning 85°"));
    widget.after(|monitor| monitor.ingest(&sample(91.0)));
    assert!(widget.shows("CPU limit 95°") && !widget.shows("CPU warning 85°"));
}

#[test]
fn the_scale_makes_room_for_a_reading_and_its_limit() {
    let mut widget = Harness::new(Config { graph_open: true, ..Config::default() });
    widget.after(|monitor| monitor.ingest(&sample(107.0)));
    assert!(widget.shows("120°"));

    // 102° and its limit of 105° are 216 and 221 in Fahrenheit, on either side of the usual scale's end.
    let mut widget = Harness::new(Config { graph_open: true, fahrenheit: true, ..Config::default() });
    widget.after(|monitor| monitor.ingest(&sample_with(45.0, &[("/gpu-amd/5/temperature/7", 102.0)])));
    assert!(widget.shows("GPU limit about 221°") && widget.shows("260°"));
}

#[test]
fn temperatures_and_usage_each_name_their_lines() {
    let widget = Harness::new(Config { graph_open: true, ..Config::default() });
    for name in ["CPU", "GPU"] {
        let ends = widget.all(name).into_iter().filter(|rect| rect.left() > widget.plot().center().x);
        assert_eq!(ends.count(), 2, "{name}");
    }
}

#[test]
fn the_names_on_the_graph_can_be_turned_off() {
    let names = |widget: &Harness| {
        let right = |rect: &Rect| rect.left() > widget.plot().center().x && rect.top() > widget.plot().top();
        ["CPU", "GPU"].map(|name| widget.all(name).into_iter().filter(right).count())
    };
    // The column headings say "now" as well, further up.
    let now = |widget: &Harness| *widget.all("now").last().unwrap();
    let mut widget = Harness::new(Config { graph_open: true, ..Config::default() });
    let (before, height) = (now(&widget).center().x, widget.height());
    assert_eq!(names(&widget), [2, 2]);

    widget.open_settings();
    widget.click_text("Graph labels");
    widget.click_text("Done");
    assert_eq!(names(&widget), [0, 0]);
    let end = now(&widget);
    assert!(end.center().x > before + 30.0, "the lines take the room that the names had");
    assert!(end.right() < widget.width() - 1.0);
    assert_eq!(widget.height(), height);

    let plot = widget.plot();
    widget.after(|monitor| (0..200).for_each(|_| monitor.ingest(&sample(45.0))));
    widget.hover(plot.center());
    let named = widget.all("CPU").into_iter().any(|rect| plot.contains(rect.center()));
    assert!(widget.shows_part(" ago") && named, "pointing at the graph still names them");
}

#[test]
fn a_graphics_cards_sensors_say_so_on_the_graph() {
    let graphed = keys(&["t:/gpu-amd/5/temperature/0", "t:/amdcpu/0/temperature/3"]);
    let mut widget = Harness::new(Config { graph_open: true, graphed, ..Config::default() });
    let names = |widget: &Harness| widget.lines().into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    assert_eq!(names(&widget), ["CCD1", "CCD1", "GPU Core"]);
    widget.after(|monitor| monitor.components[1].title = "GPU 1".into());
    assert_eq!(names(&widget)[2], "GPU 1 Core");
}

#[test]
fn hovering_the_graph_reads_out_what_is_there() {
    let mut widget = Harness::new(Config { graph_open: true, ..Config::default() });
    let middle = widget.plot().center().y;
    let mut reads_now = |x: f32| {
        widget.hover(pos2(x, middle));
        widget.shows("Now")
    };
    // The names take up some of the right side.
    let now = (0..200).map(|step| WIDTH - step as f32 / 2.0).find(|&x| reads_now(x));
    assert!(!reads_now(now.expect("the newest readings are at the right end") - 200.0));
}

#[test]
fn hovering_the_graph_is_safe_with_any_number_of_lines() {
    let mut many = keys(&["cpu", "gpu0", "ram"]);
    many.extend((1..=16).map(|core| format!("core:{core}")));
    for graphed in [Vec::new(), keys(&["cpu"]), many] {
        let crowded = graphed.len() > graph::TOOLTIP_ROWS;
        let mut widget = Harness::new(Config { graph_open: true, graphed, ..Config::default() });
        let plot = widget.plot();
        let mut counted = false;
        for y in [plot.top() + 8.0, plot.center().y, plot.bottom() - 30.0] {
            for x in (40..widget.width() as usize - 20).step_by(4) {
                widget.frame(vec![Event::PointerMoved(pos2(x as f32, y))]);
                counted |= widget.shows_part(" of 19");
            }
        }
        assert_eq!(counted, crowded, "a list that is cut short says how long it is");
    }
}

#[test]
fn long_names_stay_inside_the_graph() {
    const DRIVE: &str = "t:/nvme/3/temperature/0";
    let metrics = config::Metrics { high: true, avg: true, usage: true, power: true };
    let config = Config { graph_open: true, graphed: keys(&["cpu", DRIVE]), window_seconds: 60, metrics, ..Config::default() };
    let mut widget = Harness::new(config);
    widget.after(|monitor| {
        (0..60).for_each(|_| monitor.ingest(&sample(45.0)));
        let drive = monitor.components.iter_mut().flat_map(|part| &mut part.rows).find(|row| row.key == DRIVE).unwrap();
        drive.label = "A drive with a name that goes on for longer than there could ever be room for".into();
    });
    let plot = widget.plot();
    for x in (50..widget.width() as usize - 120).step_by(10) {
        widget.frame(vec![Event::PointerMoved(pos2(x as f32, plot.center().y))]);
        assert!(widget.shows_part(" ago"));
        let inside = |rect: &Rect| rect.left() > 1.0 && rect.right() < widget.width() - 1.0;
        let cut_off = widget.drawn.iter().find(|(text, rect)| !text.is_empty() && !inside(rect));
        assert!(cut_off.is_none(), "{cut_off:?} with the pointer at {x}");
    }
}

const GRAPH_TIP: &str = "Click the circle at the end of a row to put it on the graph or take it off.";

#[test]
fn the_graph_explains_its_dots_until_dismissed() {
    let mut widget = Harness::new(Config::default());
    assert!(!widget.shows(GRAPH_TIP), "only with the graph open");
    widget.click_icon(icon::GRAPH);
    assert!(widget.shows(GRAPH_TIP));
    let with_tip = widget.height();

    widget.click(widget.all(&icon::CLOSE.to_string())[1].center());
    assert!(widget.app.config.graph_tip_dismissed);
    assert!(!widget.shows(GRAPH_TIP));
    assert_eq!(widget.height(), with_tip - GRAPH_TIP_H, "the window shrinks back");
}

#[test]
fn a_dismissed_graph_tip_stays_gone() {
    let config = Config { graph_open: true, graph_tip_dismissed: true, ..Config::default() };
    assert!(!Harness::new(config.clone()).shows(GRAPH_TIP));

    let saved: Config = serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
    assert!(saved.graph_tip_dismissed, "kept with the other settings");
}

#[test]
fn using_a_dot_also_dismisses_the_graph_tip() {
    let mut widget = Harness::new(Config { graph_open: true, graphed: Vec::new(), ..Config::default() });
    widget.click(widget.dot("GPU"));
    assert_eq!(widget.app.config.graphed, ["gpu0"]);
    assert!(widget.app.config.graph_tip_dismissed && !widget.shows(GRAPH_TIP));
}

const PICK_A_ROW: &str = "Click the circle at the end of a row to put it on the graph.";
const TURN_ON: &str = "Turn on Avg, Hot, Usage or Power to see their lines.";
const TURN_ON_AND_PICK: &str = "Turn on Avg, Hot, Usage or Power, then click the circle at the end of a row.";
const TURN_ON_ANOTHER: &str = "Turn on another kind of line to see the rows you picked.";

/// The height of the window with only the buttons of the graph and a hint.
fn collapsed_height() -> f32 {
    INITIAL_HEIGHT + GRAPH_CONTROLS_H + GRAPH_TIP_H
}

#[test]
fn the_graph_collapses_to_its_buttons_while_nothing_is_selected() {
    for graph_tip_dismissed in [false, true] {
        let mut widget =
            Harness::new(Config { graph_open: true, graph_tip_dismissed, graphed: keys(&["cpu"]), ..Config::default() });
        // The first of each is a column title.
        let click = |widget: &mut Harness, text: &str| widget.click(widget.all(text)[1].center());
        let tip = if graph_tip_dismissed { 0.0 } else { GRAPH_TIP_H };
        let open = INITIAL_HEIGHT + GRAPH_CONTROLS_H + GRAPH_PLOT_H + tip;
        assert_eq!(widget.height(), open);

        click(&mut widget, "Hot");
        assert_eq!(widget.height(), open, "usage is still on");
        click(&mut widget, "Usage");
        assert_eq!(widget.height(), collapsed_height());
        assert!(widget.shows(TURN_ON) && !widget.shows(GRAPH_TIP));

        click(&mut widget, "Hot");
        assert_eq!(widget.height(), open, "and back");

        widget.click(widget.dot("CPU"));
        assert_eq!(widget.height(), collapsed_height());
        assert!(widget.shows(PICK_A_ROW));

        click(&mut widget, "Hot");
        assert_eq!(widget.height(), collapsed_height());
        assert!(widget.shows(TURN_ON_AND_PICK));
        click(&mut widget, "Hot");

        widget.click(widget.dot("GPU"));
        assert_eq!(widget.height(), open - tip, "using a dot closes the tip");
    }
}

#[test]
fn hiding_what_is_on_the_graph_collapses_it() {
    let mut widget = Harness::new(Config { graph_open: true, graphed: keys(&["cpu"]), ..Config::default() });
    widget.app.config.hidden = keys(&["cpu"]);
    (0..2).for_each(|_| widget.frame(Vec::new()));
    assert_eq!(widget.height(), collapsed_height() - FULL.row_h);
    assert!(widget.shows(PICK_A_ROW));
}

#[test]
fn rows_without_the_kinds_of_line_that_are_on_collapse_the_graph() {
    // The board has no usage, and the PC's power is only that.
    for graphed in ["system", POWER] {
        let metrics = config::Metrics { usage: true, ..NO_LINES };
        let widget = Harness::new(Config { graph_open: true, graphed: keys(&[graphed]), metrics, ..Config::default() });
        assert_eq!(widget.height(), collapsed_height(), "{graphed}");
        assert!(widget.shows(TURN_ON_ANOTHER));
    }
}

#[test]
fn a_graph_that_waits_for_readings_keeps_its_height() {
    let power = config::Metrics { power: true, ..NO_LINES };
    for (graphed, metrics) in [("cpu", config::Metrics::default()), ("cpu", power.clone()), (POWER, power)] {
        let mut widget = Harness::new(Config { graph_open: true, graphed: keys(&[graphed]), metrics, ..Config::default() });
        // What the graph itself takes, whatever rows are above it.
        let graph = |widget: &Harness| {
            let monitor = widget.monitor.lock().unwrap();
            (widget.app.graph_hint(&monitor), widget.app.plot_height(&monitor))
        };
        let expected = (None, GRAPH_PLOT_H);
        assert_eq!(graph(&widget), expected);
        let height = widget.height();
        widget.click_icon(icon::CLEAR);
        assert_eq!((graph(&widget), widget.height()), (expected, height), "once cleared");

        // Before the helper says anything, then before its first readings.
        widget.after(|monitor| *monitor = Monitor::new(Topology::default()));
        assert_eq!(graph(&widget), expected, "at the start");
        widget.after(|monitor| monitor.ingest(SCHEMA));
        assert_eq!(graph(&widget), expected, "before the first readings");
        widget.after(|monitor| monitor.ingest(&sample(45.0)));
        assert_eq!(graph(&widget), expected, "with the first readings");
    }
}

#[test]
fn a_window_at_the_bottom_makes_room_when_the_graph_comes_back() {
    for zoom in [100, 150] {
        let factor = zoom as f32 / 100.0;
        let mut widget = Harness::new(Config { graph_open: true, graphed: Vec::new(), zoom, ..Config::default() });
        assert_eq!(widget.zoom().0, zoom);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1000.0));
        let at = |widget: &Harness, corner: Pos2| {
            Some(Place { window: Rect::from_min_size(corner, widget.app.requested_size * factor), screen })
        };
        let bottom = pos2(20.0, (1000.0 - widget.height() * factor).round());
        widget.app.place = at(&widget, bottom);
        widget.click(widget.dot("CPU"));
        let moved = pos2(20.0, (1000.0 - widget.height() * factor).round());
        assert!(moved.y < bottom.y);
        assert!(widget.commands.contains(&ViewportCommand::OuterPosition(moved / factor)), "at {zoom}%");

        widget.app.place = at(&widget, moved);
        widget.commands.clear();
        widget.click(widget.dot("CPU"));
        assert!(widget.commands.contains(&ViewportCommand::OuterPosition(bottom / factor)), "back at {zoom}%");
    }
}

#[test]
fn every_graph_hint_fits_the_narrowest_window() {
    let usage = config::Metrics { usage: true, ..NO_LINES };
    let cases = [
        (keys(&[]), usage.clone(), PICK_A_ROW),
        (keys(&["cpu"]), NO_LINES, TURN_ON),
        (keys(&[]), NO_LINES, TURN_ON_AND_PICK),
        (keys(&["system"]), usage, TURN_ON_ANOTHER),
    ];
    for (graphed, metrics, hint) in cases {
        let columns = shown(false, false, false, false);
        let widget = Harness::new(Config { graph_open: true, columns, graphed, metrics, ..Config::default() });
        assert!(widget.shows(hint), "{hint:?} is cut short");
        assert_tidy(&widget, hint);
    }
}

// Settings.

#[test]
fn settings_take_over_the_window_until_done() {
    let mut widget = Harness::new(Config { graph_open: true, ..Config::default() });
    widget.open_settings();
    assert!(widget.shows("Settings") && widget.shows("Temperature unit"));
    assert!(!widget.shows("Usage") && !widget.shows("Ryzen 9 9950X3D"), "the table and graph are covered");

    widget.click_text("Done");
    assert!(!widget.app.settings_open);
    assert!(widget.shows("Usage") && widget.shows("Ryzen 9 9950X3D"));
}

#[test]
fn the_window_fits_the_settings() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    let last = widget.find("Report a problem").bottom();
    assert!((last..last + 30.0).contains(&widget.height()), "the last setting ends at {last} of {}", widget.height());
}

#[test]
fn settings_zoom_and_say_how_far_it_goes() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    assert!(widget.shows_part("100%, or press Ctrl"));
    widget.click_text("Larger");
    assert_eq!(widget.zoom(), (110, 1.1));
    assert!(widget.shows_part("110%"));
    (0..20).for_each(|_| widget.click_text("Larger"));
    assert!(widget.shows_part("the most that fits"));
    widget.click_text("Reset");
    (0..5).for_each(|_| widget.click_text("Smaller"));
    assert_eq!(widget.zoom().0, LEAST_ZOOM);
    assert!(widget.shows_part("the least there is"));
}

#[test]
fn settings_can_be_left_in_several_ways() {
    let ways: [fn(&mut Harness); 3] =
        [|widget| widget.click_icon(icon::SETTINGS), |widget| widget.key(Key::Escape), |widget| widget.click_icon(icon::GRAPH)];
    for leave in ways {
        let mut widget = Harness::new(Config::default());
        widget.open_settings();
        leave(&mut widget);
        assert!(!widget.app.settings_open && widget.shows("Usage"));
    }
}

#[test]
fn asking_for_the_graph_from_the_settings_never_closes_it() {
    let mut widget = Harness::new(Config { graph_open: true, ..Config::default() });
    widget.open_settings();
    widget.click_icon(icon::GRAPH);
    assert!(widget.app.config.graph_open && !widget.app.settings_open);
}

#[test]
fn switching_to_compact_leaves_settings() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    widget.click_icon(icon::COMPACT);
    assert!(widget.app.config.compact && !widget.app.settings_open);
    widget.click_icon(icon::FULL);
    assert!(widget.shows("Usage"), "back to the table, not the settings");
}

#[test]
fn settings_switch_units_and_hide_components() {
    let mut widget = Harness::new(Config::default());
    assert_eq!(widget.app.temp(100.0), "100°");
    widget.open_settings();
    widget.click_text("°F");
    assert!(widget.app.config.fahrenheit);
    assert_eq!(widget.app.temp(100.0), "212°");

    widget.click_text("CPU");
    assert_eq!(widget.app.config.hidden, ["cpu"]);
    assert_eq!(widget.app.visible(&widget.monitor.lock().unwrap()).len(), 4);
}

#[test]
fn components_that_do_not_fit_on_one_line_go_on_the_next() {
    let mut widget = Harness::new(Config { columns: shown(false, false, false, false), ..Config::default() });
    widget.open_settings();
    let one_line = widget.height();
    widget.after(|monitor| {
        for number in 2..=9 {
            let mut gpu = monitor.components[1].clone();
            (gpu.key, gpu.title) = (format!("gpu{number}"), format!("GPU {number}"));
            monitor.components.insert(number, gpu);
        }
    });
    widget.frame(Vec::new());
    assert!(widget.height() > one_line);
    assert_tidy(&widget, "fourteen components");
    widget.click_text("System");
    assert_eq!(widget.app.config.hidden, ["system"]);
}

#[test]
fn switches_work_from_anywhere_on_their_row() {
    type Setting = fn(&Config) -> bool;
    let switches: [(&str, bool, Setting); 5] = [
        ("Graph labels", true, |config| config.graph_labels),
        ("Start minimised", false, |config| config.start_minimized),
        ("Temperature in tray", true, |config| config.tray_icon),
        ("Hide taskbar button", true, |config| config.hide_taskbar_button),
        ("Close to tray", false, |config| config.close_to_tray),
    ];
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    for (label, default, read) in switches {
        assert_eq!(read(&widget.app.config), default, "{label} at first");
        widget.click_text(label);
        assert_eq!(read(&widget.app.config), !default, "{label} after a click on its name");
        widget.click(pos2(widget.width() - 40.0, widget.find(label).center().y));
        assert_eq!(read(&widget.app.config), default, "{label} after a click on its switch");
    }
}

#[test]
fn settings_that_need_the_tray_icon_say_so_without_it() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    assert!(widget.shows("Exit from the tray icon's menu") && widget.shows("Open it from the tray icon instead"));
    widget.click_text("Temperature in tray");
    assert_eq!(widget.all("Needs the temperature in tray").len(), 2);
}

#[test]
fn only_new_installs_are_told_about_the_tray() {
    assert!(!Config::default().tray_explained);
    let old: Config = serde_json::from_str(r#"{"seen_version":"0.3.4"}"#).unwrap();
    assert!(old.tray_explained);
}

#[test]
fn closing_to_the_tray_never_strands_the_window() {
    // Without a tray icon to bring it back, the close button still closes.
    let mut widget = Harness::new(Config { close_to_tray: true, ..Config::default() });
    widget.click_icon(icon::CLOSE);
    assert!(widget.commands.contains(&ViewportCommand::Close));
}

#[test]
fn start_with_windows_follows_what_windows_has() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    widget.click_text("Start with Windows");
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::SetAutostart(true))));
    widget.after(|monitor| monitor.autostart = true);
    widget.click_text("Start with Windows");
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::SetAutostart(false))));
}

#[test]
fn settings_can_check_for_updates_and_turn_checks_off() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    widget.click_text("Check now");
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::CheckForUpdate)));
    widget.click_text("Check for updates");
    assert!(!widget.app.config.check_updates);
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::SetAutomaticUpdates(false))));
}

#[test]
fn a_ready_update_can_be_installed_from_the_settings() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    widget.after(|monitor| monitor.update = UpdateState::Ready("9.9.9".into()));
    assert!(widget.shows("9.9.9 is ready"));
    widget.click(widget.all("Install").last().unwrap().center());
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::InstallUpdate)));
}

#[test]
fn an_update_in_progress_leaves_nothing_to_press() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    for (state, text) in [
        (UpdateState::Checking, "Checking…"),
        (UpdateState::Downloading("9.9.9".into()), "Downloading 9.9.9…"),
        (UpdateState::Installing("9.9.9".into()), "Installing 9.9.9…"),
    ] {
        widget.after(|monitor| monitor.update = state);
        assert!(widget.shows(text));
        assert!(!widget.shows("Check now") && !widget.shows("Install"));
    }
}

#[test]
fn copy_details_puts_the_report_on_the_clipboard() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    widget.click_text("Copy details");
    assert_eq!(widget.copied.len(), 1);
    assert!(widget.copied[0].contains("AMD Ryzen 9 9950X3D"));
    assert!(widget.shows("Copied, ready to paste"));
    assert!(widget.inbox.try_recv().is_err());
}

#[test]
fn reporting_a_problem_opens_the_form_with_the_details_ready_to_paste() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    widget.click_text("Open GitHub");
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::OpenReportPage)));
    assert!(widget.copied[0].contains("AMD Ryzen 9 9950X3D"));
}

#[test]
fn sensor_access_heads_the_settings() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    assert!(widget.shows("Full access"));
    let access = widget.find("Sensor access").top();
    for other in ["Temperature unit", "Components", "Columns", "Start with Windows", "Check for updates", "Report a problem"] {
        assert!(access < widget.find(other).top(), "Sensor access should come before {other}");
    }
}

// Notices.

fn bare_monitor(link: Link) -> Monitor {
    let mut monitor = Monitor::new(Topology { cores: Vec::new(), l3: Vec::new() });
    monitor.link = link;
    monitor
}

#[test]
fn a_missing_driver_offers_the_download_page() {
    let mut widget = Harness::new(Config::default());
    let healthy = widget.height();
    widget.after(|monitor| monitor.pawnio = PawnIo::Missing);
    assert_eq!(widget.height(), healthy + NOTICE_H, "the notice takes a row");
    widget.click_text("Get PawnIO");
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::OpenDriverPage)));
    assert!(widget.shows("Get PawnIO"), "opening the page installs nothing");
}

#[test]
fn an_update_shows_along_with_what_is_wrong() {
    let mut widget = Harness::new(Config { seen_version: Some("0.0.1".into()), ..Config::default() });
    widget.after(|monitor| {
        monitor.link = Link::Connected { elevated: false };
        monitor.pawnio = PawnIo::Missing;
        monitor.update = UpdateState::Ready("9.9.9".into());
    });
    for other in ["Get PawnIO", "What's new"] {
        assert!(!widget.shows(other), "{other} can wait");
    }
    assert!(widget.find("Grant access").bottom() < widget.find("Install").top());
    widget.click_text("Install");
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::InstallUpdate)));
    widget.click_text("Grant access");
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::Connect)));
    assert!(widget.app.just_updated, "still waiting to be seen");
}

#[test]
fn what_someone_can_live_without_is_only_said_until_they_close_it() {
    let lacking: [Situation; 4] = [
        ("Grant access", |m| m.link = Link::Connected { elevated: false }),
        ("Get PawnIO", |m| m.pawnio = PawnIo::Missing),
        ("Get PawnIO", |m| m.pawnio = PawnIo::Outdated),
        ("What helps", |m| (0..30).for_each(|_| m.ingest(&sample_with(45.0, &NO_CPU)))),
    ];
    for (action, set_up) in lacking {
        let mut widget = Harness::new(Config::default());
        widget.after(set_up);
        let with_notice = widget.height();
        assert!(widget.shows(action));
        widget.click(widget.all(&icon::CLOSE.to_string())[1].center());
        assert!(widget.inbox.try_recv().is_err());
        assert_eq!(widget.height(), with_notice - NOTICE_H, "{action} is gone");

        // It stays gone after a restart, and the settings still offer it.
        let mut widget = Harness::new(widget.app.config.clone());
        widget.after(set_up);
        assert!(!widget.shows(action));
        widget.open_settings();
        assert!(widget.shows_part("Limited"));
        widget.click_text(action);
        assert!(widget.inbox.try_recv().is_ok());
    }
}

#[test]
fn closing_the_notice_about_access_means_no_more_prompts_until_asked_for() {
    let mut widget = Harness::new(Config::default());
    assert!(widget.app.config.asks_for_access());
    widget.after(|monitor| monitor.link = Link::Connected { elevated: false });
    widget.click(widget.all(&icon::CLOSE.to_string())[1].center());
    assert!(!widget.app.config.asks_for_access());

    widget.open_settings();
    widget.click_text("Grant access");
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::Connect)));
    assert!(widget.app.config.asks_for_access());
}

#[test]
fn a_ready_update_is_offered_and_installs_on_click() {
    let mut widget = Harness::new(Config::default());
    widget.after(|monitor| monitor.update = UpdateState::Ready("9.9.9".into()));
    widget.click_text("Install");
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::InstallUpdate)));
}

#[test]
fn every_message_is_said_in_words_that_fit() {
    let messages: [Situation; 9] = [
        ("starting", |m| m.link = Link::Starting),
        ("asking", |m| m.link = Link::AwaitingConsent),
        ("stuck", |m| m.link = Link::Lost("The sensor helper stopped responding".into())),
        ("no admin", |m| m.link = Link::Connected { elevated: false }),
        ("no driver", |m| m.pawnio = PawnIo::Missing),
        ("old driver", |m| m.pawnio = PawnIo::Outdated),
        ("no CPU temperature", |m| (0..30).for_each(|_| m.ingest(&sample_with(45.0, &NO_CPU)))),
        ("update", |m| m.update = UpdateState::Ready("10.10.10".into())),
        ("installing", |m| m.update = UpdateState::Installing("10.10.10".into())),
    ];
    for (hot, max, cool, min) in COLUMN_SETS {
        for compact in [false, true] {
            for (message, set_up) in messages {
                let columns = shown(hot, max, cool, min);
                let mut widget =
                    Harness::new(Config { compact, columns, seen_version: Some("0.0.1".into()), ..Config::default() });
                widget.after(set_up);
                let monitor = widget.monitor.lock().unwrap();
                for notice in [sensor_notice(&monitor), update_notice(&monitor, true)].into_iter().flatten() {
                    let whole = notice.wordings.iter().any(|wording| widget.shows(wording));
                    assert!(whole, "{message}, compact {compact}, columns {hot} {max} {cool} {min}: {:?}", notice.wordings);
                }
            }
        }
    }
}

#[test]
fn a_message_in_short_is_said_in_full_when_pointed_at() {
    let mut widget = Harness::new(Config { compact: true, ..Config::default() });
    widget.after(|monitor| monitor.link = Link::Connected { elevated: false });
    let full = "CPU, RAM and board temperatures need admin access";
    assert!(!widget.shows(full));
    widget.hover(widget.find("Needs admin access").center());
    assert!(widget.find(full).right() < widget.width(), "cut off at {:?}", widget.find(full));
}

#[test]
fn the_button_that_closes_a_message_says_for_how_long() {
    let messages: [Situation; 3] = [
        ("Don't ask again", |m| m.link = Link::Connected { elevated: false }),
        ("Don't show again", |m| m.pawnio = PawnIo::Missing),
        ("Dismiss", |_| {}),
    ];
    for (words, set_up) in messages {
        let mut widget = Harness::new(Config { seen_version: Some("0.0.1".into()), ..Config::default() });
        widget.ctx.enable_accesskit();
        widget.after(set_up);
        assert!(widget.spoken.iter().any(|(_, role, spoken)| *role == Role::Button && spoken == words), "{words}");
    }
}

#[test]
fn a_healthy_link_says_it_is_reading_until_sensors_arrive() {
    let mut monitor = bare_monitor(Link::Connected { elevated: true });
    let notice = sensor_notice(&monitor).unwrap();
    assert!(notice.wordings == ["Reading sensors…"] && notice.action.is_none());

    monitor.ingest(SCHEMA);
    monitor.link = Link::Connected { elevated: true };
    assert!(sensor_notice(&monitor).is_none());
}

#[test]
fn a_lost_helper_shows_its_reason_and_offers_to_reconnect() {
    let notice = sensor_notice(&bare_monitor(Link::Lost("The helper stopped".into()))).unwrap();
    assert_eq!(notice.wordings[0], "The helper stopped");
    assert!(matches!(notice.action, Some(("Reconnect", Command::Connect))));
}

#[test]
fn only_what_is_wrong_looks_like_a_problem() {
    let problem = |link: Link| sensor_notice(&bare_monitor(link)).unwrap().problem;
    assert!(problem(Link::Lost("The helper stopped".into())) && problem(Link::Connected { elevated: false }));
    assert!(!problem(Link::Starting) && !problem(Link::AwaitingConsent) && !problem(Link::Connected { elevated: true }));
}

/// A widget that last ran `seen`.
fn widget_after(seen: Option<&str>) -> Harness {
    Harness::new(Config { seen_version: seen.map(str::to_owned), ..Config::default() })
}

#[test]
fn a_fresh_install_announces_nothing_and_records_the_version() {
    let widget = widget_after(None);
    assert!(!widget.app.just_updated);
    assert_eq!(widget.app.config.seen_version.as_deref(), Some(update::CURRENT_VERSION));
}

#[test]
fn a_new_install_writes_its_version_to_disk() {
    // Otherwise the first update would look like a fresh install and say nothing.
    let widget = widget_after(None);
    assert_ne!(widget.app.saved, widget.app.config, "the version is waiting to be saved");
}

#[test]
fn the_same_version_announces_nothing() {
    assert!(!widget_after(Some(update::CURRENT_VERSION)).app.just_updated);
}

#[test]
fn whats_new_opens_the_release_notes_and_clears_the_notice() {
    let mut widget = widget_after(Some("0.0.1"));
    assert!(widget.app.just_updated);
    let with_notice = widget.height();

    widget.click_text("What's new");
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::OpenReleaseNotes)));
    assert!(!widget.app.just_updated);
    assert_eq!(widget.app.config.seen_version.as_deref(), Some(update::CURRENT_VERSION));
    assert_eq!(widget.height(), with_notice - NOTICE_H, "the window shrinks back");
}

#[test]
fn dismissing_the_notice_opens_nothing_and_it_stays_gone() {
    let mut widget = widget_after(Some("0.0.1"));
    widget.click(widget.all(&icon::CLOSE.to_string())[1].center());
    assert!(widget.inbox.try_recv().is_err());
    assert!(!widget.app.just_updated);

    let saved = widget.app.config.seen_version.clone();
    assert!(!widget_after(saved.as_deref()).app.just_updated);
}

#[test]
fn release_notes_point_at_the_running_version() {
    assert!(update::release_notes_url().ends_with(&format!("/releases/tag/v{}", update::CURRENT_VERSION)));
}

// Power.

/// Adds a day's energy for the processor and the graphics card.
fn used(monitor: &mut Monitor, ago: i32, cpu: f64, gpu: f64) {
    let day = Moment::now().day.before(ago);
    monitor.energy.add(day, "cpu", cpu);
    monitor.energy.add(day, "AMD Radeon RX 9070 XT", gpu);
}

/// Adds to what the last sample used, in watt-hours, and one more of 45 after it.
fn used_lately(monitor: &mut Monitor, watt_hours: f32) {
    let energy = monitor.power.as_ref().unwrap().energy;
    monitor.history.set(energy, watt_hours * 3600.0);
    monitor.history.commit();
    monitor.ingest(&sample(45.0));
}

#[test]
fn the_power_row_goes_by_the_selected_span() {
    let mut widget = Harness::new(Config::default());
    widget.after(|monitor| {
        used(monitor, 0, 400.0, 840.0);
        used_lately(monitor, 2000.0);
        monitor.history.skip(1000);
        used_lately(monitor, 30.0);
    });
    for (span, expected) in
        [("1m", "30 Wh"), ("5m", "30 Wh"), ("15m", "30 Wh"), ("1h", "2.03 kWh"), ("6h", "2.03 kWh"), ("24h", "2.03 kWh")]
    {
        widget.click_text(span);
        assert!(widget.shows(expected) && widget.shows(&format!("last {span}")), "{span}: {:?}", widget.drawn);
        assert!(!widget.shows("today") && !widget.shows("1.24 kWh"));
    }
    widget.click_text("Live");
    assert!(widget.shows("90 W") && !widget.shows_part("Wh") && !widget.shows_part("last "));
}

#[test]
fn the_power_row_adds_up_the_parts_and_says_which() {
    let mut widget = Harness::new(Config::default());
    for text in ["Power", "90 W", "last 5m", "CPU and GPU only"] {
        assert!(widget.shows(text), "{text:?} is not among {:?}", widget.drawn);
    }
    widget.hover(widget.find("CPU and GPU only").center());
    assert!(widget.shows_part("What the CPU and GPU draw,"));

    // Without the driver the processor says nothing, and then it must not seem counted.
    let mut limited = Harness::new(Config::default());
    limited.after(|monitor| {
        let mut fresh = Monitor::new(Topology::default());
        fresh.ingest(SCHEMA);
        let ids = (0..17).map(|n| format!("/amdcpu/0/power/{n}")).collect::<Vec<_>>();
        let blank: Vec<(&str, f32)> = ids.iter().map(|id| (id.as_str(), 0.0)).collect();
        fresh.ingest(&sample_with(45.0, &blank));
        *monitor = fresh;
    });
    assert!(limited.shows("GPU only"));
    limited.hover(limited.find("GPU only").center());
    assert!(limited.shows_part("What the GPU draws,"));
}

#[test]
fn there_is_no_power_row_without_a_part_that_says_what_it_draws() {
    let mut widget = Harness::new(Config { graph_open: true, ..Config::default() });
    widget.after(|monitor| monitor.power = None);
    assert!(!widget.shows("Power"), "neither the row nor the button for its lines");
}

#[test]
fn an_opened_power_row_shows_each_part_and_the_days() {
    let mut widget = Harness::new(Config::default());
    widget.after(|monitor| used(monitor, 0, 400.0, 840.0));
    widget.click_text("Power");
    for text in ["Now", "Avg 5m", "Max 5m", "Used 5m", "Together", "Today", "7 days", "30 days"] {
        assert!(widget.shows(text), "{text:?} is not among {:?}", widget.drawn);
    }
    assert!(!widget.shows("2 kWh"), "one day makes no chart");

    widget.after(|monitor| {
        used(monitor, 1, 500.0, 0.0);
        used(monitor, 8, 1000.0, 0.0);
    });
    widget.frame(Vec::new());
    assert!(widget.shows("1.74 kWh") && widget.shows("2.74 kWh") && widget.shows("2 kWh"));
    let end = widget.all("today").last().copied().unwrap();
    widget.hover(pos2(end.right() - 6.0, end.top() - 12.0));
    assert!(widget.shows_part("CPU 400 Wh\nGPU 840 Wh\nTogether 1.24 kWh"), "{:?}", widget.drawn);

    // A card that was taken out still counts, in the bars like in the totals.
    let day = Moment::now().day;
    widget.after(|monitor| monitor.energy.add(day, "AMD Radeon RX 580", 60.0));
    widget.frame(Vec::new());
    assert!(widget.shows_part("GPU 840 Wh\nNo longer in the PC 60 Wh\nTogether 1.30 kWh"), "{:?}", widget.drawn);

    let live = Harness::new(Config { window_seconds: LIVE, expanded: keys(&[POWER]), ..Config::default() });
    assert!(live.shows("Now") && !live.shows_part("Used"));
}

#[test]
fn power_can_be_hidden_like_any_component() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    widget.click_text("Power");
    assert_eq!(widget.app.config.hidden, [POWER]);
    widget.click_text("Done");
    assert!(!widget.shows("Power"));
}

#[test]
fn the_dot_of_the_power_row_brings_its_line_along() {
    let mut widget = Harness::new(Config { graph_open: true, graph_tip_dismissed: true, ..Config::default() });
    let height = widget.height();
    widget.click(widget.dot("Power"));
    let power: Vec<String> =
        widget.lines().into_iter().filter(|(_, kind)| *kind == Measure::Power).map(|(name, _)| name).collect();
    assert_eq!(power, ["CPU", "GPU", "Together"]);
    assert_eq!(widget.height(), height + graph::EXTRA_LANE_H);
    assert!(widget.shows("100 W") && widget.shows("0 W"));

    widget.after(|monitor| (0..60).for_each(|_| monitor.ingest(&sample(45.0))));
    let plot = widget.height() - BOTTOM_PAD - 60.0;
    widget.hover(pos2(300.0, plot));
    assert!(widget.shows("90 W"), "pointing at the graph reads out watts as well");
    widget.click(widget.dot("Power"));
    assert!(!widget.lines().contains(&("Together".to_owned(), Measure::Power)));
}

#[test]
fn saving_readings_can_be_turned_off_and_its_folder_opened() {
    let mut widget = Harness::new(Config::default());
    widget.open_settings();
    widget.click_text("Open folder");
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::OpenReadings)));
    assert!(widget.app.config.keep_readings, "the button is not the switch");
    widget.click_text("Save readings");
    assert!(!widget.app.config.keep_readings);
    assert!(matches!(widget.inbox.try_recv(), Ok(Command::KeepReadings(false))));
}

// Every layout.

/// Column choices worth laying out: all, the defaults, none, and the coolest only.
const COLUMN_SETS: [(bool, bool, bool, bool); 4] =
    [(true, true, true, true), (true, true, false, false), (false, false, false, false), (false, false, true, true)];

/// Every text drawn fits the window and none overlaps another.
fn assert_tidy(widget: &Harness, case: &str) {
    assert_tidy_within(widget, 7.0, case);
}

fn assert_tidy_within(widget: &Harness, margin: f32, case: &str) {
    let width = widget.width();
    let drawn: Vec<_> = widget.drawn.iter().filter(|(text, _)| !text.trim().is_empty()).collect();
    for (text, rect) in &drawn {
        assert!(
            rect.left() >= margin && rect.right() <= width - margin,
            "{case}: {text:?} reaches the edge of a {width} wide window"
        );
    }
    for (index, (a, a_rect)) in drawn.iter().enumerate() {
        for (b, b_rect) in &drawn[index + 1..] {
            assert!(!a_rect.intersects(*b_rect), "{case}: {a:?} at {a_rect:?} overlaps {b:?} at {b_rect:?}");
        }
    }
}

#[test]
fn every_zoom_fits_its_text() {
    for zoom in (LEAST_ZOOM..=200).step_by(ZOOM_STEP as usize) {
        for (compact, settings) in [(true, false), (false, true), (false, false)] {
            for (hot, max, cool, min) in [(false, false, false, false), (true, true, true, true)] {
                let columns = shown(hot, max, cool, min);
                let expanded = keys(&["cpu", "system"]);
                let mut widget = Harness::new(Config { zoom, compact, columns, expanded, graph_open: true, ..Config::default() });
                widget.app.settings_open = settings;
                widget.after(|monitor| monitor.pawnio = PawnIo::Missing);
                widget.frame(Vec::new());
                assert_eq!(widget.zoom().0, zoom);
                // Letters keep to whole pixels, so their widths differ a little with the zoom.
                let case = format!("{zoom}%, compact {compact}, settings {settings}, all columns {hot}");
                assert_tidy_within(&widget, 1.0, &case);
            }
        }
    }
}

/// A named state for the monitor, to see the notice it brings up.
type Situation = (&'static str, fn(&mut Monitor));

#[test]
fn every_layout_fits_its_text() {
    let situations: [Situation; 6] = [
        ("healthy", |_| {}),
        ("no admin", |m| m.link = Link::Connected { elevated: false }),
        ("no driver", |m| m.pawnio = PawnIo::Missing),
        ("old driver", |m| m.pawnio = PawnIo::Outdated),
        ("no CPU temperature, and an update", |m| {
            (0..30).for_each(|_| m.ingest(&sample_with(45.0, &NO_CPU)));
            m.update = UpdateState::Ready("10.10.10".into());
        }),
        // Everything at its widest: three digits, warnings and limits.
        ("very hot", |m| lasting(m, &sample(120.0))),
    ];
    let screens = [("compact", true, false), ("settings", false, true), ("graph", false, false)];
    for (hot, max, cool, min) in COLUMN_SETS {
        for window_seconds in [LIVE, 900, 24 * 3600] {
            for (situation, set_up) in situations {
                for seen in [None, Some("0.0.1")] {
                    for (screen, compact, settings) in screens {
                        let mut widget = Harness::new(Config {
                            compact,
                            graph_open: !settings,
                            // Half of the cases with the names, and half without.
                            graph_labels: seen.is_none(),
                            graphed: keys(&["cpu", "gpu0", "ram", "storage", "system", POWER]),
                            columns: shown(hot, max, cool, min),
                            window_seconds,
                            expanded: keys(&["cpu", "system", POWER]),
                            metrics: config::Metrics { power: true, ..config::Metrics::default() },
                            seen_version: seen.map(str::to_owned),
                            ..Config::default()
                        });
                        widget.app.settings_open = settings;
                        widget.after(|m| {
                            // Two weeks of use, at its widest.
                            let today = Moment::now().day;
                            (0..14).for_each(|ago| m.energy.add(today.before(ago), "cpu", 10_440.0));
                            used_lately(m, 10_440.0);
                            set_up(m);
                        });
                        widget.after(|m| m.set_letters(vec![('C', 3), ('D', 0), ('E', 1), ('F', 2), ('G', 1)]));
                        widget.frame(Vec::new());
                        let case =
                            format!("{screen}, columns {hot} {max} {cool} {min}, {window_seconds}s, {situation}, seen {seen:?}");
                        assert_tidy(&widget, &case);
                    }
                }
            }
        }
    }
}
