//! The history plot: temperatures, usage and power in lanes of their own, over the same span.

use std::f32::consts::TAU;
use std::sync::Arc;

use eframe::egui::epaint::{BandPoint, BandShape};
use eframe::egui::{
    Align, Align2, Color32, CornerRadius, Galley, Painter, Pos2, Rangef, Rect, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    pos2, vec2,
};

use crate::controls::{describe, fit_text, text_width, toggle_button};
use crate::theme::*;

/// What a line shows, in the order the table has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Measure {
    Avg,
    Hot,
    Usage,
    Power,
}

impl Measure {
    pub const ALL: [Self; 4] = [Self::Avg, Self::Hot, Self::Usage, Self::Power];

    pub fn title(self) -> &'static str {
        match self {
            Self::Avg => "Avg",
            Self::Hot => "Hot",
            Self::Usage => "Usage",
            Self::Power => "Power",
        }
    }

    /// Each scale has a lane of its own: temperatures, usage and power, from the top.
    fn lane(self) -> usize {
        match self {
            Self::Avg | Self::Hot => 0,
            Self::Usage => 1,
            Self::Power => 2,
        }
    }

    fn is_temperature(self) -> bool {
        self.lane() == 0
    }

    fn format(self, value: f32) -> String {
        match self {
            Self::Avg | Self::Hot => format!("{value:.0}°"),
            Self::Usage => format!("{value:.0}%"),
            Self::Power => format!("{value:.0} W"),
        }
    }

    fn line_width(self) -> f32 {
        match self {
            Self::Avg | Self::Usage | Self::Power => 1.0,
            Self::Hot => 2.0,
        }
    }
}

/// Turns a kind of line on or off. Drawn with a sample of it, so it is the key as well.
pub fn measure_button(ui: &Ui, rect: Rect, measure: Measure, on: bool) -> bool {
    let (response, color) = toggle_button(ui, rect, measure.title(), on);
    let sample = Rect::from_min_size(pos2(rect.left() + 10.0, rect.center().y - 4.0), vec2(14.0, 8.0));
    let painter = ui.painter();
    if !measure.is_temperature() {
        painter.rect_filled(sample, CornerRadius::ZERO, color.gamma_multiply(0.25));
        painter.hline(sample.x_range(), sample.top(), Stroke::new(measure.line_width(), color));
    } else {
        painter.hline(sample.x_range(), sample.center().y, Stroke::new(measure.line_width(), color));
    }
    let pos = pos2(sample.right() + 6.0, baseline(rect.center().y, SMALL));
    write(painter, pos, Align::Min, measure.title(), strong(SMALL), color);
    response.clicked()
}

pub struct Line {
    /// The row it belongs to, which picks it out when pointed at.
    pub key: String,
    pub name: String,
    pub measure: Measure,
    pub color: Color32,
    /// Evenly spaced across the span, oldest first; `NaN` marks a gap.
    pub points: Vec<f32>,
}

/// A temperature worth staying under.
pub struct Threshold {
    pub name: String,
    pub value: f32,
    pub color: Color32,
}

pub struct Plot<'a> {
    pub lines: Vec<Line>,
    /// Shown while there are no lines.
    pub hint: &'a str,
    pub thresholds: Vec<Threshold>,
    /// Name the lines where they end.
    pub labels: bool,
    pub fahrenheit: bool,
    pub seconds: u32,
    /// The row being pointed at, if it is on the graph.
    pub pointed: Option<&'a str>,
}

const LEFT_AXIS: f32 = 42.0;
/// The same with watts on it, which are longer.
const LEFT_AXIS_POWER: f32 = 50.0;
/// The least and most room for the names at the ends of the lines, and what is around them.
const NAMES: Rangef = Rangef { min: 38.0, max: 94.0 };
const NAME_LEFT: f32 = 13.0;
const NAME_RIGHT: f32 = 8.0;
/// Room at the right without the names: half of "now" under the end, and some space.
const RIGHT_UNNAMED: f32 = 20.0;
const TIME_AXIS: f32 = 22.0;
const TOP: f32 = 8.0;
const LANE_GAP: f32 = 14.0;
/// Height of a lane under the temperatures.
const LOWER_LANE: f32 = 44.0;
/// How much taller the graph is with a third lane.
pub const EXTRA_LANE_H: f32 = LOWER_LANE + LANE_GAP;
const LABEL_H: f32 = 13.0;
pub const TOOLTIP_ROWS: usize = 12;

