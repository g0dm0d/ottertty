//! How long the window's work takes, printed every second with `--stats`.
use std::time::{Duration, Instant};

pub struct Stats {
    since: Instant,
    pumps: Work,
    paints: Work,
}

#[derive(Default)]
struct Work {
    times: Vec<Duration>,
}

impl Default for Stats {
    fn default() -> Self {
        Stats { since: Instant::now(), pumps: Work::default(), paints: Work::default() }
    }
}

impl Work {
    fn take(&mut self) -> String {
        let mut times = std::mem::take(&mut self.times);
        times.sort();
        let ms = |d: Option<&Duration>| d.map_or(0., |d| d.as_secs_f64() * 1e3);
        format!("{:4} x median {:.2} ms, worst {:.2} ms", times.len(), ms(times.get(times.len() / 2)), ms(times.last()))
    }
}

impl Stats {
    /// The terminal copy took in output.
    pub fn pumped(&mut self, took: Duration) {
        self.pumps.times.push(took);
    }

    /// A frame was painted.
    pub fn painted(&mut self, took: Duration) {
        self.paints.times.push(took);
        if self.since.elapsed() >= Duration::from_secs(1) {
            eprintln!("paint {}; parse {}", self.paints.take(), self.pumps.take());
            self.since = Instant::now();
        }
    }
}
