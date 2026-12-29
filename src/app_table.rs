//! The table: its header, a row for each component, and what an opened row shows.

use super::*;

const SENSOR_H: f32 = 26.0;
const CORES_PER_LINE: usize = 8;
const CORE_GAP: f32 = 4.0;
const CORE_TEXT_H: f32 = 13.5;
const EXTRA_COLUMNS: usize = 3;
const EXTRA_H: f32 = 20.0;
/// Room above and below what an opened row shows.
const OPENED_TOP: f32 = 6.0;
const OPENED_BOTTOM: f32 = 8.0;
/// Between a name and the first temperature.
const NAME_GAP: f32 = 10.0;

/// One sensor of an opened component. A die of the CPU counts as one, above its cores.
pub(super) struct Sensor<'a> {
    component: &'a Component,
    pub(super) row: &'a Row,
    note: Option<&'a str>,
    pub(super) die: bool,
}

pub(super) enum Item<'a> {
    Component(&'a Component),
    Sensor(Sensor<'a>),
    /// The cores of a die, and how tall each is.
    Cores(&'a [Core], f32),
    Extras(Vec<(String, String)>),
    Space(f32),
}

impl Item<'_> {
    pub(super) fn height(&self, grid: &Grid) -> f32 {
        match self {
            Item::Component(_) => grid.size.row_h,
            Item::Sensor(_) => SENSOR_H,
            Item::Cores(cores, height) => cores.len().div_ceil(CORES_PER_LINE) as f32 * (height + CORE_GAP),
            Item::Extras(values) => values.len().div_ceil(EXTRA_COLUMNS) as f32 * EXTRA_H,
            Item::Space(height) => *height,
        }
    }
}

impl ThermalEye {
    pub(super) fn items<'m>(&self, monitor: &'m Monitor) -> Vec<Item<'m>> {
        let usable = |id: Option<usize>| id.is_some_and(|id| monitor.history.series(id).has_data());
        let has_data = |row: &Row| usable(row.temp) || usable(row.usage);
        // Without the driver, or on some CPUs, there is no clock or power to leave room for.
        let core_height = |cores: &[Core]| {
            let clock = cores.iter().any(|core| usable(core.clock));
            let power = cores.iter().any(|core| usable(core.power));
            9.5 + CORE_TEXT_H * (1 + usize::from(clock) + usize::from(power)) as f32
        };

        let mut items = Vec::new();
        for component in self.visible(monitor) {
            items.push(Item::Component(component));
            if self.config.compact || !config::contains(&self.config.expanded, &component.key) {
                continue;
            }
            items.push(Item::Space(OPENED_TOP));
            for row in component.rows.iter().filter(|row| has_data(row)) {
                items.push(Item::Sensor(Sensor { component, row, note: None, die: false }));
                items.extend(extras(monitor, &row.extras));
            }
            for die in &component.dies {
                items.push(Item::Sensor(Sensor { component, row: &die.row, note: die.note.as_deref(), die: true }));
                items.push(Item::Cores(&die.cores, core_height(&die.cores)));
            }
            items.extend(extras(monitor, &component.extras));
            items.push(Item::Space(OPENED_BOTTOM));
        }
        items
    }

    pub(super) fn item(&mut self, ui: &mut Ui, grid: &Grid, monitor: &Monitor, item: &Item) {
        if let Item::Component(component) = item {
            return self.component_row(ui, grid, monitor, component);
        }
        // The rest is what an opened row shows, sunk below it.
        let (rect, response) = ui.allocate_exact_size(vec2(grid.width, item.height(grid)), Sense::hover());
        ui.painter().rect_filled(rect, 0.0, WELL);
        match item {
            Item::Component(_) | Item::Space(_) => {}
            Item::Sensor(sensor) => self.sensor_row(ui, grid, monitor, &response, sensor),
            Item::Cores(cores, height) => self.core_map(ui, grid, monitor, rect, cores, *height),
            Item::Extras(values) => {
                let words: Vec<String> = values.iter().map(|(label, value)| format!("{label} {value}")).collect();
                describe(&response, Role::Label, &words.join(", "), None);
                extras_row(ui, grid, rect, values);
            }
        }
    }

    /// Returns true when the button that clears the history, or then brings it back, is pressed.
    pub(super) fn table_header(&mut self, ui: &mut Ui, grid: &Grid) -> bool {
        let size = grid.size;
        let mut history_pressed = false;
        let (rect, _) = ui.allocate_exact_size(vec2(grid.width, size.header_h), Sense::hover());
        if self.config.compact {
            // No room for the selector, so this says which span the columns cover.
            if grid.temps.iter().any(|(reading, _)| reading.needs_span()) {
                let pos = pos2(rect.left() + size.name, baseline(rect.center().y, SMALL));
                write(ui.painter(), pos, Align::Min, &format!("Last {}", span_name(&self.config)), body(SMALL), MUTED);
            }
        } else {
            let mut x = rect.left() + size.name - 7.0;
            let place = |x: f32, width: f32| Rect::from_center_size(pos2(x + width / 2.0, rect.center().y), vec2(width, 24.0));
            for (name, seconds, width) in SPANS {
                if segment(ui, place(x, width), name, self.config.window_seconds == seconds) {
                    self.config.window_seconds = seconds;
                }
                x += width;
            }
            self.cleared.take_if(|(at, _)| at.elapsed() > UNDO_TIME);
            history_pressed = if self.cleared.is_some() {
                segment(ui, place(x, 38.0), "Undo", true)
            } else {
                icon_button(ui, place(x + 2.0, 24.0), icon::CLEAR, 12.0, None, "Clear the history")
            };
        }

        let head = |right: f32, width: f32, title: &str, help: &str| {
            let area = Rect::from_min_max(pos2(right - width, rect.top()), pos2(right, rect.bottom()));
            write(ui.painter(), pos2(right, baseline(rect.center().y, SMALL)), Align::Max, title, body(SMALL), MUTED);
            explain(ui, area, title, help);
        };
        for (reading, x) in &grid.temps {
            head(rect.left() + x, size.step.min(36.0), reading.title(), reading.help());
        }
        head(rect.left() + grid.usage.max, 40.0, "Usage", "How busy each part is right now, or how full for RAM");
        history_pressed
    }

    /// Draws a temperature in the colour it calls for, ending at `pos`.
    fn temperature(&self, ui: &Ui, pos: Pos2, celsius: Option<f32>, font: FontId, component: &Component) {
        match celsius {
            Some(value) => {
                let color = Heat::of(value, component.warn, component.critical).color();
                figure(ui.painter(), pos, &self.temp(value), font, color);
            }
            None => missing(ui, pos),
        }
    }

    /// What to say about a component that is, or just was, too warm.
    fn warning(&self, monitor: &Monitor, component: &Component) -> Option<(String, Color32)> {
        let heat = Heat::of(monitor.stats(component.high, WARNING_HOLD).high?, component.warn, component.critical);
        let state = match heat {
            Heat::Normal => return None,
            Heat::Warm => "Running hot",
            Heat::Critical => "Too hot",
        };
        Some((format!("{state}, limit {}", self.temp(component.critical)), heat.color()))
    }

    fn component_row(&mut self, ui: &mut Ui, grid: &Grid, monitor: &Monitor, component: &Component) {
        let size = grid.size;
        let compact = self.config.compact;
        let expandable = !compact && component.has_details();
        let open = config::contains(&self.config.expanded, &component.key);
        let sense = if expandable { Sense::click() } else { Sense::hover() };
        let (rect, response) = ui.allocate_exact_size(vec2(grid.width, size.row_h), sense);
        let x = |x: f32| rect.left() + x;
        let strips = Rangef::point(rect.top() + size.strips_y).expand(size.strip_h / 2.0);

        let seconds = self.config.window_seconds;
        let (high, low) = (monitor.stats(component.high, seconds), monitor.stats(component.low, seconds));
        let value = |reading: Reading| match reading {
            Reading::Avg => monitor.latest(component.avg),
            Reading::Hot => high.now,
            Reading::Max => high.high,
            Reading::Cool => low.now,
            Reading::Min => low.low,
        };
        let usage = component.usage.map(|id| monitor.latest(id));
        let warning = self.warning(monitor, component);

        if response.contains_pointer() {
            self.pointed = Some(component.key.clone());
        }
        if expandable {
            if response.hovered() {
                ui.painter().rect_filled(rect, 0.0, HOVER);
            }
            if response.clicked() {
                config::toggle(&mut self.config.expanded, &component.key);
            }
            let chevron = if open { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT };
            glyph(ui.painter(), pos2(x(size.name / 2.0), rect.top() + size.baseline - size.title * 0.35), chevron, 9.0, MUTED);
        }

        let line = rect.top() + size.baseline;
        let title = write(ui.painter(), pos2(x(size.name), line), Align::Min, &component.title, strong(size.title), TEXT);
        let below = pos2(x(size.name), rect.top() + size.strips_y);
        let room = size.temps - NAME_GAP - size.name;
        match &warning {
            Some((text, color)) if compact => {
                let place = pos2(title.right() + 10.0, title.center().y);
                glyph(ui.painter(), place, icon::WARNING, 11.0, *color);
                explain(ui, Rect::from_center_size(place, Vec2::splat(18.0)), ("warning", &component.key), text);
            }
            Some((text, color)) => {
                glyph(ui.painter(), below + vec2(6.0, 0.0), icon::WARNING, 11.0, *color);
                fitted(ui, pos2(below.x + 17.0, baseline(below.y, SMALL)), text, body(SMALL), *color, room - 17.0);
            }
            None if compact => {}
            None => {
                fitted(ui, pos2(below.x, baseline(below.y, SMALL)), &component.subtitle, body(SMALL), MUTED, room);
            }
        }

        for &(reading, right) in &grid.temps {
            let font = if reading == Reading::Avg { strong(size.hero) } else { body(size.other) };
            self.temperature(ui, pos2(x(right), line), value(reading), font, component);
        }
        let limits = (component.warn, component.critical);
        let bar = Rect::from_x_y_ranges(x(grid.strip.min)..=x(grid.strip.max), strips);
        strip(ui.painter(), bar, &self.heat_ramp, high.now, high.high, limits);
        explain(ui, bar.expand2(vec2(0.0, 7.0)), ("strip", &component.key), &self.strip_help(component, &high));

        if let Some(usage) = usage {
            let end = pos2(x(grid.usage.max), line);
            match usage {
                Some(usage) => _ = figure(ui.painter(), end, &percent(usage), strong(size.other), TEXT),
                None => missing(ui, end),
            }
            let bar = Rect::from_x_y_ranges(x(grid.usage.min)..=x(grid.usage.max), strips);
            meter(ui.painter(), bar, usage.unwrap_or(0.0));
            explain(ui, bar.expand2(vec2(0.0, 7.0)), ("usage", &component.key), usage_help(component.kind));
        }
        self.graph_dot(ui, grid, rect, &component.key, &component.title, component_color(component.kind));

        let readings = [("average", value(Reading::Avg)), ("hottest", high.now)];
        let mut words = self.spoken(&component.title, &readings, usage.flatten());
        if let Some((text, _)) = &warning {
            words.push_str(&format!(". {text}"));
        }
        describe(&response, if expandable { Role::Button } else { Role::Label }, &words, None);
        if expandable {
            ui.ctx().accesskit_node_builder(response.id, |node| node.set_expanded(open));
        }
        focus_ring(ui, &response, rect.shrink(1.0), 4.0);
    }

    /// A row in words, for screen readers.
    fn spoken(&self, name: &str, readings: &[(&str, Option<f32>)], usage: Option<f32>) -> String {
        let mut words = name.to_owned();
        for (what, celsius) in readings {
            words.push_str(&format!(", {what} {}", celsius.map_or("unknown".to_owned(), |value| self.temp(value))));
        }
        if let Some(usage) = usage {
            words.push_str(&format!(", usage {}", percent(usage)));
        }
        words
    }

    /// What the temperature strip shows, in words.
    fn strip_help(&self, component: &Component, high: &Stats) -> String {
        let mut help = String::new();
        if let (Some(now), Some(peak)) = (high.now, high.high) {
            help = format!("Hottest sensor: {} now", self.temp(now));
            if !is_live(&self.config) {
                help.push_str(&format!(", up to {} in the last {}", self.temp(peak), span_name(&self.config)));
            }
            help.push('\n');
        }
        help + &format!("Warning from {}, limit {}", self.temp(component.warn), self.temp(component.critical))
    }

    fn sensor_row(&mut self, ui: &Ui, grid: &Grid, monitor: &Monitor, response: &Response, sensor: &Sensor) {
        let &Sensor { component, row, note, die } = sensor;
        if response.contains_pointer() {
            self.pointed = Some(row.key.clone());
        }
        let rect = response.rect;
        let x = |x: f32| rect.left() + x;
        let line = baseline(rect.center().y, MEDIUM);
        let (name, note) = match row.label.split_once(" · ") {
            _ if row.label == "Tctl" => ("Tctl", Some("what the fans follow")),
            // A drive's second sensor: which one it is matters more than all of the name.
            Some((name, sensor)) => (name, Some(sensor)),
            None => (row.label.as_str(), note),
        };
        // A note follows the name, so the name gives up room for it.
        let note_width = note.map_or(0.0, |note| text_width(ui, note, &body(SMALL)) + 8.0);
        let room = grid.size.temps - NAME_GAP - grid.size.name - note_width;
        let font = if die { strong(MEDIUM) } else { body(MEDIUM) };
        let name = fitted(ui, pos2(x(grid.size.name), line), name, font, TEXT, room);
        if let Some(note) = note {
            write(ui.painter(), pos2(name.right() + 8.0, line), Align::Min, note, body(SMALL), MUTED);
        }

        let stats = row.temp.map(|id| monitor.stats(id, self.config.window_seconds));
        let usage = row.usage.and_then(|id| monitor.latest(id));
        let temperature = stats.as_ref().map(|stats| ("now", stats.now));
        describe(response, Role::Label, &self.spoken(&row.label, temperature.as_slice(), usage), None);
        if let Some(stats) = stats {
            for &(reading, right) in &grid.temps {
                let (value, font) = match reading {
                    Reading::Avg => (stats.now, strong(MEDIUM)),
                    Reading::Max => (stats.high, body(MEDIUM)),
                    Reading::Min => (stats.low, body(MEDIUM)),
                    // One sensor is its own hottest and coolest.
                    Reading::Hot | Reading::Cool => continue,
                };
                self.temperature(ui, pos2(x(right), line), value, font, component);
            }
        }
        if let Some(usage) = usage {
            figure(ui.painter(), pos2(x(grid.usage.max), line), &percent(usage), strong(MEDIUM), TEXT);
            let bar = Rect::from_x_y_ranges(x(grid.usage.min)..=x(grid.usage.max - 38.0), Rangef::point(rect.center().y).expand(1.5));
            meter(ui.painter(), bar, usage);
        }
        self.graph_dot(ui, grid, rect, &row.key, &row.label, self.series_color(&row.key));
    }

    /// The circle at the end of a row that puts it on the graph.
    fn graph_dot(&mut self, ui: &Ui, grid: &Grid, rect: Rect, key: &str, name: &str, color: Color32) {
        if !self.config.graph_open || self.config.compact {
            return;
        }
        let on = self.is_graphed(key);
        let center = pos2(rect.left() + grid.width - grid.size.margin / 2.0, rect.center().y);
        let area = Rect::from_center_size(center, Vec2::splat(26.0));
        let id = ui.scope_id().with(("dot", key));
        let tip = if on { "Take off the graph" } else { "Show on the graph" };
        let response = press(ui, area, id, Role::CheckBox, &format!("{name} on the graph"), Some(on)).on_hover_text(tip);
        if on {
            ui.painter().circle_filled(center, if response.hovered() { 6.0 } else { 5.0 }, color);
        } else {
            let edge = if response.hovered() { TEXT } else { EDGE };
            ui.painter().circle_stroke(center, 5.0, Stroke::new(1.25, edge));
        }
        focus_ring(ui, &response, area.shrink(3.0), 10.0);
        if response.clicked() {
            self.toggle_graphed(key);
        }
    }

    fn toggle_graphed(&mut self, key: &str) {
        config::toggle_place(&mut self.config.graphed, key);
        // Using one shows the tip has done its job.
        self.config.graph_tip_dismissed = true;
    }

    /// The cores of a die, side by side as cells that fill up with their usage.
    fn core_map(&mut self, ui: &Ui, grid: &Grid, monitor: &Monitor, rect: Rect, cores: &[Core], height: f32) {
        let left = rect.left() + grid.size.name;
        let pitch = (grid.usage.max - grid.size.name + CORE_GAP) / CORES_PER_LINE as f32;
        for (index, core) in cores.iter().enumerate() {
            let (line, column) = ((index / CORES_PER_LINE) as f32, (index % CORES_PER_LINE) as f32);
            let corner = pos2(left + pitch * column, rect.top() + (height + CORE_GAP) * line);
            self.core(ui, monitor, Rect::from_min_size(corner, vec2(pitch - CORE_GAP, height)), core);
        }
    }

    fn core(&mut self, ui: &Ui, monitor: &Monitor, cell: Rect, core: &Core) {
        let usage = monitor.latest(core.usage);
        let clock = core.clock.map(|id| monitor.stats(id, self.config.window_seconds)).unwrap_or_default();
        let power = core.power.and_then(|id| monitor.latest(id));
        let graphed = self.config.graph_open && self.is_graphed(&core.key);

        let id = ui.scope_id().with(("core", &core.key));
        let load = usage.map_or("—".to_owned(), percent);
        let name = format!("{}, usage {load}, {}", core.label, frequency(clock.now));
        let response = if self.config.graph_open {
            press(ui, cell, id, Role::CheckBox, &name, Some(graphed))
        } else {
            let response = ui.interact(cell, id, Sense::hover());
            describe(&response, Role::Label, &name, None);
            response
        };
        if response.contains_pointer() {
            self.pointed = Some(core.key.clone());
        }
        if response.clicked() {
            self.toggle_graphed(&core.key);
        }

        let round = 5.0;
        let painter = ui.painter();
        painter.rect_filled(cell, round, HOVER);
        let level = cell.bottom() - cell.height() * (usage.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
        painter.with_clip_rect(cell.with_min_y(level)).rect_filled(cell, round, RAISED_HOVER);
        if graphed {
            painter.rect_stroke(cell, round, Stroke::new(1.5, self.series_color(&core.key)), StrokeKind::Inside);
        } else if response.hovered() && self.config.graph_open {
            painter.rect_stroke(cell, round, Stroke::new(1.0, EDGE), StrokeKind::Inside);
        }
        focus_ring(ui, &response, cell, round);

        let mut line = pos2(cell.left() + 5.0, cell.top() + 15.5);
        write(painter, line, Align::Min, core.label.trim_start_matches("Core "), body(SMALL), MUTED);
        // A full cell needs no sign, which would crowd the number of the core.
        let load = if load == "100%" { "100" } else { &load };
        figure(painter, pos2(cell.right() - 5.0, line.y), load, strong(SMALL), TEXT);
        if let Some(clock) = clock.now {
            line.y += CORE_TEXT_H;
            write(painter, line, Align::Min, &format!("{:.1} GHz", clock / 1000.0), body(SMALL), TEXT);
        }
        if let Some(power) = power {
            line.y += CORE_TEXT_H;
            write(painter, line, Align::Min, &format!("{power:.1} W"), body(SMALL), SOFT);
        }

        response.on_hover_ui(|ui| {
            let mut help = format!("{}: {}", core.label, frequency(clock.now));
            if let (Some(low), Some(high), false) = (clock.low, clock.high, is_live(&self.config)) {
                let (low, high) = (frequency(Some(low)), frequency(Some(high)));
                help.push_str(&format!("\nBetween {low} and {high} in the last {}", span_name(&self.config)));
            }
            if self.config.graph_open {
                help.push_str(if graphed { "\nClick to take it off the graph" } else { "\nClick to show its usage on the graph" });
            }
            ui.label(help);
        });
    }
}

