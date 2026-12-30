//! The table: its header, a row for each component, and what an opened row shows.

use eframe::egui::accesskit::Action;

use super::*;

pub(super) const SENSOR_H: f32 = 26.0;
const CORES_PER_LINE: usize = 8;
const CORE_GAP: f32 = 4.0;
const CORE_TEXT_H: f32 = 13.5;
const EXTRA_COLUMNS: usize = 3;
const EXTRA_H: f32 = 20.0;
/// Room above and below what an opened row shows.
pub(super) const OPENED_TOP: f32 = 6.0;
pub(super) const OPENED_BOTTOM: f32 = 8.0;
/// Between a name and the first temperature.
pub(super) const NAME_GAP: f32 = 10.0;
/// Between the two lines of a column's heading.
const HEAD_LINE: f32 = 12.0;

/// One sensor of an opened component. A die of the CPU counts as one, above its cores.
pub(super) struct Sensor<'a> {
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
    Power(&'a Power),
    /// What each part draws, under a heading, and how tall that is.
    PowerParts(&'a Power, f32),
    /// What was used on each of the last days.
    Days(&'a Power),
    Space(f32),
}

impl Item<'_> {
    pub(super) fn height(&self, grid: &Grid) -> f32 {
        match self {
            Item::Component(_) => grid.size.row_h,
            Item::Sensor(_) => SENSOR_H,
            Item::Cores(cores, height) => cores.len().div_ceil(CORES_PER_LINE) as f32 * (height + CORE_GAP),
            Item::Extras(values) => values.len().div_ceil(EXTRA_COLUMNS) as f32 * EXTRA_H,
            Item::Power(_) => grid.size.row_h,
            Item::PowerParts(_, height) => *height,
            Item::Days(_) => power::DAYS_H,
            Item::Space(height) => *height,
        }
    }
}

/// A row that may open to show more.
pub(super) struct OpenRow {
    pub(super) response: Response,
    expandable: bool,
    open: bool,
}

impl OpenRow {
    fn toggle(&self) -> Action {
        if self.open { Action::Collapse } else { Action::Expand }
    }

    /// Says the row to screen readers. Comes last, to go over what is on the row.
    pub(super) fn finish(&self, ui: &Ui, words: &str) {
        let response = &self.response;
        describe(response, if self.expandable { Role::Button } else { Role::Label }, words, None);
        if self.expandable {
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.set_expanded(self.open);
                node.add_action(self.toggle());
            });
        }
        focus_ring(ui, response, response.rect.shrink(1.0), 4.0);
    }
}

