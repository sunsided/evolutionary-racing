//! Runs the [`Evolution`] in the background, so the window never waits for physics: on a
//! thread of its own natively, in slices between the frames in the browser, which has no
//! threads to offer. Both follow the same orders and, on the same
//! platform, come to the same results.

#[cfg(any(test, target_arch = "wasm32"))]
mod sliced;
#[cfg(not(target_arch = "wasm32"))]
mod threaded;

use std::sync::Arc;

use crate::evolution::{DesignMap, Evolution, Generation, Recordings, Settings};
use crate::track::Track;

#[cfg(target_arch = "wasm32")]
use self::sliced::Worker;
#[cfg(not(target_arch = "wasm32"))]
use self::threaded::Worker;

/// What the lab can be told to do.
enum Order {
    /// Run one more generation with these settings.
    Advance(Settings),
    /// Move the survivors to the course with this seed, then run one more generation.
    ChangeTrack(u64, Settings),
    /// Throw everything away and start over, course included, with this seed.
    Restart(u64, Settings),
}

impl Order {
    /// Does everything that has to happen before the cars of the generation drive.
    fn prepare(self, evolution: &mut Evolution) {
        match self {
            Self::Advance(settings) => evolution.settings = settings,
            Self::ChangeTrack(seed, settings) => {
                evolution.settings = settings;
                evolution.change_track(Arc::new(Track::new(seed)));
            }
            Self::Restart(seed, settings) => *evolution = start(seed, settings),
        }
    }
}

/// A new experiment, course included.
fn start(seed: u64, settings: Settings) -> Evolution {
    Evolution::new(settings, Arc::new(Track::new(seed)), seed)
}

/// The result of one generation.
pub struct Report {
    /// The contenders and their fate.
    pub generation: Generation,
    /// The run of every contender.
    pub recordings: Recordings,
    /// The best car of every design so far.
    pub designs: DesignMap,
    /// The course they drove.
    pub track: Arc<Track>,
}

impl Report {
    /// Reports on what `evolution` just came up with.
    fn new(evolution: &Evolution, (generation, recordings): (Generation, Recordings)) -> Self {
        Self {
            generation,
            recordings,
            designs: evolution.designs().clone(),
            track: Arc::clone(evolution.track()),
        }
    }
}

/// Takes orders and hands out reports, one per order.
pub struct Lab {
    /// Does the work.
    worker: Worker,
    /// Orders without a report yet.
    pending: usize,
}

impl Lab {
    /// Opens the lab and orders the founders for the course with `seed`.
    #[must_use]
    pub fn open(seed: u64, settings: Settings) -> Self {
        let mut lab = Self {
            worker: Worker::new(start(seed, settings)),
            pending: 0,
        };
        lab.advance(settings);

        lab
    }

    /// Whether there are orders without a report.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.pending > 0
    }

    /// Orders one more generation.
    pub fn advance(&mut self, settings: Settings) {
        self.order(Order::Advance(settings));
    }

    /// Orders the next generation to drive the course with `seed`.
    pub fn change_track(&mut self, seed: u64, settings: Settings) {
        self.order(Order::ChangeTrack(seed, settings));
    }

    /// Orders a new experiment with `seed`.
    pub fn restart(&mut self, seed: u64, settings: Settings) {
        self.order(Order::Restart(seed, settings));
    }

    /// Passes on an order.
    fn order(&mut self, order: Order) {
        self.worker.order(order);
        self.pending += 1;
    }

    /// The next finished generation, if there is one, in the order of the orders. Call this
    /// once per frame: in the browser, this is where the work gets done.
    pub fn report(&mut self) -> Option<Report> {
        let report = self.worker.report()?;
        self.pending -= 1;

        Some(report)
    }
}