/// A plot area with its own vertical scale.
struct Lane {
    rect: Rect,
    low: f32,
    high: f32,
    /// Distance between its rules.
    step: f32,
}

impl Lane {
    fn y(&self, value: f32) -> f32 {
        let up = (value - self.low) / (self.high - self.low);
        self.rect.bottom() - self.rect.height() * up.clamp(0.0, 1.0)
    }

    fn x(&self, index: usize, count: usize) -> f32 {
        self.rect.left() + self.rect.width() * index as f32 / (count.max(2) - 1) as f32
    }

    fn rule(&self, painter: &Painter, value: f32, label: Option<String>) {
        let y = self.y(value);
        painter.hline(self.rect.x_range(), y, Stroke::new(1.0, RULE));
        if let Some(label) = label {
            painter.text(pos2(self.rect.left() - 6.0, y), Align2::RIGHT_CENTER, label, body(SMALL), MUTED);
        }
    }

    /// The line as runs of points between gaps.
    fn runs(&self, points: &[f32]) -> Vec<Vec<Pos2>> {
        let place = |(index, value): (usize, &f32)| (!value.is_nan()).then(|| pos2(self.x(index, points.len()), self.y(*value)));
        let placed: Vec<Option<Pos2>> = points.iter().enumerate().map(place).collect();
        placed.split(Option::is_none).filter(|run| run.len() > 1).map(|run| run.iter().flatten().copied().collect()).collect()
    }
}

/// The bounds of the temperature axis, and the step between its rules. They stay the
/// same, so that height always means heat, unless a reading or its limit is outside.
fn axis(fahrenheit: bool, least: f32, most: f32) -> (f32, f32, f32) {
    let (low, high, step) = if fahrenheit { (60.0, 220.0, 40.0) } else { (20.0, 100.0, 20.0) };
    let steps = |beyond: f32| (beyond / step).ceil().max(0.0);
    (low - steps(low - least) * step, high + steps(most - high) * step, step)
}

/// Marks along the time axis, in seconds before now, at round distances.
fn time_marks(seconds: u32) -> Vec<u32> {
    let step = match seconds {
        0..=60 => 15,
        61..=300 => 60,
        301..=900 => 300,
        901..=3600 => 900,
        3601..=21600 => 3600,
        _ => 21600,
    };
    (0..=seconds / step).rev().map(|mark| mark * step).collect()
}

fn age(seconds: u32) -> String {
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let parts = [(hours, "h"), (minutes, "m"), (rest, "s")];
    let parts: Vec<String> = parts.iter().filter(|(count, _)| *count > 0).map(|(count, unit)| format!("{count}{unit}")).collect();
    if parts.is_empty() { "now".to_owned() } else { parts.join(" ") }
}

