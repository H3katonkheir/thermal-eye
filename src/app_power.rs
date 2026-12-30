//! The power row: what the parts draw now, and what they used over the span and by day.

use super::table::{Item, NAME_GAP, OPENED_BOTTOM, OPENED_TOP, SENSOR_H, missing};
use super::*;
use crate::day::{Day, Moment};

/// Of the headings over the parts.
const HEAD_H: f32 = 22.0;
pub(super) const DAYS_H: f32 = 78.0;
const DAYS: i32 = 30;
/// Room beside the bars for the figure at the top of their scale.
const DAYS_AXIS: f32 = 48.0;
const DAY_NAMES_H: f32 = 18.0;
const DAY_BAR_W: f32 = 9.0;
/// Between the columns of the parts, and the least room for a watt figure in the table.
const COLUMN: f32 = 68.0;
pub(super) const TOGETHER: &str = "Together";
const OTHER: &str = "No longer in the PC";
const OTHER_COLOR: Color32 = MUTED;

impl ThermalEye {
    /// The power row and what it shows when opened.
    pub(super) fn power_items<'m>(&self, monitor: &'m Monitor) -> Vec<Item<'m>> {
        let Some(power) = self.visible_power(monitor) else { return Vec::new() };
        let mut items = vec![Item::Power(power)];
        if self.config.compact || !config::contains(&self.config.expanded, POWER) {
            return items;
        }
        let today = Moment::now().day;
        let used = |days: i32| energy(monitor.energy.until(today, days));
        items.extend([Item::Space(OPENED_TOP), Item::PowerParts(power, parts_height(monitor, power))]);
        let totals = [("Today", 1), ("7 days", 7), ("30 days", DAYS)];
        items.push(Item::Extras(totals.map(|(label, days)| (label.to_owned(), used(days))).to_vec()));
        // One bar tells nothing that the line above doesn't.
        if (1..DAYS).any(|ago| monitor.energy.on(today.before(ago)) > 0.0) {
            items.push(Item::Days);
        }
        items.push(Item::Space(OPENED_BOTTOM));
        items
    }

    pub(super) fn power_row(&mut self, ui: &mut Ui, grid: &Grid, monitor: &Monitor, power: &Power) {
        let size = grid.size;
        let compact = self.config.compact;
        let row = self.open_row(ui, grid, POWER, !compact);
        let rect = row.response.rect;
        let x = |x: f32| rect.left() + x;
        let line = rect.top() + size.baseline;
        let below = baseline(rect.top() + size.strips_y, SMALL);

        write(ui.painter(), pos2(x(size.name), line), Align::Min, "Power", strong(size.title), TEXT);
        let measured = measured(monitor, power);
        if !compact {
            let room = size.temps - NAME_GAP - size.name;
            fitted(ui, pos2(x(size.name), below), &format!("{measured} only"), body(SMALL), MUTED, room);
        }

        // One figure, so it has no hottest or coolest, like a single sensor.
        let columns = grid.temps.iter().filter(|(reading, _)| !matches!(reading, Reading::Hot | Reading::Cool));
        let font = |reading: Reading| if reading == Reading::Avg { strong(size.hero) } else { body(size.other) };
        let figures: Vec<_> =
            columns.map(|&(reading, right)| (x(right), self.reading(monitor, reading, power.total), font(reading))).collect();
        let whole = |watts: f32| format!("{watts:.0} W");
        // Next to each other only the first has room for its unit, which goes for the others too.
        let fits = figures.windows(2).all(|pair| {
            let (right, watts, font) = &pair[1];
            right - text_width(ui, &whole(watts.unwrap_or(0.0)), font) > pair[0].0 + 6.0
        });
        for (index, (right, watts, font)) in figures.into_iter().enumerate() {
            let text = watts.map(|watts| if fits || index == 0 { whole(watts) } else { format!("{watts:.0}") });
            match text {
                Some(text) => _ = figure(ui.painter(), pos2(right, line), &text, font, TEXT),
                None => missing(ui, pos2(right, line)),
            }
        }
        // Live has no span to add anything up over.
        let used = (!is_live(&self.config)).then(|| {
            let used = energy(monitor.used(power.energy, self.config.window_seconds));
            (used, format!("last {}", span_name(&self.config)))
        });
        let end = pos2(x(grid.usage.max), line);
        match &used {
            Some((used, _)) if compact => {
                // As in the headings, which is all there is room for.
                let words = write(ui.painter(), end, Align::Max, span_name(&self.config), body(SMALL), MUTED);
                figure(ui.painter(), pos2(words.left() - 4.0, line), used, strong(size.other), TEXT);
            }
            Some((used, span)) => {
                figure(ui.painter(), end, used, strong(size.other), TEXT);
                write(ui.painter(), pos2(end.x, below), Align::Max, span, body(SMALL), MUTED);
            }
            None => {}
        }
        let help = format!(
            "What the {measured} draw, going by their own sensors.\n\
             Drives, fans, the motherboard, the screen and what the power \
             supply loses are not measured, so the PC uses more"
        );
        let help = if power_parts(monitor, power).count() == 1 { help.replacen(" draw,", " draws,", 1) } else { help };
        // Only over the name, or it would cover what the row opens to show.
        let name = Rect::from_x_y_ranges(x(size.name)..=x(size.temps - NAME_GAP), rect.y_range());
        explain(ui, name, "power", &help);
        self.graph_dot(ui, grid, rect, POWER, "Power", POWER_COLOR);

        let now = monitor.latest(power.total).map_or("unknown".to_owned(), |watts| format!("{watts:.0} W"));
        let used = used.map_or(String::new(), |(used, span)| format!(", {used} in the {span}"));
        row.finish(ui, &format!("Power, {measured} only, now {now}{used}"));
    }

    /// What each part draws and used, over the selected span.
    pub(super) fn power_parts(&self, ui: &Ui, grid: &Grid, monitor: &Monitor, rect: Rect, power: &Power) {
        let span = span_name(&self.config);
        let mut heads = vec!["Now".to_owned()];
        // Live has no span to say anything about.
        if !is_live(&self.config) {
            heads.extend(["Avg", "Max", "Used"].map(|head| format!("{head} {span}")));
        }
        let right = |column: usize| rect.left() + grid.usage.max - COLUMN * (heads.len() - 1 - column) as f32;
        let line = baseline(rect.top() + HEAD_H / 2.0, SMALL);
        for (column, head) in heads.iter().enumerate() {
            write(ui.painter(), pos2(right(column), line), Align::Max, head, body(SMALL), SOFT);
        }

        let parts = power_parts(monitor, power)
            .map(|part| (part.title.as_str(), part.series, part.energy, Some(component_color(part.kind))));
        let mut rows: Vec<_> = parts.collect();
        if rows.len() > 1 {
            rows.push((TOGETHER, power.total, power.energy, None));
        }
        for (index, (title, series, joules, color)) in rows.into_iter().enumerate() {
            let row = Rect::from_min_size(rect.min + vec2(0.0, HEAD_H + SENSOR_H * index as f32), vec2(rect.width(), SENSOR_H));
            let line = baseline(row.center().y, MEDIUM);
            let name = row.left() + grid.size.name;
            // The key to the bars of the days, in the colours that the graph has.
            if let Some(color) = color {
                ui.painter().rect_filled(Rect::from_center_size(pos2(name + 4.0, row.center().y), Vec2::splat(8.0)), 2.0, color);
            }
            write(ui.painter(), pos2(name + 16.0, line), Align::Min, title, body(MEDIUM), TEXT);

            let stats = monitor.stats(series, self.config.window_seconds);
            let watts = |watts: Option<f32>| watts.map(|watts| format!("{watts:.0} W"));
            let used = Some(energy(monitor.used(joules, self.config.window_seconds)));
            let figures = [watts(stats.now), watts(stats.avg), watts(stats.high), used];
            let mut words = title.to_owned();
            for (column, (head, text)) in heads.iter().zip(figures).enumerate() {
                let end = pos2(right(column), line);
                match &text {
                    Some(text) => {
                        _ = figure(ui.painter(), end, text, if column == 0 { strong(MEDIUM) } else { body(MEDIUM) }, TEXT)
                    }
                    None => missing(ui, end),
                }
                words.push_str(&format!(", {} {}", head.to_lowercase(), text.as_deref().unwrap_or("unknown")));
            }
            read_out(ui, row, ("power", title), &words);
        }
    }
}

