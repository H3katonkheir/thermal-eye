//! User preferences, stored as JSON under %APPDATA%\ThermalEye.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What `Config::dismissed` calls the notices.
pub const NO_ACCESS: &str = "no access";
pub const NO_DRIVER: &str = "no driver";
pub const NO_CPU_TEMPERATURE: &str = "no cpu temperature";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Metrics {
    pub high: bool,
    pub avg: bool,
    pub usage: bool,
    pub power: bool,
}

impl Default for Metrics {
    fn default() -> Self {
        Self { high: true, avg: false, usage: true, power: false }
    }
}

/// The temperature columns that can be hidden to save room. Avg always shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Columns {
    /// Hottest reading right now.
    pub hot: bool,
    /// Hottest reading in the span.
    pub max: bool,
    /// Coolest reading right now.
    pub cool: bool,
    /// Coolest reading in the span.
    pub min: bool,
}

impl Default for Columns {
    fn default() -> Self {
        Self { hot: true, max: true, cool: false, min: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub fahrenheit: bool,
    pub always_on_top: bool,
    pub compact: bool,
    /// The size of everything in the window, in percent of what Windows asks for.
    pub zoom: u32,
    pub graph_open: bool,
    /// Name the lines of the graph where they end.
    pub graph_labels: bool,
    /// The note under the graph on how to choose its lines has been closed.
    pub graph_tip_dismissed: bool,
    /// Span of the Max and Min figures, and of the graph.
    pub window_seconds: u32,
    /// Components showing their sensors.
    pub expanded: Vec<String>,
    /// Components and sensors drawn on the graph.
    pub graphed: Vec<String>,
    pub metrics: Metrics,
    /// Renamed from `columns` when Min and Max changed meaning, so old choices are not misread.
    #[serde(rename = "temperature_columns")]
    pub columns: Columns,
    pub hidden: Vec<String>,
    /// Show the hottest reading in the notification area.
    pub tray_icon: bool,
    /// The close button hides the widget, which keeps running behind the tray icon.
    pub close_to_tray: bool,
    /// Keep the open widget off the taskbar, leaving the tray icon as its button.
    pub hide_taskbar_button: bool,
    /// The first time the widget went to the tray, a notification said where to find it.
    /// Settings from before there was one belong to someone who knows by now.
    #[serde(default = "known")]
    pub tray_explained: bool,
    /// Open minimised at launch, as the Minimise button would.
    pub start_minimized: bool,
    /// Look for new versions at launch and once a day.
    pub check_updates: bool,
    /// Keep a line a minute with the readings on disk.
    pub keep_readings: bool,
    /// The minute in which the history was last cleared, as `Moment` numbers them.
    pub cleared: Option<i64>,
    /// Notices about the sensors that were closed for good.
    pub dismissed: Vec<String>,
    /// The version last run, so the first run after an update can say so.
    pub seen_version: Option<String>,
    pub position: Option<[f32; 2]>,
    /// Where the user left the window, and where it went from there to fit its screen.
    pub moved: Option<[[f32; 2]; 2]>,
}

fn known() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self {
            fahrenheit: false,
            always_on_top: false,
            compact: false,
            zoom: 100,
            graph_open: false,
            graph_labels: true,
            graph_tip_dismissed: false,
            window_seconds: 300,
            expanded: Vec::new(),
            graphed: vec!["cpu".into(), "gpu0".into()],
            metrics: Metrics::default(),
            columns: Columns::default(),
            hidden: Vec::new(),
            tray_icon: true,
            close_to_tray: false,
            hide_taskbar_button: true,
            tray_explained: false,
            start_minimized: false,
            check_updates: true,
            keep_readings: true,
            cleared: None,
            dismissed: Vec::new(),
            seen_version: None,
            position: None,
            moved: None,
        }
    }
}

impl Config {
    /// Whether to ask for administrator access when there is no other way to get it.
    /// Closing the notice about that means doing without.
    pub fn asks_for_access(&self) -> bool {
        !contains(&self.dismissed, NO_ACCESS)
    }

    fn path() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("THERMAL_EYE_CONFIG") {
            return Some(path.into());
        }
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join("ThermalEye").join("settings.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        let Ok(json) = serde_json::to_vec_pretty(self) else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, json);
    }
}

/// Adds or removes `key`, returning nothing because callers only flip state.
pub fn toggle(list: &mut Vec<String>, key: &str) {
    match list.iter().position(|item| item == key) {
        Some(index) => {
            list.remove(index);
        }
        None => list.push(key.to_owned()),
    }
}

/// Like `toggle`, but a removed key leaves its place empty for the next one, so
/// that the others keep theirs. Their colours on the graph depend on it.
pub fn toggle_place(list: &mut Vec<String>, key: &str) {
    let place = |wanted: &str| list.iter().position(|item| item == wanted);
    match (place(key), place("")) {
        (Some(taken), _) => list[taken].clear(),
        (None, Some(empty)) => list[empty] = key.to_owned(),
        (None, None) => list.push(key.to_owned()),
    }
}

pub fn contains(list: &[String], key: &str) -> bool {
    list.iter().any(|item| item == key)
}