pub fn draw(ui: &mut Ui, rect: Rect, plot: &Plot) {
    let response = ui.allocate_rect(rect, Sense::hover());
    // The rows read out what the lines end at, so the name is enough here.
    describe(&response, Role::Image, &format!("Graph of the last {}", age(plot.seconds)), None);
    let painter = ui.painter().with_clip_rect(rect);
    let right_axis = if plot.labels {
        let names = plot.lines.iter().map(|line| text_width(ui, &line.name, &body(SMALL)).ceil()).fold(0.0, f32::max);
        NAME_LEFT + NAMES.clamp(names) + NAME_RIGHT
    } else {
        RIGHT_UNNAMED
    };
    let has_power = plot.lines.iter().any(|line| line.measure == Measure::Power);
    let area = Rect::from_min_max(
        pos2(rect.left() + if has_power { LEFT_AXIS_POWER } else { LEFT_AXIS }, rect.top() + TOP),
        pos2(rect.right() - right_axis, rect.bottom() - TIME_AXIS),
    );
    if plot.lines.is_empty() {
        painter.text(rect.center(), Align2::CENTER_CENTER, plot.hint, body(MEDIUM), MUTED);
        return;
    }

    let lanes = lanes(area, plot);
    for mark in time_marks(plot.seconds) {
        let x = area.right() - area.width() * mark as f32 / plot.seconds as f32;
        for lane in lanes.iter().flatten() {
            painter.vline(x, lane.rect.y_range(), Stroke::new(1.0, RULE));
        }
        painter.text(pos2(x, area.bottom() + 6.0), Align2::CENTER_TOP, age(mark), body(SMALL), MUTED);
    }
    let [temperatures, usage, power] = &lanes;
    if let Some(lane) = temperatures {
        for rule in 0..=((lane.high - lane.low) / lane.step).round() as usize {
            let value = lane.low + lane.step * rule as f32;
            lane.rule(&painter, value, Some(format!("{value:.0}°")));
        }
    }
    if let Some(lane) = usage {
        lane.rule(&painter, 0.0, Some("0%".to_owned()));
        lane.rule(&painter, 50.0, temperatures.is_none().then(|| "50%".to_owned()));
        lane.rule(&painter, 100.0, Some("100%".to_owned()));
    }
    if let Some(lane) = power {
        let is_tall = lane.rect.height() > 2.0 * LOWER_LANE;
        for (rule, named) in [(0.0, true), (lane.step, is_tall), (lane.high, true)] {
            lane.rule(&painter, rule, named.then(|| watts(rule)));
        }
    }

    let limits = temperatures.as_ref().map(|lane| draw_thresholds(&painter, lane, plot)).unwrap_or_default();
    // Usage goes underneath, and whatever is pointed at goes on top.
    let is_pointed = |line: &Line| plot.pointed == Some(line.key.as_str());
    for on_top in [false, true] {
        for line in plot.lines.iter().filter(|line| is_pointed(line) == on_top) {
            let faded = plot.pointed.is_some() && !on_top;
            let Some(lane) = lane_of(&lanes, line) else { continue };
            draw_line(&painter, lane, line, if faded { line.color.gamma_multiply(0.22) } else { line.color });
        }
    }
    for (place, name) in limits {
        draw_outlined(&painter, place, &name);
    }
    mark_ends(ui, &painter, &lanes, plot);

    if let Some(pointer) = response.hover_pos().filter(|pos| area.expand2(vec2(0.0, 6.0)).contains(*pos)) {
        hover(ui, &painter, area, &lanes, pointer, plot);
    }
}

fn lane_of<'a>(lanes: &'a [Option<Lane>; 3], line: &Line) -> Option<&'a Lane> {
    lanes[line.measure.lane()].as_ref()
}

fn watts(value: f32) -> String {
    if value < 1000.0 { format!("{value} W") } else { format!("{} kW", value / 1000.0) }
}

/// The top of the power axis: the next round figure, which half of is round too.
fn power_top(most: f32) -> f32 {
    const TOPS: [f32; 13] = [10.0, 20.0, 50.0, 100.0, 200.0, 300.0, 400.0, 500.0, 600.0, 800.0, 1000.0, 1500.0, 2000.0];
    TOPS.into_iter().find(|top| most <= *top).unwrap_or((most / 1000.0).ceil() * 1000.0)
}

/// The lanes with something to show. Those under the temperatures are low, and share the height without them.
fn lanes(area: Rect, plot: &Plot) -> [Option<Lane>; 3] {
    let of = |lane: usize| plot.lines.iter().filter(move |line| line.measure.lane() == lane);
    let has = [0, 1, 2].map(|lane| of(lane).next().is_some());
    let count = has.iter().filter(|has| **has).count().max(1) as f32;
    let free = area.height() - LANE_GAP * (count - 1.0);
    let heights = match has[0] {
        true => [free - LOWER_LANE * (count - 1.0), LOWER_LANE, LOWER_LANE],
        false => [0.0, (free / count).round(), (free / count).round()],
    };
    let mut top = area.top();
    let mut place = |lane: usize| {
        has[lane].then(|| {
            let rect = Rect::from_min_size(pos2(area.left(), top), vec2(area.width(), heights[lane]));
            top = rect.bottom() + LANE_GAP;
            rect
        })
    };
    let [upper, usage, power] = [place(0), place(1), place(2)];
    let readings = |lane: usize| of(lane).flat_map(|line| line.points.iter().copied()).filter(|value| !value.is_nan());
    let values = readings(0).chain(plot.thresholds.iter().map(|threshold| threshold.value));
    let (least, most) = values.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), v| (low.min(v), high.max(v)));
    let (low, high, step) = axis(plot.fahrenheit, least, most);
    let top_watts = power_top(readings(2).fold(0.0, f32::max));
    [
        upper.map(|rect| Lane { rect, low, high, step }),
        usage.map(|rect| Lane { rect, low: 0.0, high: 100.0, step: 50.0 }),
        power.map(|rect| Lane { rect, low: 0.0, high: top_watts, step: top_watts / 2.0 }),
    ]
}

