//! The settings panel, opened from the title bar.

use super::*;
use crate::diagnostics;

const HEADING_H: f32 = 36.0;
const ROW_H: f32 = 32.0;
const CONTROL_H: f32 = 24.0;
/// Room for the line between two groups of settings.
const RULE_H: f32 = 13.0;
const GAP: f32 = 4.0;

/// Lays out one setting per row: a label, a hint after it, and a control at the right.
struct Form<'a> {
    ui: &'a Ui,
    /// The row's area, moved down as rows are added.
    row: Rect,
    left: f32,
    right: f32,
}

impl Form<'_> {
    fn advance(&mut self, height: f32) -> Rect {
        let row = self.row.with_max_y(self.row.top() + height);
        self.row = self.row.translate(vec2(0.0, height));
        row
    }

    fn rule(&mut self) {
        let y = self.advance(RULE_H).center().y;
        self.ui.painter().hline(self.left..=self.right, y, Stroke::new(1.0, RULE));
    }

    /// Writes the label and hint of a row, up to `end`. Returns where they end.
    fn words(&self, row: Rect, label: &str, hint: &str, end: f32) -> f32 {
        let line = baseline(row.center().y, MEDIUM);
        let label = write(self.ui.painter(), pos2(self.left, line), Align::Min, label, body(MEDIUM), TEXT);
        if hint.is_empty() {
            return label.right();
        }
        let left = label.right() + 10.0;
        fitted(self.ui, pos2(left, line), hint, body(SMALL), MUTED, end - left).right()
    }

    /// The words of a row whose control has a name of its own.
    fn label(&self, row: Rect, label: &str, hint: &str, end: f32) -> f32 {
        read_out(self.ui, row.with_max_x(end), label, format!("{label} {hint}").trim_end());
        self.words(row, label, hint, end)
    }

    /// A switch. The whole row works it. Returns true when it is clicked.
    fn switch(&mut self, label: &str, hint: &str, on: bool) -> bool {
        self.switch_beside(label, hint, on, None).0
    }

    /// The same with a button before it. Returns which of the two is clicked.
    fn switch_beside(&mut self, label: &str, hint: &str, on: bool, text: Option<&str>) -> (bool, bool) {
        let row = self.advance(ROW_H);
        let response = press(self.ui, row, self.ui.scope_id().with(("switch", label)), Role::Switch, label, Some(on));
        self.ui.ctx().accesskit_node_builder(response.id, |node| node.set_description(hint));
        if response.hovered() {
            self.ui.painter().rect_filled(row, 0.0, HOVER);
        }
        let knob = Rect::from_min_max(pos2(self.right - 36.0, row.center().y - 9.0), pos2(self.right, row.center().y + 9.0));
        let mut end = knob.left() - 10.0;
        switch(self.ui, knob, on, response.hovered());
        focus_ring(self.ui, &response, row.shrink2(vec2(8.0, 1.0)), 5.0);
        let pressed = text.is_some_and(|text| {
            let width = text_width(self.ui, text, &strong(SMALL)) + 24.0;
            let place = Rect::from_min_max(
                pos2(end - width, row.center().y - CONTROL_H / 2.0),
                pos2(end, row.center().y + CONTROL_H / 2.0),
            );
            end = place.left() - 10.0;
            button(self.ui, place, text)
        });
        self.words(row, label, hint, end);
        (response.clicked(), pressed)
    }

    /// Buttons, or just the words while there is nothing to press. Returns the one clicked.
    fn buttons(&mut self, label: &str, hint: &str, texts: &[&str]) -> Option<usize> {
        let row = self.advance(ROW_H);
        let widths: Vec<f32> = texts.iter().map(|text| text_width(self.ui, text, &strong(SMALL)) + 24.0).collect();
        let mut left = self.right + GAP - widths.iter().map(|width| width + GAP).sum::<f32>();
        self.label(row, label, hint, left - 10.0);
        let mut clicked = None;
        for (index, (text, width)) in texts.iter().zip(widths).enumerate() {
            let place = Rect::from_min_size(pos2(left, row.center().y - CONTROL_H / 2.0), vec2(width, CONTROL_H));
            if button(self.ui, place, text) {
                clicked = Some(index);
            }
            left += width + GAP;
        }
        clicked
    }

    /// Chips to tick, over as many lines as they need. Returns the one clicked.
    fn chips(&mut self, label: &str, hint: &str, chips: &[(&str, bool, String)]) -> Option<usize> {
        let row = self.advance(ROW_H);
        let mut start = self.label(row, label, hint, self.right) + 12.0;
        let widths: Vec<f32> = chips.iter().map(|(text, ..)| text_width(self.ui, text, &strong(SMALL)) + 32.0).collect();
        let mut clicked = None;
        let (mut line, mut first) = (row, 0);
        while first < chips.len() {
            // As many as fit, and at least one.
            let mut width = widths[first];
            let mut end = first + 1;
            while end < chips.len() && start + width + GAP + widths[end] <= self.right {
                width += GAP + widths[end];
                end += 1;
            }
            let mut x = self.right - width;
            for (index, (text, on, help)) in chips.iter().enumerate().take(end).skip(first) {
                let place = Rect::from_min_size(pos2(x, line.center().y - CONTROL_H / 2.0), vec2(widths[index], CONTROL_H));
                let mut response = check_chip(self.ui, place, text, *on);
                if !help.is_empty() {
                    response = response.on_hover_text(help);
                }
                if response.clicked() {
                    clicked = Some(index);
                }
                x += widths[index] + GAP;
            }
            (first, start) = (end, self.left);
            if first < chips.len() {
                line = self.advance(CONTROL_H + GAP);
            }
        }
        clicked
    }
}

