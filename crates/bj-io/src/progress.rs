//! A line that shows how far a long run has got. [FR-RUN-020]

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bj_sim::Progress;

/// Takes the text to show. Each starts with a carriage return and replaces the last.
/// It may block, as writing to a paused terminal does: playing does not wait for it.
pub type ShowProgress = Box<dyn FnMut(&str) + Send>;

/// A run that is over by then shows nothing.
const QUIET_FOR: Duration = Duration::from_secs(2);
const EVERY: Duration = Duration::from_secs(1);
/// How long a point that is over waits for the line to be cleared.
const CLEAR_WITHIN: Duration = Duration::from_secs(1);

/// The progress of a whole run, every point of a sweep included.
pub(crate) struct ProgressLine {
    /// `None` once showing it blocked: the rest of the run goes without.
    line: Option<Line>,
    /// Rounds of the points that are over.
    before: u64,
}

/// What the thread that shows the progress owns while a point is played.
struct Line {
    show: ShowProgress,
    started: Instant,
    next: Instant,
    points: usize,
    total: u64,
    /// Characters on the screen now.
    width: usize,
}

impl ProgressLine {
    /// `total` rounds, over all of the `points`.
    pub fn new(points: usize, total: u64, show: ShowProgress) -> Self {
        let started = Instant::now();
        let line = Line { show, started, next: started + QUIET_FOR, points, total, width: 0 };
        ProgressLine { line: Some(line), before: 0 }
    }

    /// Show the progress of `play`, the point with this index and number of rounds,
    /// from a thread of its own until it returns. The thread shares nothing with the
    /// run but the counters, and is left behind if it is stuck in `show`, so that
    /// a terminal that takes no output cannot hold up what is played.
    pub fn during<T>(&mut self, point: usize, rounds: u64, play: impl FnOnce(&Progress) -> T) -> T {
        let progress = Arc::new(Progress::default());
        let Some(mut line) = self.line.take() else { return play(&progress) };
        let (playing, over) = channel::<()>();
        let (give_back, line_back) = channel();
        let (counters, before) = (progress.clone(), self.before);
        // Without a thread to show it, the run goes without the line.
        let _ = std::thread::Builder::new().spawn(move || {
            // Ends when `playing` is dropped, also by a panic.
            let wait = |next: Instant| over.recv_timeout(next.saturating_duration_since(Instant::now()));
            while wait(line.next) == Err(RecvTimeoutError::Timeout) {
                line.draw(point, before + counters.rounds());
                line.next = Instant::now() + EVERY;
            }
            line.clear();
            let _ = give_back.send(line);
        });
        let result = play(&progress);
        drop(playing);
        self.line = line_back.recv_timeout(CLEAR_WITHIN).ok();
        self.before += rounds;
        result
    }
}

impl Line {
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
    use std::sync::Mutex;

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

    /// A `show` that keeps what it is given.
    fn recorder() -> (ShowProgress, Arc<Mutex<Vec<String>>>) {
        let shown = Arc::new(Mutex::new(Vec::new()));
        let copy = shown.clone();
        (Box::new(move |text: &str| copy.lock().unwrap().push(text.to_string())), shown)
    }

    /// Nothing while the run is short, then a line that is cleared at the end.
    #[test]
    fn a_line_is_drawn_when_due_and_cleared_when_a_point_ends() {
        // [FR-RUN-020]
        let (show, shown) = recorder();
        let mut line = ProgressLine::new(2, 200, show);
        assert_eq!(line.during(0, 100, |_| 7), 7);
        line.line.as_mut().unwrap().next = Instant::now();
        line.during(1, 100, |_| std::thread::sleep(Duration::from_millis(300)));
        let shown = shown.lock().unwrap();
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert!(shown[0].starts_with("\rpoint 2/2, 50%, "), "{shown:?}");
        assert_eq!(shown[1], format!("\r{}\r", " ".repeat(shown[0].len() - 1)));
    }

    #[test]
    fn a_panic_ends_the_line() {
        // [FR-RUN-020] Instead of waiting for it forever.
        let mut line = ProgressLine::new(1, 100, recorder().0);
        let play = std::panic::AssertUnwindSafe(|| line.during(0, 100, |_| panic!("on purpose")));
        assert!(std::panic::catch_unwind(play).is_err());
    }

    /// As in a terminal where text is being selected, or that is paused.
    #[test]
    fn output_that_blocks_does_not_hold_up_the_run() {
        // [FR-RUN-020]
        let (unblock, blocked) = channel::<()>();
        let show: ShowProgress = Box::new(move |_: &str| {
            let _ = blocked.recv();
        });
        let mut line = ProgressLine::new(3, 300, show);
        line.line.as_mut().unwrap().next = Instant::now();
        let start = Instant::now();
        for point in 0..3 {
            line.during(point, 100, |_| std::thread::sleep(Duration::from_millis(100)));
        }
        assert!(start.elapsed() < Duration::from_secs(5), "waits once, not for every point");
        assert!(line.line.is_none());
        drop(unblock);
    }
}