fn usage_help(kind: Kind) -> &'static str {
    match kind {
        Kind::Cpu => "How busy the processor is right now",
        Kind::Gpu => "How busy the graphics card is right now",
        Kind::Memory => "How full the memory is right now",
        Kind::Storage => "How busy the busiest drive is right now.\nOpen the row to see how full each one is",
        Kind::System => "",
    }
}

fn percent(usage: f32) -> String {
    format!("{:.0}%", usage.clamp(0.0, 100.0))
}

/// Where a reading would be.
fn missing(ui: &Ui, pos: Pos2) {
    figure(ui.painter(), pos, "—", body(MEDIUM), MUTED);
}

fn extras<'m>(monitor: &Monitor, extras: &[Extra]) -> Option<Item<'m>> {
    let values = extra_values(monitor, extras);
    (!values.is_empty()).then_some(Item::Extras(values))
}

fn extras_row(ui: &Ui, grid: &Grid, rect: Rect, values: &[(String, String)]) {
    let left = rect.left() + grid.size.name;
    let column = (grid.usage.max - grid.size.name) / EXTRA_COLUMNS as f32;
    for (index, (label, value)) in values.iter().enumerate() {
        let middle = rect.top() + EXTRA_H * ((index / EXTRA_COLUMNS) as f32 + 0.5);
        let pos = pos2(left + column * (index % EXTRA_COLUMNS) as f32, baseline(middle, SMALL));
        let label = write(ui.painter(), pos, Align::Min, label, body(SMALL), MUTED);
        write(ui.painter(), pos2(label.right() + 6.0, pos.y), Align::Min, value, strong(SMALL), TEXT);
    }
}