/// The parts that have said what they draw. A processor doesn't without the driver.
fn power_parts<'m>(monitor: &'m Monitor, power: &'m Power) -> impl Iterator<Item = &'m crate::model::PowerPart> {
    power.parts.iter().filter(|part| monitor.history.series(part.series).has_data())
}

/// As in "CPU and GPU".
fn measured(monitor: &Monitor, power: &Power) -> String {
    let titles: Vec<&str> = power_parts(monitor, power).map(|part| part.title.as_str()).collect();
    match titles.split_last() {
        Some((last, [])) => (*last).to_owned(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

fn parts_height(monitor: &Monitor, power: &Power) -> f32 {
    let parts = power_parts(monitor, power).count();
    HEAD_H + SENSOR_H * (parts + usize::from(parts > 1)) as f32
}

/// Three figures or so, in the unit that suits.
pub(super) fn energy(watt_hours: f64) -> String {
    match watt_hours {
        ..0.05 => "0 Wh".to_owned(),
        ..9.95 => format!("{watt_hours:.1} Wh"),
        ..999.5 => format!("{watt_hours:.0} Wh"),
        ..9_995.0 => format!("{:.2} kWh", watt_hours / 1000.0),
        ..99_950.0 => format!("{:.1} kWh", watt_hours / 1000.0),
        _ => format!("{:.0} kWh", watt_hours / 1000.0),
    }
}

/// The top of the bars' scale, in watt-hours.
fn round_up(watt_hours: f64) -> f64 {
    let unit = 10_f64.powf(watt_hours.max(1.0).log10().floor());
    [1.0, 2.0, 5.0, 10.0].map(|step| step * unit).into_iter().find(|top| watt_hours <= *top).unwrap_or(10.0 * unit)
}

/// What each component used on a day, with its name and colour, and in one figure what
/// others did that are no longer in the PC.
fn used_on(monitor: &Monitor, day: Day) -> Vec<(&str, Color32, f64)> {
    let of = |c: &'_ Component| monitor.energy.of(day, &c.meter);
    let mut used: Vec<_> = monitor.components.iter().map(|c| (c.title.as_str(), component_color(c.kind), of(c))).collect();
    let rest = monitor.energy.on(day) - used.iter().map(|(_, _, used)| used).sum::<f64>();
    // Adding in another order can leave a trace of nothing.
    used.push((OTHER, OTHER_COLOR, if rest > 0.001 { rest } else { 0.0 }));
    used.retain(|(_, _, used)| *used > 0.0);
    used
}

/// A bar for each of the last days, split into the parts.
pub(super) fn days(ui: &Ui, grid: &Grid, monitor: &Monitor, rect: Rect) {
    let today = Moment::now().day;
    let most = (0..DAYS).map(|ago| monitor.energy.on(today.before(ago))).fold(0.0, f64::max);
    let top = round_up(most);
    let plot = Rect::from_min_max(
        pos2(rect.left() + grid.size.name + DAYS_AXIS, rect.top() + 12.0),
        pos2(rect.left() + grid.usage.max, rect.bottom() - DAY_NAMES_H),
    );
    let painter = ui.painter();
    for (y, watt_hours) in [(plot.top(), top), (plot.bottom(), 0.0)] {
        painter.hline(plot.x_range(), y, Stroke::new(1.0, RULE));
        // In whole figures, as the scale ends at one.
        let label = if watt_hours >= 1000.0 { format!("{} kWh", watt_hours / 1000.0) } else { format!("{watt_hours} Wh") };
        let end = pos2(plot.left() - 8.0, baseline(y, SMALL));
        write(painter, end, Align::Max, &label, body(SMALL), MUTED);
    }
    let line = baseline(rect.bottom() - DAY_NAMES_H / 2.0 + 2.0, SMALL);
    write(painter, pos2(plot.left(), line), Align::Min, &today.before(DAYS - 1).short(), body(SMALL), MUTED);
    write(painter, pos2(plot.right(), line), Align::Max, "today", body(SMALL), MUTED);

    let pitch = plot.width() / DAYS as f32;
    let mut words = Vec::new();
    for ago in 0..DAYS {
        let day = today.before(ago);
        let slot = Rect::from_min_size(pos2(plot.right() - pitch * (ago + 1) as f32, plot.top()), vec2(pitch, plot.height()));
        let used = used_on(monitor, day);
        let hovered = ui.rect_contains_pointer(slot.expand2(vec2(0.0, 6.0)));
        let mut bottom = plot.bottom();
        for (index, &(_, color, watt_hours)) in used.iter().enumerate() {
            let height = (watt_hours / top) as f32 * plot.height();
            let bar = Rect::from_x_y_ranges(Rangef::point(slot.center().x).expand(DAY_BAR_W / 2.0), bottom - height..=bottom);
            // Apart from the one below it, as long as something of it is left.
            let bar = if index > 0 && height > 2.0 { bar.with_max_y(bottom - 1.0) } else { bar };
            let is_last = index + 1 == used.len();
            let round = if is_last { (bar.height() / 2.0).min(2.0) as u8 } else { 0 };
            let round = CornerRadius { nw: round, ne: round, ..CornerRadius::ZERO };
            painter.rect_filled(bar, round, if hovered { color.lerp_to_gamma(TEXT, 0.35) } else { color });
            bottom -= height;
        }

        let name = if ago == 0 { "Today".to_owned() } else { day.name() };
        let mut help = vec![name.clone()];
        help.extend(used.iter().map(|(title, _, watt_hours)| format!("{title} {}", energy(*watt_hours))));
        match used.len() {
            0 => help.push("Nothing measured".to_owned()),
            1 => {}
            _ => help.push(format!("{TOGETHER} {}", energy(monitor.energy.on(day)))),
        }
        if !used.is_empty() {
            words.push(format!("{name} {}", energy(monitor.energy.on(day))));
        }
        explain(ui, slot.expand2(vec2(0.0, 6.0)), ("day", ago), &help.join("\n"));
    }
    read_out(ui, rect.with_max_x(plot.left()), "days", &format!("Used each day: {}", words.join(", ")));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn energy_switches_units_and_keeps_to_a_few_figures() {
        let written = [0.0, 0.04, 7.64, 9.96, 86.4, 999.6, 1240.0, 9996.0, 31_260.0, 120_400.0].map(energy);
        let expected = ["0 Wh", "0 Wh", "7.6 Wh", "10 Wh", "86 Wh", "1.00 kWh", "1.24 kWh", "10.0 kWh", "31.3 kWh", "120 kWh"];
        assert_eq!(written, expected);
    }

    #[test]
    fn the_scale_of_the_days_ends_at_a_round_figure() {
        assert_eq!([0.0, 1.0, 180.0, 1240.0, 5000.0, 6100.0].map(round_up), [1.0, 1.0, 200.0, 2000.0, 5000.0, 10_000.0]);
    }
}