fn draw_line(painter: &Painter, lane: &Lane, line: &Line, color: Color32) {
    for run in lane.runs(&line.points) {
        if !line.measure.is_temperature() {
            let band = run.iter().map(|point| BandPoint::new(point.x, point.y..=lane.rect.bottom())).collect();
            painter.add(Shape::Band(BandShape::filled(band, color.gamma_multiply(0.12))));
        }
        painter.add(Shape::line(run, Stroke::new(line.measure.line_width(), color)));
    }
}

/// Dashed lines at the thresholds, drawn before the readings, which matter more. Returns their names and
/// where these go: above the line or else below, as far left as that is clear of the readings.
fn draw_thresholds(painter: &Painter, lane: &Lane, plot: &Plot) -> Vec<(Pos2, Arc<Galley>)> {
    let readings = plot.lines.iter().filter(|line| line.measure.is_temperature()).flat_map(|line| lane.runs(&line.points));
    let readings: Vec<Rect> =
        readings.flat_map(|run| run.windows(2).map(|ends| Rect::from_two_pos(ends[0], ends[1])).collect::<Vec<_>>()).collect();
    let mut names: Vec<(Pos2, Arc<Galley>)> = Vec::new();
    for threshold in &plot.thresholds {
        let y = lane.y(threshold.value);
        let ends = [pos2(lane.rect.left(), y), pos2(lane.rect.right(), y)];
        painter.extend(Shape::dashed_line(&ends, Stroke::new(1.0, threshold.color.gamma_multiply(0.75)), 4.0, 4.0));

        let galley = painter.layout_no_wrap(threshold.name.clone(), body(SMALL), SOFT);
        let size = galley.size();
        let start = lane.rect.left() + 6.0;
        let clear = |top: f32, readings: &[Rect]| {
            let height = Rangef::new(top, top + size.y);
            let named = names.iter().map(|(place, name)| Rect::from_min_size(*place, name.size()));
            let taken = readings.iter().copied().chain(named).filter(|taken| taken.y_range().intersects(height));
            let mut taken: Vec<Rangef> = taken.map(|taken| taken.x_range().expand(6.0)).collect();
            taken.sort_by(|a, b| a.min.total_cmp(&b.min));
            let past = |left: f32, taken: &Rangef| if taken.min < left + size.x && taken.max > left { taken.max } else { left };
            let left = taken.iter().fold(start, past);
            (left + size.x <= lane.rect.right()).then_some(pos2(left, top))
        };
        let above = y - size.y;
        let place = clear(above, &readings).or_else(|| clear(y, &readings)).or_else(|| clear(above, &[]));
        names.push((place.unwrap_or(pos2(start, above)), galley));
    }
    names
}

/// Text with an edge in the background's colour, so that it can be read where a line runs through it.
fn draw_outlined(painter: &Painter, place: Pos2, text: &Arc<Galley>) {
    for side in 0..8 {
        let aside = Vec2::angled(side as f32 * TAU / 8.0) * 1.5;
        painter.galley_with_override_text_color(place + aside, text.clone(), WELL);
    }
    painter.galley(place, text.clone(), SOFT);
}

