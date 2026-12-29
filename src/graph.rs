//! The history plot: temperatures and usage in lanes of their own, over the same span.

use eframe::egui::epaint::{BandPoint, BandShape};
use eframe::egui::{Align, Align2, Color32, CornerRadius, Painter, Pos2, Rect, Role, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::controls::{describe, toggle_button};
use crate::theme::*;

/// What a line shows, in the order the table has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Measure {
    Avg,
    Hot,
    Usage,
}

impl Measure {
    pub const ALL: [Self; 3] = [Self::Avg, Self::Hot, Self::Usage];

    pub fn title(self) -> &'static str {
        match self {
            Self::Avg => "Avg",
            Self::Hot => "Hot",
            Self::Usage => "Usage",
        }
    }

    fn line_width(self) -> f32 {
        match self {
            Self::Avg | Self::Usage => 1.0,
            Self::Hot => 2.0,
        }
    }
}

/// Turns a kind of line on or off. Drawn with a sample of it, so it is the key as well.
pub fn measure_button(ui: &Ui, rect: Rect, measure: Measure, on: bool) -> bool {
    let (response, color) = toggle_button(ui, rect, measure.title(), on);
    let sample = Rect::from_min_size(pos2(rect.left() + 10.0, rect.center().y - 4.0), vec2(14.0, 8.0));
    let painter = ui.painter();
    if measure == Measure::Usage {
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
pub struct Limit {
    pub name: String,
    pub value: f32,
    pub color: Color32,
}

pub struct Plot<'a> {
    pub lines: Vec<Line>,
    /// Shown while there are no lines.
    pub hint: &'a str,
    pub limits: Vec<Limit>,
    pub seconds: u32,
    /// The row being pointed at, if it is on the graph.
    pub pointed: Option<&'a str>,
}

const LEFT_AXIS: f32 = 42.0;
/// Room for the names at the ends of the lines.
const RIGHT_AXIS: f32 = 56.0;
const TIME_AXIS: f32 = 22.0;
const TOP: f32 = 8.0;
const LANE_GAP: f32 = 16.0;
/// Share of the height that usage takes when both lanes show.
const USAGE_SHARE: f32 = 0.28;
/// Below this many degrees the axis would blow up noise into drama.
const LEAST_RANGE: f32 = 30.0;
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

/// Round bounds for an axis that covers `low` to `high`, and the step between its rules.
fn axis(low: f32, high: f32) -> (f32, f32, f32) {
    let spare = ((LEAST_RANGE - (high - low)) / 2.0).max(0.0);
    let (low, high) = (low - spare, high + spare);
    let step = [5.0, 10.0, 20.0, 25.0, 50.0].into_iter().find(|step| (high - low) / step <= 4.5).unwrap_or(100.0);
    ((low / step).floor() * step, (high / step).ceil() * step, step)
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
    let area = Rect::from_min_max(
        pos2(rect.left() + LEFT_AXIS, rect.top() + TOP),
        pos2(rect.right() - RIGHT_AXIS, rect.bottom() - TIME_AXIS),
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
    let [temperatures, usage] = &lanes;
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

    // Usage goes underneath, and whatever is pointed at goes on top.
    let is_pointed = |line: &Line| plot.pointed == Some(line.key.as_str());
    for on_top in [false, true] {
        for line in plot.lines.iter().filter(|line| is_pointed(line) == on_top) {
            let faded = plot.pointed.is_some() && !on_top;
            let Some(lane) = lane_of(&lanes, line) else { continue };
            draw_line(&painter, lane, line, if faded { line.color.gamma_multiply(0.22) } else { line.color });
        }
    }
    if let Some(lane) = temperatures {
        draw_limits(&painter, lane, &plot.limits);
    }
    name_ends(&painter, &lanes, plot);

    if let Some(pointer) = response.hover_pos().filter(|pos| area.expand2(vec2(0.0, 6.0)).contains(*pos)) {
        hover(&painter, rect, area, &lanes, pointer, plot);
    }
}

fn lane_of<'a>(lanes: &'a [Option<Lane>; 2], line: &Line) -> Option<&'a Lane> {
    lanes[(line.measure == Measure::Usage) as usize].as_ref()
}