impl ThermalEye {
    pub(super) fn items<'m>(&self, monitor: &'m Monitor) -> Vec<Item<'m>> {
        let usable = |id: Option<usize>| id.is_some_and(|id| monitor.history.series(id).has_data());
        let has_data = |row: &Row| usable(row.temp) || usable(row.usage);
        // Without the driver, or on some CPUs, there is less to leave room for.
        let core_height = |cores: &[Core]| {
            let has = |reading: fn(&Core) -> Option<usize>| cores.iter().any(|core| usable(reading(core)));
            let lines = [has(|core| core.temp), has(|core| core.clock), has(|core| core.power)];
            9.5 + CORE_TEXT_H * (1 + lines.into_iter().filter(|line| *line).count()) as f32
        };

        let mut items = Vec::new();
        for component in self.visible(monitor) {
            items.push(Item::Component(component));
            if self.config.compact || !config::contains(&self.config.expanded, &component.key) {
                continue;
            }
            items.push(Item::Space(OPENED_TOP));
            for row in component.rows.iter().filter(|row| has_data(row)) {
                items.push(Item::Sensor(Sensor { row, note: None, die: false }));
                items.extend(extras(monitor, &row.extras));
            }
            for die in &component.dies {
                items.push(Item::Sensor(Sensor { row: &die.row, note: die.note.as_deref(), die: true }));
                items.push(Item::Cores(&die.cores, core_height(&die.cores)));
            }
            items.extend(extras(monitor, &component.extras));
            items.push(Item::Space(OPENED_BOTTOM));
        }
        items.extend(self.power_items(monitor));
        items
    }

    pub(super) fn item(&mut self, ui: &mut Ui, grid: &Grid, monitor: &Monitor, item: &Item) {
        if let Item::Component(component) = item {
            return self.component_row(ui, grid, monitor, component);
        }
        if let Item::Power(power) = item {
            return self.power_row(ui, grid, monitor, power);
        }
        // The rest is what an opened row shows, sunk below it.
        let (rect, response) = ui.allocate_exact_size(vec2(grid.width, item.height(grid)), Sense::hover());
        ui.painter().rect_filled(rect, 0.0, WELL);
        match item {
            Item::Component(_) | Item::Power(_) | Item::Space(_) => {}
            Item::PowerParts(power, _) => self.power_parts(ui, grid, monitor, rect, power),
            Item::Days(power) => power::days(ui, grid, monitor, rect, power),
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
        if !self.config.compact {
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

        // A column says what time it covers, because next to a selected span an average
        // or a peak could be of either.
        let lines = [-1.0, 1.0].map(|side| baseline(rect.center().y + side * HEAD_LINE / 2.0, SMALL));
        let head = |right: f32, width: f32, title: &str, time: &str, help: &str| {
            let area = Rect::from_min_max(pos2(right - width, rect.top()), pos2(right, rect.bottom()));
            write(ui.painter(), pos2(right, lines[0]), Align::Max, title, body(SMALL), SOFT);
            write(ui.painter(), pos2(right, lines[1]), Align::Max, time, body(SMALL), MUTED);
            explain(ui, area, title, help);
        };
        for (reading, x) in &grid.temps {
            let time = if reading.needs_span() { span_name(&self.config) } else { "now" };
            head(rect.left() + x, size.step.min(36.0), reading.title(), time, reading.help());
        }
        head(rect.left() + grid.usage.max, 40.0, "Usage", "now", "How busy each part is right now, or how full for RAM");
        history_pressed
    }

    /// Draws a temperature ending at `pos`.
    fn temperature(&self, ui: &Ui, pos: Pos2, celsius: Option<f32>, font: FontId, heat: Heat) {
        match celsius {
            Some(value) => _ = figure(ui.painter(), pos, &self.temp(value), font, heat.color()),
            None => missing(ui, pos),
        }
    }

    /// What a column shows of a sensor, or of a figure over several.
    pub(super) fn reading(&self, monitor: &Monitor, reading: Reading, id: usize) -> Option<f32> {
        let stats = monitor.stats(id, self.config.window_seconds);
        match reading {
            Reading::Avg | Reading::Hot | Reading::Cool => stats.now,
            Reading::Max => stats.high,
            Reading::Min => stats.low,
        }
    }

    /// One of a component's figures, and how it sits against the limits of the sensors behind it.
    pub(super) fn figure(&self, monitor: &Monitor, reading: Reading, component: &Component) -> (Option<f32>, Heat) {
        let (id, whole) = match reading {
            Reading::Avg => (component.avg, monitor.average_closeness(component).map(Heat::of)),
            Reading::Hot | Reading::Max => (component.high, None),
            Reading::Cool | Reading::Min => (component.low, None),
        };
        let value = self.reading(monitor, reading, id);
        // Any but the average is the reading of one sensor, which knows its own limit.
        let source = component.probes.iter().filter(|probe| self.reading(monitor, reading, probe.temp) == value);
        let heat = source.filter_map(|probe| Some(Heat::at(monitor.limit(probe.temp)?, value?))).max();
        (value, whole.or(heat).unwrap_or(Heat::Normal))
    }

    /// Makes room for a row that opens to show more, and opens or closes it when asked.
    pub(super) fn open_row(&mut self, ui: &mut Ui, grid: &Grid, key: &str, expandable: bool) -> OpenRow {
        let size = grid.size;
        let open = config::contains(&self.config.expanded, key);
        let row = OpenRow {
            response: ui
                .allocate_exact_size(vec2(grid.width, size.row_h), if expandable { Sense::click() } else { Sense::hover() })
                .1,
            expandable,
            open,
        };
        let (rect, response) = (row.response.rect, &row.response);
        if response.contains_pointer() {
            self.pointed = Some(key.to_owned());
        }
        if expandable {
            if response.hovered() {
                ui.painter().rect_filled(rect, 0.0, HOVER);
            }
            // A screen reader asks for this by name, which egui doesn't count as a click.
            if response.clicked() || ui.input(|input| input.has_accesskit_action_request(response.id, row.toggle())) {
                config::toggle(&mut self.config.expanded, key);
            }
            let chevron = if open { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT };
            let place = pos2(rect.left() + size.name / 2.0, rect.top() + size.baseline - size.title * 0.35);
            glyph(ui.painter(), place, chevron, 9.0, MUTED);
        }
        row
    }

    fn component_row(&mut self, ui: &mut Ui, grid: &Grid, monitor: &Monitor, component: &Component) {
        let size = grid.size;
        let compact = self.config.compact;
        let row = self.open_row(ui, grid, &component.key, !compact && component.has_details());
        let rect = row.response.rect;
        let x = |x: f32| rect.left() + x;
        let strips = Rangef::point(rect.top() + size.strips_y).expand(size.strip_h / 2.0);

        let usage = component.usage.map(|id| monitor.latest(id));
        // The name gives way if there is no room for all of it, never the numbers.
        let warning = monitor.trouble(component).map(|sensor| {
            let limit = Self::format_limit(self.config.fahrenheit, sensor.limit);
            (sensor.probe.name.as_str(), format!(" at {}, {limit}", self.temp(sensor.celsius)), Heat::of_trouble(&sensor).color())
        });

        let line = rect.top() + size.baseline;
        let title = write(ui.painter(), pos2(x(size.name), line), Align::Min, &component.title, strong(size.title), TEXT);
        let below = pos2(x(size.name), rect.top() + size.strips_y);
        let room = size.temps - NAME_GAP - size.name;
        match &warning {
            Some((name, numbers, color)) if compact => {
                let place = pos2(title.right() + 10.0, title.center().y);
                glyph(ui.painter(), place, icon::WARNING, 11.0, *color);
                explain(
                    ui,
                    Rect::from_center_size(place, Vec2::splat(18.0)),
                    ("warning", &component.key),
                    &format!("{name}{numbers}"),
                );
            }
            Some((name, numbers, color)) => {
                glyph(ui.painter(), below + vec2(6.0, 0.0), icon::WARNING, 11.0, *color);
                let start = pos2(below.x + 17.0, baseline(below.y, SMALL));
                let shown = fit_text(ui, name, &body(SMALL), room - 17.0 - text_width(ui, numbers, &body(SMALL)));
                let area = write(ui.painter(), start, Align::Min, &format!("{shown}{numbers}"), body(SMALL), *color);
                if shown != *name {
                    explain(ui, area, ("warning", &component.key), &format!("{name}{numbers}"));
                }
            }
            None if compact => {}
            None => {
                fitted(ui, pos2(below.x, baseline(below.y, SMALL)), &component.subtitle, body(SMALL), MUTED, room);
            }
        }

        for &(reading, right) in &grid.temps {
            let font = if reading == Reading::Avg { strong(size.hero) } else { body(size.other) };
            let (value, heat) = self.figure(monitor, reading, component);
            self.temperature(ui, pos2(x(right), line), value, font, heat);
        }
        let closest = monitor.closest(component, |id| monitor.latest(id));
        let peak = monitor.closest(component, |id| self.reading(monitor, Reading::Max, id));
        let bar = Rect::from_x_y_ranges(x(grid.strip.min)..=x(grid.strip.max), strips);
        let closeness = |sensor: &Option<Closest>| sensor.as_ref().map(Closest::closeness);
        strip(ui.painter(), bar, &self.heat_ramp, closeness(&closest), closeness(&peak));
        explain(ui, bar.expand2(vec2(0.0, 7.0)), ("strip", &component.key), &self.strip_help(closest, peak));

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

        let readings = [("average", monitor.latest(component.avg)), ("hottest", monitor.latest(component.high))];
        let mut words = self.spoken(&component.title, &readings, usage.flatten());
        if let Some((name, numbers, _)) = &warning {
            words.push_str(&format!(". {name}{numbers}"));
        }
        row.finish(ui, &words);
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
    fn strip_help(&self, now: Option<Closest>, peak: Option<Closest>) -> String {
        let peak = peak.filter(|_| !is_live(&self.config));
        let name = |sensor: &Closest| format!("{} at {}", sensor.probe.name, self.temp(sensor.celsius));
        let mut lines = Vec::new();
        if let Some(sensor) = &now {
            lines.push(format!("Closest to its limit: {}", name(sensor)));
        }
        if let Some(sensor) = &peak {
            lines.push(format!("In the last {}: {}", span_name(&self.config), name(sensor)));
        }
        match now.or(peak) {
            Some(sensor) => lines.push(self.limit_help(sensor.limit)),
            None => lines.push("How close this part is to its limit".to_owned()),
        }
        lines.join("\n")
    }

    fn limit_help(&self, limit: Limit) -> String {
        let source = if limit.typical { ", as is usual for this kind of sensor" } else { "" };
        format!("Warning from {}, {}{source}", self.temp(limit.warn), Self::format_limit(self.config.fahrenheit, limit))
    }

    fn sensor_row(&mut self, ui: &Ui, grid: &Grid, monitor: &Monitor, response: &Response, sensor: &Sensor) {
        let &Sensor { row, note, die } = sensor;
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

        let usage = row.usage.and_then(|id| monitor.latest(id));
        let temperature = row.temp.map(|id| ("now", monitor.latest(id)));
        describe(response, Role::Label, &self.spoken(&row.label, temperature.as_slice(), usage), None);
        if let Some(id) = row.temp {
            let limit = monitor.limit(id);
            // One sensor is its own hottest and coolest.
            for &(reading, right) in grid.temps.iter().filter(|(reading, _)| !matches!(reading, Reading::Hot | Reading::Cool)) {
                let value = self.reading(monitor, reading, id);
                let font = if reading == Reading::Avg { strong(MEDIUM) } else { body(MEDIUM) };
                let heat = limit.zip(value).map_or(Heat::Normal, |(limit, celsius)| Heat::at(limit, celsius));
                self.temperature(ui, pos2(x(right), line), value, font, heat);
            }
            if let Some(limit) = limit {
                let area = Rect::from_x_y_ranges(x(grid.strip.min)..=x(grid.strip.max), rect.y_range());
                explain(ui, area, ("limit", &row.key), &self.limit_help(limit));
            }
        }
        if let Some(usage) = usage {
            figure(ui.painter(), pos2(x(grid.usage.max), line), &percent(usage), strong(MEDIUM), TEXT);
            let bar =
                Rect::from_x_y_ranges(x(grid.usage.min)..=x(grid.usage.max - 38.0), Rangef::point(rect.center().y).expand(1.5));
            meter(ui.painter(), bar, usage);
        }
        self.graph_dot(ui, grid, rect, &row.key, &row.label, self.series_color(&row.key));
    }

    /// The circle at the end of a row that puts it on the graph.
    pub(super) fn graph_dot(&mut self, ui: &Ui, grid: &Grid, rect: Rect, key: &str, name: &str, color: Color32) {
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
        // Its only line is one of power.
        if key == POWER && self.is_graphed(key) {
            self.config.metrics.power = true;
        }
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
        let temp = core.temp.and_then(|id| monitor.latest(id));
        let clock = core.clock.map(|id| monitor.stats(id, self.config.window_seconds)).unwrap_or_default();
        let power = core.power.and_then(|id| monitor.latest(id));
        let graphed = self.config.graph_open && self.is_graphed(&core.key);

        let id = ui.scope_id().with(("core", &core.key));
        let load = usage.map_or("—".to_owned(), percent);
        let warmth = temp.map_or(String::new(), |celsius| format!(", {}", self.temp(celsius)));
        let speed = clock.now.map_or(String::new(), |clock| format!(", {}", frequency(clock)));
        let name = format!("{}{warmth}, usage {load}{speed}", core.label);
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
        // "3", or "P3" and "E3" where there are two kinds.
        write(painter, line, Align::Min, &core.label.replace("-Core ", "").replace("Core ", ""), body(SMALL), MUTED);
        // A full cell needs no sign, which would crowd the number of the core.
        let load = if load == "100%" { "100" } else { &load };
        figure(painter, pos2(cell.right() - 5.0, line.y), load, strong(SMALL), TEXT);
        if let Some(celsius) = temp {
            line.y += CORE_TEXT_H;
            let heat = core.temp.and_then(|id| monitor.limit(id)).map_or(Heat::Normal, |limit| Heat::at(limit, celsius));
            write(painter, line, Align::Min, &self.temp(celsius), body(SMALL), heat.color());
        }
        if let Some(clock) = clock.now {
            line.y += CORE_TEXT_H;
            write(painter, line, Align::Min, &format!("{:.1} GHz", clock / 1000.0), body(SMALL), TEXT);
        }
        if let Some(power) = power {
            line.y += CORE_TEXT_H;
            write(painter, line, Align::Min, &format!("{power:.1} W"), body(SMALL), SOFT);
        }

        response.on_hover_ui(|ui| {
            let now = [clock.now.map(frequency), temp.map(|celsius| self.temp(celsius))];
            let now = now.into_iter().flatten().collect::<Vec<_>>().join(", ");
            let mut help = if now.is_empty() { core.label.clone() } else { format!("{}: {now}", core.label) };
            if !is_live(&self.config) {
                let span = span_name(&self.config);
                if let (Some(low), Some(high)) = (clock.low, clock.high) {
                    help.push_str(&format!("\nBetween {} and {} in the last {span}", frequency(low), frequency(high)));
                }
                if let Some(high) = core.temp.and_then(|id| self.reading(monitor, Reading::Max, id)) {
                    help.push_str(&format!("\nUp to {} in the last {span}", self.temp(high)));
                }
            }
            if self.config.graph_open {
                help.push_str(if graphed { "\nClick to take it off the graph" } else { "\nClick to show it on the graph" });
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
pub(super) fn missing(ui: &Ui, pos: Pos2) {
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

pub(super) fn frequency(megahertz: f32) -> String {
    if megahertz >= 1000.0 { format!("{:.2} GHz", megahertz / 1000.0) } else { format!("{megahertz:.0} MHz") }
}

/// Label and formatted value of each extra reading that has one, or had one when the
/// readings stopped, so that nothing moves then.
/// Fan headers reading 0 RPM are skipped: most have nothing plugged in.
pub(super) fn extra_values(monitor: &Monitor, extras: &[Extra]) -> Vec<(String, String)> {
    let last = |id: usize| monitor.history.series(id).latest();
    let current = |(label, text): (String, String)| (label, if monitor.is_connected() { text } else { "—".to_owned() });
    extras
        .iter()
        .filter_map(|extra| match extra {
            Extra::Reading { label, series, unit } => {
                let value = last(*series)?;
                let text = match unit {
                    Unit::Megahertz => frequency(value),
                    Unit::Watts => format!("{value:.0} W"),
                    Unit::Rpm if value < 1.0 && label != "Fan" => return None,
                    Unit::Rpm => format!("{value:.0} RPM"),
                };
                Some((label.clone(), text))
            }
            Extra::Capacity { label, used, total, to_gb } => {
                let (used, total) = (last(*used)?, last(*total)?);
                Some((label.clone(), format!("{:.1} / {:.1} GB", used * to_gb, total * to_gb)))
            }
            Extra::Space { free, total } => {
                let (free, total) = (last(*free)?, last(*total)?);
                Some(("Space".to_owned(), format!("{:.0} / {total:.0} GB used · {free:.0} GB free", total - free)))
            }
        })
        .map(current)
        .collect()
}