/// Marks each row's line at its newest point, and names it there unless that is turned off,
/// so the graph needs no key.
fn mark_ends(ui: &Ui, painter: &Painter, lanes: &[Option<Lane>; 3], plot: &Plot) {
    for (number, lane) in lanes.iter().enumerate() {
        let Some(lane) = lane else { continue };
        let mut ends: Vec<(f32, &Line)> = Vec::new();
        // The hottest line stands for its row, then the average.
        for measure in [Measure::Hot, Measure::Avg, Measure::Usage, Measure::Power].into_iter().filter(|m| m.lane() == number) {
            for line in plot.lines.iter().filter(|line| line.measure == measure) {
                let Some(&last) = line.points.last().filter(|value| !value.is_nan()) else { continue };
                if !ends.iter().any(|(_, named)| named.key == line.key) {
                    ends.push((lane.y(last), line));
                }
            }
        }
        let shade = |line: &Line| if plot.pointed.is_some_and(|key| key != line.key) { 0.3 } else { 1.0 };
        let dot = |y: f32, line: &Line| {
            let end = pos2(lane.rect.right(), y);
            painter.circle_filled(end, 5.0, WELL);
            painter.circle_filled(end, 3.5, line.color.gamma_multiply(shade(line)));
        };
        if !plot.labels {
            ends.iter().for_each(|(y, line)| dot(*y, line));
            continue;
        }
        ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        ends.truncate(((lane.rect.height() + LABEL_H) / LABEL_H) as usize);
        let places = spread(ends.iter().map(|(y, _)| *y).collect(), lane.rect.bottom());
        let left = lane.rect.right() + NAME_LEFT;
        let room = painter.clip_rect().right() - NAME_RIGHT - left;
        let named = || ends.iter().zip(&places).map(|((y, line), place)| (pos2(lane.rect.right(), *y), *place, *line));
        // A name that had to move aside is next to another line's end, so tie it to its own.
        for (end, place, line) in named().filter(|(end, place, _)| (place - end.y).abs() > 2.0) {
            painter.line_segment([end, pos2(left - 2.0, place)], Stroke::new(1.0, line.color.gamma_multiply(shade(line))));
        }
        for (end, place, line) in named() {
            dot(end.y, line);
            let name = fit_text(ui, &line.name, &body(SMALL), room);
            painter.text(pos2(left, place), Align2::LEFT_CENTER, name, body(SMALL), SOFT.gamma_multiply(shade(line)));
        }
    }
}

/// Moves names apart where their lines end close together, `places` being sorted.
fn spread(mut places: Vec<f32>, bottom: f32) -> Vec<f32> {
    // Down from the top, then back up from the bottom.
    for index in 1..places.len() {
        places[index] = places[index].max(places[index - 1] + LABEL_H);
    }
    let mut lowest = bottom;
    for place in places.iter_mut().rev() {
        *place = place.min(lowest);
        lowest = *place - LABEL_H;
    }
    places
}

