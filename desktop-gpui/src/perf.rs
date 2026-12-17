//! `FUGUE_PERF=1`: logs time to first paint and frame intervals to stderr.
//!
//! The probe is a zero-size canvas painted last, so each timestamp is taken after the rest of the
//! frame has been painted. An interval is the time between two painted frames: while the view is
//! animating it is the frame time (16.7 ms at 60 fps); it is only meaningful during streaming or
//! scrolling, when something asks for a frame every tick. Gaps over a second are reported as stalls.

use std::cell::RefCell;
use std::rc::Rc;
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
    launched: Instant,
    first_paint: Option<Instant>,
    last_frame: Option<Instant>,
    last_report: Instant,
    window: Vec<f64>,
    total: Vec<f64>,
    stalls: Vec<f64>,
}

impl Perf {
    /// `None` unless `FUGUE_PERF` is set, so the probe costs nothing in normal use.
    pub fn from_env(launched: Instant) -> Option<Rc<RefCell<Self>>> {
        std::env::var_os("FUGUE_PERF").map(|_| {
            Rc::new(RefCell::new(Self {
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
            eprintln!("perf first_paint_ms={:.1}", (now - self.launched).as_secs_f64() * 1e3);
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
        if now - self.last_report >= REPORT_EVERY {
            self.last_report = now;
            let longest_stall = self.stalls.iter().copied().fold(0.0, f64::max);
            eprintln!(
                "perf window {} | total {} | stalls={} longest_stall={:.0}ms",
                summary(&mut self.window),
                summary(&mut self.total.clone()),
                self.stalls.len(),
                longest_stall
            );
            self.window.clear();
        }
    }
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
