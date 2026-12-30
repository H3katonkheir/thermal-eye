//! Time series for every sensor: one sample per second for the last hour, then
//! one-minute buckets for the last day. Series are aligned on their newest sample.

use std::collections::{HashMap, VecDeque};

pub type SeriesId = usize;

const FINE_SAMPLES: usize = 3600;
const COARSE_SAMPLES: usize = 1440;
const COARSE_SECONDS: u32 = 60;
/// Samples that a reading has to last for.
const SETTLE_SAMPLES: usize = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub now: Option<f32>,
    pub low: Option<f32>,
    pub high: Option<f32>,
    pub avg: Option<f32>,
}

#[derive(Clone, Copy)]
struct Bucket {
    low: f32,
    high: f32,
    avg: f32,
    /// Samples behind the average.
    count: u32,
}

/// Running low, high and mean over the samples seen so far, ignoring gaps.
#[derive(Clone, Copy, Default)]
pub struct Accumulator {
    pub low: Option<f32>,
    pub high: Option<f32>,
    sum: f64,
    count: u32,
}

impl Accumulator {
    pub fn add(&mut self, low: f32, high: f32, avg: f32) {
        if avg.is_nan() {
            return;
        }
        self.low = Some(self.low.map_or(low, |l| l.min(low)));
        self.high = Some(self.high.map_or(high, |h| h.max(high)));
        self.sum += avg as f64;
        self.count += 1;
    }

    pub fn avg(&self) -> Option<f32> {
        (self.count > 0).then(|| (self.sum / self.count as f64) as f32)
    }
}

#[derive(Default)]
pub struct Series {
    fine: VecDeque<f32>,
    coarse: VecDeque<Bucket>,
    /// The newest samples once more, which clearing the history leaves alone.
    recent: VecDeque<f32>,
    /// The highest of each minute of the last hour before the app started, newest first.
    /// The samples there only have the averages.
    peaks: Vec<f32>,
    /// Samples since the start, or since the history was cleared.
    since: u64,
    open_bucket: Accumulator,
    open_samples: u32,
    /// Samples and buckets ever received, including ones since dropped.
    fine_total: u64,
    coarse_total: u64,
}

impl Series {
    fn push(&mut self, value: f32) {
        if self.fine.len() == FINE_SAMPLES {
            self.fine.pop_front();
        }
        self.fine.push_back(value);
        self.fine_total += 1;
        self.since += 1;
        if self.recent.len() == 2 * SETTLE_SAMPLES - 1 {
            self.recent.pop_front();
        }
        self.recent.push_back(value);

        self.open_bucket.add(value, value, value);
        self.open_samples += 1;
        if self.open_samples == COARSE_SECONDS {
            if self.coarse.len() == COARSE_SAMPLES {
                self.coarse.pop_front();
            }
            self.coarse_total += 1;
            self.coarse.push_back(Bucket {
                low: self.open_bucket.low.unwrap_or(f32::NAN),
                high: self.open_bucket.high.unwrap_or(f32::NAN),
                avg: self.open_bucket.avg().unwrap_or(f32::NAN),
                count: self.open_bucket.count,
            });
            self.open_bucket = Accumulator::default();
            self.open_samples = 0;
        }
    }

    /// The same with these minutes before its samples, of which there have been `samples`
    /// in all: a series that came later has fewer.
    fn look_back(&mut self, minutes: &[Minute], samples: usize) {
        let mut whole = Self::default();
        let hour = &minutes[minutes.len().saturating_sub(FINE_SAMPLES / COARSE_SECONDS as usize)..];
        if minutes.iter().any(|[avg, _]| !avg.is_nan()) {
            let count = |avg: f32| if avg.is_nan() { 0 } else { COARSE_SECONDS };
            whole.coarse = minutes.iter().map(|&[avg, high]| Bucket { low: avg, high, avg, count: count(avg) }).collect();
            whole.fine = seconds_of(hour);
            whole.peaks = hour.iter().rev().map(|[_, high]| *high).collect();
        }
        (whole.fine_total, whole.coarse_total) = (hour.len() as u64 * u64::from(COARSE_SECONDS), minutes.len() as u64);
        let own = self.since as usize;
        (own..samples).for_each(|_| whole.push(f32::NAN));
        self.fine.iter().skip(self.fine.len().saturating_sub(own)).for_each(|&value| whole.push(value));
        *self = whole;
    }