fn hover(ui: &Ui, painter: &Painter, area: Rect, lanes: &[Option<Lane>; 3], pointer: Pos2, plot: &Plot) {
    let rect = painter.clip_rect();
    let fraction = ((pointer.x - area.left()) / area.width()).clamp(0.0, 1.0);
    // The readings under the pointer, one row for each thing on the graph.
    let mut rows: Vec<(&Line, [String; 4])> = Vec::new();
    let mut x = pointer.x;
    let mut dots = Vec::new();
    for line in &plot.lines {
        let Some(lane) = lane_of(lanes, line) else { continue };
        let index = (fraction * line.points.len().saturating_sub(1) as f32).round() as usize;
        let Some(&value) = line.points.get(index).filter(|value| !value.is_nan()) else { continue };
        x = lane.x(index, line.points.len());
        dots.push((pos2(x, lane.y(value)), line.color));
        let row = rows.iter().position(|(first, _)| first.key == line.key).unwrap_or_else(|| {
            rows.push((line, Default::default()));
            rows.len() - 1
        });
        rows[row].1[line.measure as usize] = line.measure.format(value);
    }
    painter.vline(x, area.y_range(), Stroke::new(1.0, EDGE));
    for (dot, color) in dots {
        painter.circle_filled(dot, 5.0, WELL);
        painter.circle_filled(dot, 3.5, color);
    }
    if rows.is_empty() {
        return;
    }

    let shown: Vec<Measure> =
        Measure::ALL.into_iter().filter(|m| rows.iter().any(|(_, values)| !values[*m as usize].is_empty())).collect();
    let (row_h, column_w, margin, gap) = (17.0, 40.0, 10.0, 14.0);
    // As many rows as fit inside the graph, which can be shorter than TOOLTIP_ROWS needs.
    let room = ((rect.height() - 2.0 * margin - row_h) / row_h).floor().max(1.0) as usize;
    let total = rows.len();
    rows.truncate(TOOLTIP_ROWS.min(room));
    let ago = (plot.seconds as f32 * (1.0 - fraction)).round() as u32;
    let mut heading = if ago == 0 { "Now".to_owned() } else { format!("{} ago", age(ago)) };
    if total > rows.len() {
        heading.push_str(&format!(", {} of {total}", rows.len()));
    }

    // Names give way until the panel fits on one side of the pointer, wherever that is.
    let around = 2.0 * margin + 16.0 + column_w * shown.len() as f32;
    let name_room = rect.width() / 2.0 - gap - 2.0 - around;
    let names: Vec<String> = rows.iter().map(|(line, _)| fit_text(ui, &line.name, &body(SMALL), name_room)).collect();
    let least = (text_width(ui, &heading, &body(SMALL)) - 15.0).max(56.0);
    let name_w = names.iter().map(|name| text_width(ui, name, &body(SMALL))).fold(least, f32::max);
    let size = vec2(around + name_w, 2.0 * margin + row_h * (rows.len() + 1) as f32 - 4.0);
    let left = if x + gap + size.x < rect.right() { x + gap } else { (x - gap - size.x).max(rect.left() + 2.0) };
    let highest = rect.top() + 2.0;
    let top = (pointer.y - size.y / 2.0).clamp(highest, (rect.bottom() - size.y - 2.0).max(highest));
    let panel = Rect::from_min_size(pos2(left, top), size);
    painter.rect_filled(panel, 6.0, RAISED);
    painter.rect_stroke(panel, 6.0, Stroke::new(1.0, RAISED_HOVER), StrokeKind::Outside);

    let column = |index: usize| panel.right() - margin - column_w * (shown.len() - 1 - index) as f32;
    let y = |row: usize| panel.top() + margin + row_h * (row as f32 + 0.5) - 2.0;
    painter.text(pos2(panel.left() + margin, y(0)), Align2::LEFT_CENTER, heading, body(SMALL), SOFT);
    for (index, measure) in shown.iter().enumerate() {
        painter.text(pos2(column(index), y(0)), Align2::RIGHT_CENTER, measure.title(), body(SMALL), SOFT);
    }
    for (row, ((line, values), name)) in rows.iter().zip(&names).enumerate() {
        let y = y(row + 1);
        painter.hline(panel.left() + margin..=panel.left() + margin + 10.0, y, Stroke::new(2.0, line.color));
        painter.text(pos2(panel.left() + margin + 16.0, y), Align2::LEFT_CENTER, name, body(SMALL), TEXT);
        for (index, measure) in shown.iter().enumerate() {
            painter.text(pos2(column(index), y), Align2::RIGHT_CENTER, &values[*measure as usize], strong(SMALL), TEXT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_axis_only_changes_for_readings_outside_it() {
        for (least, most) in [(44.0, 45.0), (20.0, 100.0), (f32::INFINITY, f32::NEG_INFINITY)] {
            assert_eq!(axis(false, least, most), (20.0, 100.0, 20.0));
        }
        assert_eq!(axis(false, 36.0, 107.0), (20.0, 120.0, 20.0));
        assert_eq!(axis(false, 18.0, 60.0), (0.0, 100.0, 20.0));
        assert_eq!(axis(true, 90.0, 210.0), (60.0, 220.0, 40.0));
        assert_eq!(axis(true, 90.0, 225.0), (60.0, 260.0, 40.0));
    }

    #[test]
    fn the_power_axis_ends_at_a_round_figure() {
        assert_eq!(
            [0.0, 9.0, 88.0, 100.0, 330.0, 1600.0, 2400.0].map(power_top),
            [10.0, 10.0, 100.0, 100.0, 400.0, 2000.0, 3000.0]
        );
        assert_eq!([0.0, 25.0, 400.0, 1500.0].map(watts), ["0 W", "25 W", "400 W", "1.5 kW"]);
    }

    #[test]
    fn time_marks_are_round_and_end_at_now() {
        for seconds in [60, 300, 900, 3600, 21600, 86400] {
            let marks = time_marks(seconds);
            assert_eq!((marks[0], *marks.last().unwrap()), (seconds, 0));
            assert!((4..=7).contains(&marks.len()), "{seconds} s has {} marks", marks.len());
            assert!(marks.iter().all(|mark| !age(*mark).contains(' ')), "{seconds} s has a mark that is not round");
        }
    }

    #[test]
    fn names_that_would_overlap_are_moved_apart() {
        assert_eq!(spread(vec![10.0, 60.0], 100.0), [10.0, 60.0], "far enough apart already");
        for ends in [vec![50.0; 4], vec![98.0, 99.0, 100.0], vec![0.0, 1.0, 100.0]] {
            let places = spread(ends.clone(), 100.0);
            assert!(places.windows(2).all(|pair| pair[1] - pair[0] >= LABEL_H), "{ends:?} became {places:?}");
            assert!(places.last().unwrap() <= &100.0);
        }
    }

    #[test]
    fn ages_read_naturally() {
        assert_eq!([0, 45, 60, 130, 3600, 9000].map(age), ["now", "45s", "1m", "2m 10s", "1h", "2h 30m"]);
    }
}