/// How much of the hardware can be read.
fn sensor_access(monitor: &Monitor) -> &'static str {
    match &monitor.link {
        Link::Starting => "Starting",
        Link::AwaitingConsent => "Waiting for permission",
        Link::Lost(_) => "Disconnected",
        Link::Connected { elevated: false } => "Limited: not running as administrator",
        Link::Connected { elevated: true } => match monitor.pawnio {
            PawnIo::Missing => "Limited: PawnIO driver not installed",
            PawnIo::Outdated => "Limited: PawnIO driver too old",
            PawnIo::Installed if monitor.cpu_stays_blank() => "Limited: no CPU temperature",
            PawnIo::Installed => "Full access",
        },
    }
}

impl ThermalEye {
    /// Draws the settings and returns their height.
    pub(super) fn settings_panel(&mut self, ui: &mut Ui, grid: &Grid, monitor: &Monitor) -> f32 {
        let area = Rect::from_min_size(ui.cursor().min, vec2(grid.width, HEADING_H));
        let mut form = Form { ui, row: area, left: area.left() + grid.size.name, right: area.right() - grid.size.name };

        let heading = form.advance(HEADING_H);
        write(ui.painter(), pos2(form.left, baseline(heading.center().y, LARGE)), Align::Min, "Settings", strong(LARGE), TEXT);
        let done = Rect::from_center_size(pos2(form.right - 28.0, heading.center().y), vec2(56.0, CONTROL_H));
        if button(ui, done, "Done") {
            self.settings_open = false;
        }
        // The notice about it has the same button, until it is closed.
        let closed = sensor_notice(monitor).filter(|notice| notice.is_among(&self.config.dismissed));
        let action = closed.and_then(|notice| notice.action);
        let texts: Vec<_> = action.iter().map(|(text, _)| *text).collect();
        if form.buttons("Sensor access", sensor_access(monitor), &texts).is_some()
            && let Some((_, command)) = action
        {
            self.ask_for(command);
        }
        form.rule();
        self.display_settings(&mut form, monitor);
        form.rule();
        self.window_settings(&mut form, monitor);
        form.rule();
        self.upkeep_settings(&mut form, monitor);

        let height = form.row.top() - area.top();
        ui.advance_cursor_after_rect(area.with_max_y(area.top() + height));
        height
    }