    /// What came in now, and not before the app started.
    pub fn latest(&self) -> Option<f32> {
        self.fine.back().copied().filter(|v| !v.is_nan() && self.since > 0)
    }

    /// The highest that the average of ten samples came to over the last ten seconds.
    /// It takes that long to follow a jump, and as long to forget it.
    pub fn sustained(&self) -> Option<f32> {
        let recent: Vec<f32> = self.recent.iter().copied().collect();
        let averages = recent.windows(SETTLE_SAMPLES).map(|window| window.iter().sum::<f32>() / SETTLE_SAMPLES as f32);
        averages.filter(|average| !average.is_nan()).max_by(f32::total_cmp)
    }

    /// Seconds spent at `value` or above in the last hour, since the app started.
    pub fn seconds_from(&self, value: f32) -> usize {
        self.fine.iter().rev().take(self.since as usize).filter(|sample| **sample >= value).count()
    }

    /// True once the sensor has produced at least one real reading.
    pub fn has_data(&self) -> bool {
        self.fine.iter().any(|v| !v.is_nan()) || self.coarse.iter().any(|b| !b.avg.is_nan())
    }

    pub fn stats(&self, seconds: u32) -> Stats {
        let mut total = Accumulator::default();
        if seconds as usize <= FINE_SAMPLES {
            for &v in self.fine.iter().rev().take(seconds as usize) {
                total.add(v, v, v);
            }
            let before = u64::from(seconds).saturating_sub(self.since).div_ceil(COARSE_SECONDS.into());
            for &peak in self.peaks.iter().take(before as usize) {
                total.high = total.high.map(|high| high.max(peak));
            }
        } else {
            let buckets = (seconds / COARSE_SECONDS) as usize;
            for b in self.coarse.iter().rev().take(buckets) {
                total.add(b.low, b.high, b.avg);
            }
            let open = &self.open_bucket;
            if let (Some(low), Some(high)) = (open.low, open.high) {
                total.add(low, high, open.avg().unwrap_or(f32::NAN));
            }
        }
        Stats { now: self.latest(), low: total.low, high: total.high, avg: total.avg() }
    }

    /// Adds up the samples of the last `seconds`, by the time that `clock` says each of
    /// them stands for: with slow readings, fewer of them make up the same time.
    pub fn sum(&self, clock: &Series, seconds: u32) -> f64 {
        // A gap is a second long.
        let mut samples = self.fine.iter().rev().zip(clock.fine.iter().rev()).map(|(&sample, &time)| {
            let time = if time.is_nan() { 1.0 } else { time };
            (if sample.is_nan() { 0.0 } else { f64::from(sample) }, f64::from(time))
        });
        let full = |bucket: &Bucket| if bucket.count == 0 { 0.0 } else { f64::from(bucket.avg) * f64::from(bucket.count) };
        let buckets = self.coarse.iter().rev().zip(clock.coarse.iter().rev());
        let buckets = buckets.map(|(bucket, time)| (full(bucket), full(time) + f64::from(COARSE_SECONDS - time.count)));
        let open = (self.open_bucket.sum, clock.open_bucket.sum + f64::from(clock.open_samples - clock.open_bucket.count));

        let mut left = f64::from(seconds);
        let mut total = 0.0;
        let mut take = |(sum, time): (f64, f64)| {
            // Only as much of the oldest as still belongs to the span.
            total += if time > left { sum * left / time } else { sum };
            left -= time;
            left > 0.0
        };
        if seconds as usize <= FINE_SAMPLES {
            _ = samples.all(&mut take);
        } else {
            _ = std::iter::once(open).chain(buckets).all(&mut take);
        }
        total
    }

