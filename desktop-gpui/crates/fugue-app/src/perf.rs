//! `FUGUE_PERF=1`: logs time to the first paint call and frame intervals to stderr.
//!
//! The probe is a zero-size canvas painted last, so each timestamp is taken after the rest of the
//! frame has been painted. An interval is the time between two painted frames: while the view is
//! animating it is the frame time (16.7 ms at 60 fps); it is only meaningful during streaming or
//! scrolling, when something asks for a frame every tick. Every gap over a second is a stall: it is counted,
//! summed and kept out of the percentiles, and each report prints the count, total and longest.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{canvas, IntoElement};

const REPORT_EVERY: Duration = Duration::from_secs(5);
/// Intervals before this are startup noise (parsing, first layouts) and stay out of the totals.
const WARMUP: Duration = Duration::from_secs(5);
/// A gap this long is not a slow frame: the compositor stops frame callbacks for a covered or hidden
/// window. It is counted apart so one covered window cannot hide in, or ruin, the percentiles.
const STALL_MS: f64 = 1000.0;

pub struct Perf {
    /// The place of the window in the pool (0 is the main window); every line ends with it, so two windows can be told apart.
    window_index: usize,
    launched: Instant,
    first_paint: Option<Instant>,
    last_frame: Option<Instant>,
    last_report: Instant,
    window: Vec<f64>,
    total: Vec<f64>,
    stalls: Vec<f64>,
    /// Nanoseconds from launch to the latest frame, read by the watchdog thread.
    last_frame_ns: Arc<AtomicU64>,
}

/// Whether `FUGUE_PERF` asks for timing output.
pub fn enabled() -> bool {
    fugue_store::perf_enabled()
}

impl Perf {
    /// `None` unless `FUGUE_PERF` is set, so the probe costs nothing in normal use.
    pub fn from_env(launched: Instant, window_index: usize) -> Option<Rc<RefCell<Self>>> {
        enabled().then(|| {
            let last_frame_ns = Arc::new(AtomicU64::new(0));
            watchdog(launched, last_frame_ns.clone());
            Rc::new(RefCell::new(Self {
                window_index,
                last_frame_ns,
                launched,
                first_paint: None,
                last_frame: None,
                last_report: launched,
                window: Vec::new(),
                total: Vec::new(),
                stalls: Vec::new(),
            }))
        })
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let first = *self.first_paint.get_or_insert_with(|| {
            // Time from `main` to the first paint call: excludes exec and dynamic loading, and Markdown
            // rows may still be parsing.
            eprintln!("perf main_to_first_paint_ms={:.1} win={}", (now - self.launched).as_secs_f64() * 1e3, self.window_index);
            now
        });
        if let Some(last) = self.last_frame {
            let ms = (now - last).as_secs_f64() * 1e3;
            if ms > STALL_MS {
                self.stalls.push(ms);
            } else {
                self.window.push(ms);
                if now - first > WARMUP {
                    self.total.push(ms);
                }
            }
        }
        self.last_frame = Some(now);
        self.last_frame_ns.store((now - self.launched).as_nanos() as u64, Ordering::Relaxed);
        if now - self.last_report >= REPORT_EVERY {
            self.last_report = now;
            let longest_stall = self.stalls.iter().copied().fold(0.0, f64::max);
            let stalled_s = self.stalls.iter().fold(0.0, |a, b| a + b) / 1e3;
            eprintln!(
                "perf window {} | total {} | stalls={} stalled_s={:.1} longest_stall_ms={:.0} win={}",
                summary(&mut self.window),
                summary(&mut self.total.clone()),
                self.stalls.len(),
                stalled_s,
                longest_stall,
                self.window_index
            );
            self.window.clear();
        }
    }
}

/// A gap is only recorded when the next frame ends it, so a window that never wakes again would leave
/// no trace. This thread prints the gap that is still open, once per second, while it lasts.
fn watchdog(launched: Instant, last_frame_ns: Arc<AtomicU64>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        let last = last_frame_ns.load(Ordering::Relaxed);
        if last == 0 {
            continue;
        }
        let gap_ms = launched.elapsed().as_secs_f64() * 1e3 - last as f64 / 1e6;
        if gap_ms > STALL_MS {
            eprintln!("perf open_gap_ms={gap_ms:.0}");
        }
    });
}

fn summary(ms: &mut [f64]) -> String {
    if ms.is_empty() {
        return "n=0".into();
    }
    ms.sort_by(f64::total_cmp);
    let at = |q: f64| ms[((ms.len() - 1) as f64 * q).round() as usize];
    format!("n={} p50={:.1}ms p95={:.1}ms max={:.1}ms", ms.len(), at(0.5), at(0.95), ms[ms.len() - 1])
}

pub fn probe(perf: &Rc<RefCell<Perf>>) -> impl IntoElement {
    let perf = perf.clone();
    canvas(|_, _, _| (), move |_, _, _, _| perf.borrow_mut().frame()).absolute().size_0()
}