pub(super) fn frequency(megahertz: Option<f32>) -> String {
    match megahertz {
        None => "—".into(),
        Some(mhz) if mhz >= 1000.0 => format!("{:.2} GHz", mhz / 1000.0),
        Some(mhz) => format!("{mhz:.0} MHz"),
    }
}

/// Label and formatted value of each extra reading that currently has one.
/// Fan headers reading 0 RPM are skipped: most have nothing plugged in.
pub(super) fn extra_values(monitor: &Monitor, extras: &[Extra]) -> Vec<(String, String)> {
    extras
        .iter()
        .filter_map(|extra| match extra {
            Extra::Reading { label, series, unit } => {
                let value = monitor.latest(*series)?;
                let text = match unit {
                    Unit::Megahertz => frequency(Some(value)),
                    Unit::Watts => format!("{value:.0} W"),
                    Unit::Rpm if value < 1.0 && label != "Fan" => return None,
                    Unit::Rpm => format!("{value:.0} RPM"),
                };
                Some((label.clone(), text))
            }
            Extra::Capacity { label, used, total, to_gb } => {
                let (used, total) = (monitor.latest(*used)?, monitor.latest(*total)?);
                Some((label.clone(), format!("{:.1} / {:.1} GB", used * to_gb, total * to_gb)))
            }
            Extra::Space { free, total } => {
                let (free, total) = (monitor.latest(*free)?, monitor.latest(*total)?);
                Some(("Space".to_owned(), format!("{:.0} / {total:.0} GB used · {free:.0} GB free", total - free)))
            }
        })
        .collect()
}