/// The temperature and usage lanes. A kind of line with nothing to show leaves its room to the other.
fn lanes(area: Rect, plot: &Plot) -> [Option<Lane>; 2] {
    let of = |usage: bool| plot.lines.iter().filter(move |line| (line.measure == Measure::Usage) == usage);
    let has = |usage: bool| of(usage).next().is_some();
    let split = area.bottom() - (area.height() * USAGE_SHARE).round();
    let (upper, lower) = if has(false) && has(true) {
        (Rect::from_min_max(area.min, pos2(area.right(), split - LANE_GAP)), Rect::from_min_max(pos2(area.left(), split), area.max))
    } else {
        (area, area)
    };
    let values = of(false).flat_map(|line| line.points.iter().copied()).filter(|value| !value.is_nan());
    let (least, most) = values.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), v| (low.min(v), high.max(v)));
    // Before the first reading there is nothing to scale to.
    let (low, high, step) = if least <= most { axis(least, most) } else { axis(30.0, 60.0) };
    [
        has(false).then_some(Lane { rect: upper, low, high, step }),
        has(true).then_some(Lane { rect: lower, low: 0.0, high: 100.0, step: 50.0 }),
    ]
}

fn draw_line(painter: &Painter, lane: &Lane, line: &Line, color: Color32) {
    for run in lane.runs(&line.points) {
        if line.measure == Measure::Usage {
            let band = run.iter().map(|point| BandPoint::new(point.x, point.y..=lane.rect.bottom())).collect();
            painter.add(Shape::Band(BandShape::filled(band, color.gamma_multiply(0.12))));
        }
        painter.add(Shape::line(run, Stroke::new(line.measure.line_width(), color)));
    }
}

/// Dashed lines at the limits that are in view, each named above its left end,
/// where it only ever covers the oldest readings.
fn draw_limits(painter: &Painter, lane: &Lane, limits: &[Limit]) {
    let mut named: Vec<Rect> = Vec::new();
    for limit in limits.iter().filter(|limit| (lane.low..=lane.high).contains(&limit.value)) {
        let y = lane.y(limit.value);
        let ends = [pos2(lane.rect.left(), y), pos2(lane.rect.right(), y)];
        painter.extend(Shape::dashed_line(&ends, Stroke::new(1.0, limit.color.gamma_multiply(0.75)), 4.0, 4.0));
        let galley = painter.layout_no_wrap(limit.name.clone(), body(SMALL), SOFT);
        // Close limits have their names side by side.
        let mut place = Rect::from_min_size(pos2(lane.rect.left() + 6.0, y - galley.size().y), galley.size());
        while let Some(taken) = named.iter().find(|taken| taken.intersects(place)) {
            place = place.translate(vec2(taken.right() + 12.0 - place.left(), 0.0));
        }
        painter.rect_filled(place.expand2(vec2(4.0, -1.0)), 3.0, WELL.gamma_multiply(0.7));
        painter.galley(place.min, galley, SOFT);
        named.push(place);
    }
}