    /// Evenly spaced values across the window, oldest first, `NaN` where there is
    /// no data. `peak` keeps the highest sample of each span instead of the mean.
    pub fn points(&self, seconds: u32, max_points: usize, peak: bool) -> Vec<f32> {
        if seconds as usize <= FINE_SAMPLES {
            let samples: Vec<f32> = self.fine.iter().copied().collect();
            resample(&samples, self.fine_total, seconds as usize, max_points, peak)
        } else {
            let pick = |b: &Bucket| if peak { b.high } else { b.avg };
            let samples: Vec<f32> = self.coarse.iter().map(pick).collect();
            resample(&samples, self.coarse_total, (seconds / COARSE_SECONDS) as usize, max_points, peak)
        }
    }
}

/// Seconds that go from the average of one minute to that of the next in a straight line.
fn seconds_of(minutes: &[Minute]) -> VecDeque<f32> {
    let length = COARSE_SECONDS as usize;
    let at = |second: usize| {
        let (minute, past_middle) = (second / length, ((second % length) as f32 + 0.5) / length as f32 - 0.5);
        let [avg, _] = minutes[minute];
        let next = if past_middle < 0.0 { minute.checked_sub(1) } else { Some(minute + 1) };
        let next = next.and_then(|next| minutes.get(next)).map_or(avg, |[next, _]| if next.is_nan() { avg } else { *next });
        avg + (next - avg) * past_middle.abs()
    };
    (0..minutes.len() * length).map(at).collect()
}

/// Reduces a window of samples to at most `max_points`, grouping them when needed.
///
/// `total` is how many samples the series has ever received. Groups are fixed runs
/// of that count rather than being measured back from the newest sample, so a
/// finished group never changes and the graph slides instead of changing shape.
fn resample(samples: &[f32], total: u64, window: usize, max_points: usize, peak: bool) -> Vec<f32> {
    let group = window.div_ceil(max_points.max(1)).max(1) as u64;
    let count = (window as u64 / group).max(2);
    let newest_group = total.saturating_sub(1) / group;
    let first_held = total - samples.len() as u64;

    (0..count)
        .map(|index| {
            let mut span = Accumulator::default();
            if let Some(number) = newest_group.checked_sub(count - 1 - index) {
                for position in (number * group)..((number + 1) * group).min(total) {
                    if position >= first_held {
                        let value = samples[(position - first_held) as usize];
                        span.add(value, value, value);
                    }
                }
            }
            if peak { span.high.unwrap_or(f32::NAN) } else { span.avg().unwrap_or(f32::NAN) }
        })
        .collect()
}

/// The average of a minute and its highest, `NaN` where nothing is known.
pub type Minute = [f32; 2];

pub const NOTHING: Minute = [f32::NAN; 2];

#[derive(Default)]
pub struct History {
    series: Vec<Series>,
    /// Since the start.
    samples: usize,
    pending: Vec<f32>,
    index: HashMap<String, SeriesId>,
}

impl History {
    /// Looks up a series by its stable key, creating it if needed, so that data
    /// survives the helper reconnecting or re-announcing its sensors.
    pub fn id(&mut self, key: &str) -> SeriesId {
        if let Some(&id) = self.index.get(key) {
            return id;
        }
        let id = self.series.len();
        self.series.push(Series::default());
        self.pending.push(f32::NAN);
        self.index.insert(key.to_owned(), id);
        id
    }

    pub fn set(&mut self, id: SeriesId, value: f32) {
        self.pending[id] = value;
    }

    /// How many series there are.
    pub fn count(&self) -> usize {
        self.series.len()
    }

    /// The value set for the sample being assembled.
    pub fn pending(&self, id: SeriesId) -> f32 {
        self.pending[id]
    }

    /// Closes the current sample. Series that were not set record a gap.
    pub fn commit(&mut self) {
        for (series, value) in self.series.iter_mut().zip(&mut self.pending) {
            series.push(*value);
            *value = f32::NAN;
        }
        self.samples += 1;
    }

    /// Puts minutes from before the start in front of what came in since: for each series
    /// as many, at most a day. Can be done again, but not once an hour has gone by.
    pub fn look_back(&mut self, minutes: &[Vec<Minute>]) {
        for (series, minutes) in self.series.iter_mut().zip(minutes) {
            series.look_back(minutes, self.samples);
        }
    }

    pub fn can_look_back(&self) -> bool {
        self.samples < FINE_SAMPLES
    }

