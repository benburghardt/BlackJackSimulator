//! A line that shows how far a long run has got. [FR-RUN-020]

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use bj_sim::Progress;

/// Takes the text to show. Each starts with a carriage return and replaces the last.
pub type ShowProgress<'a> = &'a mut (dyn FnMut(&str) + Send);

/// A run that is over by then shows nothing.
const QUIET_FOR: Duration = Duration::from_secs(2);
const EVERY: Duration = Duration::from_secs(1);

/// The progress of a whole run, every point of a sweep included.
pub(crate) struct ProgressLine<'a> {
    show: ShowProgress<'a>,
    started: Instant,
    next: Instant,
    points: usize,
    total: u64,
    /// Rounds of the points that are over.
    before: u64,
    /// Characters on the screen now.
    width: usize,
}

impl<'a> ProgressLine<'a> {
    /// `total` rounds, over all of the `points`.
    pub fn new(points: usize, total: u64, show: ShowProgress<'a>) -> Self {
        let started = Instant::now();
        ProgressLine { show, started, next: started + QUIET_FOR, points, total, before: 0, width: 0 }
    }

    /// Show the progress of `play`, the point with this index and number of rounds,
    /// from a thread of its own until it returns.
    pub fn during<T>(&mut self, point: usize, rounds: u64, play: impl FnOnce(&Progress) -> T) -> T {
        let progress = Progress::default();
        let (playing, over) = channel::<()>();
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                // Ends when `playing` is dropped, also by a panic.
                let over = over;
                let wait = |next: Instant| over.recv_timeout(next.saturating_duration_since(Instant::now()));
                while wait(self.next) == Err(RecvTimeoutError::Timeout) {
                    self.draw(point, self.before + progress.rounds());
                    self.next = Instant::now() + EVERY;
                }
                self.clear();
            });
            let playing = playing;
            let result = play(&progress);
            drop(playing);
            result
        });
        self.before += rounds;
        result
    }

    fn draw(&mut self, point: usize, done: u64) {
        let text = describe(point, self.points, done, self.total, self.started.elapsed());
        // Spaces cover what is left of a longer line.
        (self.show)(&format!("\r{text:<width$}", width = self.width));
        self.width = text.len();
    }

    fn clear(&mut self) {
        if self.width > 0 {
            (self.show)(&format!("\r{:width$}\r", "", width = self.width));
            self.width = 0;
        }
    }
}

/// Short enough for a narrow terminal, where a line that wraps could not be replaced.
fn describe(point: usize, points: usize, done: u64, total: u64, elapsed: Duration) -> String {
    let point = if points > 1 { format!("point {}/{points}, ", point + 1) } else { String::new() };
    let percent = (done as u128 * 100 / total.max(1) as u128) as u64;
    let rate = done as f64 / elapsed.as_secs_f64().max(1e-9);
    let left = match done {
        0 => String::new(),
        _ => format!(", {} left", duration((total - done.min(total)) as f64 / rate)),
    };
    format!("{point}{percent}%, {} rounds/s{left}", grouped(rate))
}

/// With a comma after each three digits, and a decimal only if it matters.
fn grouped(rate: f64) -> String {
    if rate < 10.0 {
        return format!("{rate:.1}");
    }
    let digits = format!("{rate:.0}");
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn duration(seconds: f64) -> String {
    let s = seconds.ceil() as u64;
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_how_much_is_done_how_fast_and_how_long_is_left() {
        // [FR-RUN-020]
        let after = |secs| Duration::from_secs(secs);
        assert_eq!(describe(0, 1, 0, 1000, after(3)), "0%, 0.0 rounds/s");
        assert_eq!(describe(0, 1, 42, 100, after(6)), "42%, 7.0 rounds/s, 9s left");
        assert_eq!(
            describe(2, 12, 250_000_000, 1_000_000_000, after(100)),
            "point 3/12, 25%, 2,500,000 rounds/s, 5m 00s left"
        );
        assert_eq!(describe(0, 1, 999, 1000, after(1)), "99%, 999 rounds/s, 1s left");
        assert_eq!(describe(0, 1, 1000, 1000, after(1)), "100%, 1,000 rounds/s, 0s left");
        assert_eq!(duration(7384.2), "2h 03m");
    }

    /// Nothing while the run is short, then a line that is cleared at the end.
    #[test]
    fn a_line_is_drawn_when_due_and_cleared_when_a_point_ends() {
        // [FR-RUN-020]
        let mut shown = Vec::new();
        let mut show = |text: &str| shown.push(text.to_string());
        let mut line = ProgressLine::new(2, 200, &mut show);
        assert_eq!(line.during(0, 100, |_| 7), 7);
        line.next = Instant::now();
        line.during(1, 100, |_| std::thread::sleep(Duration::from_millis(300)));
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert!(shown[0].starts_with("\rpoint 2/2, 50%, "), "{shown:?}");
        assert_eq!(shown[1], format!("\r{}\r", " ".repeat(shown[0].len() - 1)));
    }

    #[test]
    fn a_panic_ends_the_line() {
        // [FR-RUN-020] Instead of waiting for it forever.
        let mut show = |_: &str| {};
        let mut line = ProgressLine::new(1, 100, &mut show);
        let play = std::panic::AssertUnwindSafe(|| line.during(0, 100, |_| panic!("on purpose")));
        assert!(std::panic::catch_unwind(play).is_err());
    }
}