    fn display_settings(&mut self, form: &mut Form, monitor: &Monitor) {
        let row = form.advance(ROW_H);
        form.label(row, "Temperature unit", "", form.right);
        for (text, fahrenheit, right) in [("°C", false, 58.0), ("°F", true, 18.0)] {
            let center = pos2(form.right - right, row.center().y);
            let place = Rect::from_center_size(center, vec2(36.0, CONTROL_H));
            if segment(form.ui, place, text, self.config.fahrenheit == fahrenheit) {
                self.config.fahrenheit = fahrenheit;
            }
        }

        let shown = |key: &str| !config::contains(&self.config.hidden, key);
        let mut chips: Vec<_> = monitor.components.iter().map(|c| (c.title.as_str(), shown(&c.key), String::new())).collect();
        if known_power(monitor).is_some() {
            chips.push(("Power", shown(POWER), String::new()));
        }
        if let Some(clicked) = form.chips("Components", "", &chips) {
            let key = monitor.components.get(clicked).map_or(POWER, |component| &component.key);
            config::toggle(&mut self.config.hidden, key);
        }

        let columns = &mut self.config.columns;
        let optional: Vec<_> = Reading::ALL.into_iter().filter(|reading| reading.setting(columns).is_some()).collect();
        let help = |reading: Reading| {
            let live = if reading.needs_span() { ".\nLive has no span, so it leaves this out" } else { "" };
            format!("{}{live}", reading.help())
        };
        let chips: Vec<_> = optional
            .iter()
            .map(|reading| (reading.title(), reading.setting(columns).is_some_and(|on| *on), help(*reading)))
            .collect();
        let hint = if self.config.window_seconds == SPANS[0].1 { "Live leaves out Max and Min" } else { "Avg always shows" };
        if let Some(on) = form.chips("Columns", hint, &chips).and_then(|clicked| optional[clicked].setting(columns)) {
            *on = !*on;
        }

        if form.switch("Graph labels", "Names at the ends of the lines", self.config.graph_labels) {
            self.config.graph_labels = !self.config.graph_labels;
        }

        let zoom = &mut self.config.zoom;
        let hint = match *zoom {
            LEAST_ZOOM => format!("{LEAST_ZOOM}%, the least there is"),
            now if now == self.most_zoom => format!("{now}%, the most that fits"),
            now => format!("{now}%, or press Ctrl and + or −"),
        };
        match form.buttons("Zoom", &hint, &["Reset", "Smaller", "Larger"]) {
            Some(0) => *zoom = 100,
            Some(1) => *zoom -= ZOOM_STEP,
            Some(_) => *zoom += ZOOM_STEP,
            None => {}
        }
    }

    fn window_settings(&mut self, form: &mut Form, monitor: &Monitor) {
        if form.switch("Start with Windows", "", monitor.autostart) {
            let _ = self.commands.send(Command::SetAutostart(!monitor.autostart));
        }
        let config = &mut self.config;
        let tray = config.tray_icon;
        let needs_tray = |hint| if tray { hint } else { "Needs the temperature in tray" };
        let switches = [
            ("Start minimised", "", &mut config.start_minimized),
            // New icons start out in the overflow, so say where to look.
            ("Temperature in tray", "Windows may hide it under ^ at first", &mut config.tray_icon),
            ("Hide taskbar button", needs_tray("Open it from the tray icon instead"), &mut config.hide_taskbar_button),
            ("Close to tray", needs_tray("Exit from the tray icon's menu"), &mut config.close_to_tray),
        ];
        for (label, hint, on) in switches {
            if form.switch(label, hint, *on) {
                *on = !*on;
            }
        }
    }

    fn upkeep_settings(&mut self, form: &mut Form, monitor: &Monitor) {
        if form.switch("Check for updates", "", self.config.check_updates) {
            self.config.check_updates = !self.config.check_updates;
            let _ = self.commands.send(Command::SetAutomaticUpdates(self.config.check_updates));
        }

        let check = Some(("Check now", Command::CheckForUpdate));
        let (status, action) = match &monitor.update {
            UpdateState::Idle => (String::new(), check),
            UpdateState::Checking => ("Checking…".to_owned(), None),
            UpdateState::UpToDate => ("Up to date".to_owned(), check),
            UpdateState::Downloading(version) => (format!("Downloading {version}…"), None),
            UpdateState::Ready(version) => (format!("{version} is ready"), Some(("Install", Command::InstallUpdate))),
            UpdateState::Installing(version) => (format!("Installing {version}…"), None),
            UpdateState::Failed(reason) => (reason.clone(), check),
        };
        let version = format!("Version {}", update::CURRENT_VERSION);
        let texts: Vec<_> = action.iter().map(|(text, _)| *text).collect();
        if form.buttons(&version, &status, &texts).is_some()
            && let Some((_, command)) = action
        {
            let _ = self.commands.send(command);
        }

        let keep = self.config.keep_readings;
        let hint = format!("A line a minute, for {} days", record::KEPT_DAYS);
        let (switched, opened) = form.switch_beside("Save readings", &hint, keep, Some("Open folder"));
        if switched {
            self.config.keep_readings = !keep;
            let _ = self.commands.send(Command::KeepReadings(!keep));
        }
        if opened {
            let _ = self.commands.send(Command::OpenReadings);
        }

        let copied = self.copied_at.is_some_and(|at| at.elapsed() < COPIED_NOTE_TIME);
        let hint = if copied { "Copied, ready to paste" } else { "" };
        if let Some(clicked) = form.buttons("Report a problem", hint, &["Copy details", "Open GitHub"]) {
            // Either way: what the page on GitHub asks for is these details.
            form.ui.ctx().copy_text(diagnostics::report(monitor));
            self.copied_at = Some(Instant::now());
            form.ui.ctx().request_repaint_after(COPIED_NOTE_TIME);
            if clicked == 1 {
                let _ = self.commands.send(Command::OpenReportPage);
            }
        }
    }
}