    /// Records that nothing came in for this many samples.
    pub fn skip(&mut self, samples: usize) {
        // After a day, and the minute that was going on, there is nothing left to push out.
        let samples = samples.min((COARSE_SAMPLES + 1) * COARSE_SECONDS as usize);
        for series in &mut self.series {
            (0..samples).for_each(|_| series.push(f32::NAN));
        }
        self.samples += samples;
    }

    pub fn series(&self, id: SeriesId) -> &Series {
        &self.series[id]
    }

    /// Starts over from the newest sample, which stays so that readings do not drop
    /// out. Returns the history as it was, in case that was a mistake.
    pub fn clear(&mut self) -> Vec<Series> {
        let start_over = |series: &mut Series| {
            let mut fresh = Series { recent: series.recent.clone(), ..Series::default() };
            if let Some(newest) = fresh.recent.pop_back() {
                fresh.push(newest);
            }
            std::mem::replace(series, fresh)
        };
        self.series.iter_mut().map(start_over).collect()
    }

    /// Puts back what `clear` returned, followed by the samples received since.
    pub fn restore(&mut self, cleared: Vec<Series>) {
        for (series, old) in self.series.iter_mut().zip(cleared) {
            // The first sample is the one that stayed.
            let stayed = usize::from(old.since > 0);
            let since = std::mem::replace(series, old);
            since.fine.into_iter().skip(stayed).for_each(|value| series.push(value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(values: &[f32]) -> Series {
        let mut series = Series::default();
        values.iter().for_each(|&v| series.push(v));
        series
    }

    #[test]
    fn stats_cover_only_the_window() {
        let stats = filled(&[90.0, 10.0, 20.0, 30.0]).stats(3);
        assert_eq!(stats.now, Some(30.0));
        assert_eq!(stats.low, Some(10.0));
        assert_eq!(stats.high, Some(30.0));
        assert_eq!(stats.avg, Some(20.0));
    }

    #[test]
    fn gaps_are_ignored_by_stats() {
        let stats = filled(&[10.0, f32::NAN, 30.0]).stats(60);
        assert_eq!(stats.low, Some(10.0));
        assert_eq!(stats.high, Some(30.0));
        assert_eq!(stats.avg, Some(20.0));
    }

    #[test]
    fn missing_latest_reading_is_not_reported_as_current() {
        assert_eq!(filled(&[10.0, f32::NAN]).stats(60).now, None);
        assert_eq!(filled(&[f32::NAN]).stats(60).high, None);
    }

    #[test]
    fn long_windows_use_minute_buckets_and_keep_the_extremes() {
        let mut series = Series::default();
        for i in 0..7200 {
            series.push(match i {
                100 => 99.0,
                200 => 20.0,
                _ => 40.0,
            });
        }
        // The spikes are older than the fine ring, so only a bucket can remember them.
        let stats = series.stats(6 * 3600);
        assert_eq!(stats.high, Some(99.0));
        assert_eq!(stats.low, Some(20.0));
        assert!((stats.avg.unwrap() - 40.0).abs() < 0.1);
        assert_eq!(series.stats(3600).high, Some(40.0));
        assert_eq!(series.stats(3600).low, Some(40.0));
    }

    #[test]
    fn sums_leave_out_the_gaps_in_every_window() {
        let (mut series, mut clock) = (Series::default(), Series::default());
        for i in 0..7200 {
            series.push(if i % 2 == 0 { 100.0 } else { f32::NAN });
            clock.push(if i % 3 == 0 { 1.0 } else { f32::NAN });
        }
        series.push(30.0);
        clock.push(1.0);
        assert_eq!(series.sum(&clock, 3), 130.0);
        assert_eq!(series.sum(&clock, 3600), 1799.0 * 100.0 + 30.0);
        assert_eq!(series.sum(&clock, 6 * 3600), 3600.0 * 100.0 + 30.0);
    }

    #[test]
    fn sums_go_back_as_far_as_the_clock_says() {
        let (mut series, mut clock) = (Series::default(), Series::default());
        // Ten hours, with a reading every two seconds.
        for _ in 0..5 * 3600 {
            series.push(200.0);
            clock.push(2.0);
        }
        for seconds in [300, 3600, 6 * 3600] {
            assert_eq!(series.sum(&clock, seconds), 100.0 * f64::from(seconds), "{seconds}");
        }
        // Nor further, however much of a minute has gone by since the last full one.
        for idle in [1, 59, 60, 61] {
            (0..6 * 3600 + idle).for_each(|_| {
                series.push(0.0);
                clock.push(1.0);
            });
            assert_eq!(series.sum(&clock, 6 * 3600), 0.0, "{idle}");
            (0..60 - idle % 60).for_each(|_| {
                series.push(200.0);
                clock.push(1.0);
            });
        }
    }

    #[test]
    fn points_are_right_aligned_with_gaps_before_the_first_sample() {
        let points = filled(&[1.0, 2.0, 3.0]).points(5, 100, false);
        assert_eq!(points.len(), 5);
        assert!(points[0].is_nan() && points[1].is_nan());
        assert_eq!(&points[2..], &[1.0, 2.0, 3.0]);
    }

    #[test]
    fn downsampling_can_keep_peaks_or_means() {
        let series = filled(&[0.0, 10.0, 0.0, 30.0]);
        assert_eq!(series.points(4, 2, true), vec![10.0, 30.0]);
        assert_eq!(series.points(4, 2, false), vec![5.0, 15.0]);
    }

    /// Two samples is one group at this width, so everything moves along by one.
    fn assert_slides(window: u32, peak: bool) {
        let mut series = Series::default();
        let wave = |i: usize| ((i * 37) % 101) as f32;
        for i in 0..1000 {
            series.push(wave(i));
        }
        let before = series.points(window, 588, peak);
        series.push(wave(1000));
        series.push(wave(1001));
        let after = series.points(window, 588, peak);

        assert_eq!(before.len(), after.len());
        let settled = before.len() - 2;
        assert_eq!(&after[..settled], &before[1..=settled], "history must not change shape");
    }

    #[test]
    fn long_windows_keep_their_shape_as_samples_arrive() {
        assert_slides(900, false);
        assert_slides(900, true);
    }

    #[test]
    fn a_cleared_history_can_be_put_back_with_what_came_since() {
        let mut history = History::default();
        let id = history.id("a");
        let sample = |history: &mut History, value: f32| {
            history.set(id, value);
            history.commit();
        };
        (0..60).for_each(|_| sample(&mut history, 90.0));
        sample(&mut history, 50.0);

        let cleared = history.clear();
        let stats = history.series(id).stats(300);
        assert_eq!((stats.now, stats.high), (Some(50.0), Some(50.0)), "the newest reading stays");
        sample(&mut history, 40.0);
        history.restore(cleared);

        let stats = history.series(id).stats(300);
        assert_eq!((stats.now, stats.high), (Some(40.0), Some(90.0)));
        assert_eq!(history.series(id).stats(6 * 3600).low, Some(40.0), "the minute being gathered goes on");
        assert_eq!(history.series(id).fine_total, 62, "nothing counts twice");
    }

    #[test]
    fn nothing_is_left_of_the_last_day_after_a_longer_gap() {
        // At any point in a minute, because the one that was going on is in no bucket yet.
        for before in [1, 59, 60, 61] {
            let mut history = History::default();
            let id = history.id("cpu");
            for value in std::iter::repeat_n(90.0, before) {
                history.set(id, value);
                history.commit();
            }
            history.skip(3 * 24 * 3600);
            history.set(id, 40.0);
            history.commit();
            let stats = history.series(id).stats(24 * 3600);
            assert_eq!((stats.low, stats.high), (Some(40.0), Some(40.0)), "after {before} samples");
        }
    }

    #[test]
    fn unset_series_record_a_gap_and_stay_aligned() {
        let mut history = History::default();
        let (a, b) = (history.id("a"), history.id("b"));
        history.set(a, 1.0);
        history.set(b, 1.0);
        history.commit();
        history.set(a, 2.0);
        history.commit();
        assert_eq!(history.series(a).latest(), Some(2.0));
        assert_eq!(history.series(b).latest(), None);
        assert!(history.series(b).has_data());
    }
}