/// Names each row's line at its newest point, so the graph needs no key.
fn name_ends(painter: &Painter, lanes: &[Option<Lane>; 2], plot: &Plot) {
    let mut named: Vec<&str> = Vec::new();
    for (lane, usage) in [(&lanes[0], false), (&lanes[1], true)] {
        let Some(lane) = lane else { continue };
        let mut ends: Vec<(f32, &Line)> = Vec::new();
        // The hottest line stands for its row, then the average.
        for measure in [Measure::Hot, Measure::Avg, Measure::Usage] {
            for line in plot.lines.iter().filter(|line| line.measure == measure && (measure == Measure::Usage) == usage) {
                let Some(&last) = line.points.last().filter(|value| !value.is_nan()) else { continue };
                if !named.contains(&line.key.as_str()) {
                    named.push(&line.key);
                    ends.push((lane.y(last), line));
                }
            }
        }
        ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        ends.truncate(((lane.rect.height() + LABEL_H) / LABEL_H) as usize);
        let places = spread(ends.iter().map(|(y, _)| *y).collect(), lane.rect.bottom());
        for ((y, line), place) in ends.iter().zip(places) {
            let faded = plot.pointed.is_some_and(|key| key != line.key);
            let shade = if faded { 0.3 } else { 1.0 };
            painter.circle_filled(pos2(lane.rect.right(), *y), 5.0, WELL);
            painter.circle_filled(pos2(lane.rect.right(), *y), 3.5, line.color.gamma_multiply(shade));
            let clip = painter.with_clip_rect(Rect::everything_left_of(lane.rect.right() + RIGHT_AXIS - 2.0));
            clip.text(pos2(lane.rect.right() + 10.0, place), Align2::LEFT_CENTER, &line.name, body(SMALL), SOFT.gamma_multiply(shade));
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

fn hover(painter: &Painter, rect: Rect, area: Rect, lanes: &[Option<Lane>; 2], pointer: Pos2, plot: &Plot) {
    let fraction = ((pointer.x - area.left()) / area.width()).clamp(0.0, 1.0);
    // The readings under the pointer, one row for each thing on the graph.
    let mut rows: Vec<(&Line, [String; 3])> = Vec::new();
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
        let unit = if line.measure == Measure::Usage { "%" } else { "°" };
        rows[row].1[line.measure as usize] = format!("{value:.0}{unit}");
    }
    painter.vline(x, area.y_range(), Stroke::new(1.0, EDGE));
    for (dot, color) in dots {
        painter.circle_filled(dot, 5.0, WELL);
        painter.circle_filled(dot, 3.5, color);
    }
    if rows.is_empty() {
        return;
    }

    let shown: Vec<Measure> = Measure::ALL.into_iter().filter(|m| rows.iter().any(|(_, values)| !values[*m as usize].is_empty())).collect();
    let (row_h, column_w, margin) = (17.0, 40.0, 10.0);
    // As many rows as fit inside the graph, which can be shorter than TOOLTIP_ROWS needs.
    let room = ((rect.height() - 2.0 * margin - row_h) / row_h).floor().max(1.0) as usize;
    let total = rows.len();
    rows.truncate(TOOLTIP_ROWS.min(room));
    let name_w = rows.iter().map(|(line, _)| painter.layout_no_wrap(line.name.clone(), body(SMALL), TEXT).size().x).fold(56.0, f32::max);
    let size = vec2(2.0 * margin + 16.0 + name_w + column_w * shown.len() as f32, 2.0 * margin + row_h * (rows.len() + 1) as f32 - 4.0);
    let left = if x + 14.0 + size.x < rect.right() { x + 14.0 } else { x - 14.0 - size.x };
    let highest = rect.top() + 2.0;
    let top = (pointer.y - size.y / 2.0).clamp(highest, (rect.bottom() - size.y - 2.0).max(highest));
    let panel = Rect::from_min_size(pos2(left, top), size);
    painter.rect_filled(panel, 6.0, RAISED);
    painter.rect_stroke(panel, 6.0, Stroke::new(1.0, RAISED_HOVER), StrokeKind::Outside);

    let column = |index: usize| panel.right() - margin - column_w * (shown.len() - 1 - index) as f32;
    let y = |row: usize| panel.top() + margin + row_h * (row as f32 + 0.5) - 2.0;
    let ago = (plot.seconds as f32 * (1.0 - fraction)).round() as u32;
    let mut heading = if ago == 0 { "Now".to_owned() } else { format!("{} ago", age(ago)) };
    if total > rows.len() {
        heading.push_str(&format!(", {} of {total}", rows.len()));
    }
    painter.text(pos2(panel.left() + margin, y(0)), Align2::LEFT_CENTER, heading, body(SMALL), SOFT);
    for (index, measure) in shown.iter().enumerate() {
        painter.text(pos2(column(index), y(0)), Align2::RIGHT_CENTER, measure.title(), body(SMALL), SOFT);
    }
    for (row, (line, values)) in rows.iter().enumerate() {
        let y = y(row + 1);
        painter.hline(panel.left() + margin..=panel.left() + margin + 10.0, y, Stroke::new(2.0, line.color));
        painter.text(pos2(panel.left() + margin + 16.0, y), Align2::LEFT_CENTER, &line.name, body(SMALL), TEXT);
        for (index, measure) in shown.iter().enumerate() {
            painter.text(pos2(column(index), y), Align2::RIGHT_CENTER, &values[*measure as usize], strong(SMALL), TEXT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_axis_covers_the_readings_with_a_few_round_steps() {
        for (low, high) in [(36.0, 97.0), (44.0, 45.0), (61.0, 107.0), (97.0, 224.0), (20.0, 20.0)] {
            let (bottom, top, step) = axis(low, high);
            assert!(bottom <= low && top >= high, "{low}..{high} sits inside {bottom}..{top}");
            assert!(top - bottom >= LEAST_RANGE);
            let steps = (top - bottom) / step;
            assert!((2.0..=6.0).contains(&steps) && steps.fract() == 0.0, "{low}..{high} takes {steps} steps");
        }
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
