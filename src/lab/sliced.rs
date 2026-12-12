//! The worker for the browser: a little work whenever somebody asks for a report.

use std::collections::VecDeque;
use std::time::Duration;

use web_time::Instant;

use super::{Order, Report};
use crate::evolution::Evolution;
use crate::genome::{Blueprint, Genome};
use crate::sim::Drive;

/// How long one slice of work takes. It leaves a few milliseconds of a frame at 60 Hz.
const SLICE: Duration = Duration::from_millis(9);
/// Frames of a run between two looks at the clock.
const STRIDE: usize = 10;

/// Runs the evolution in slices.
pub struct Worker {
    /// The evolution.
    evolution: Evolution,
    /// Orders that nobody has looked at yet.
    orders: VecDeque<Order>,
    /// Whether a generation is in the making.
    working: bool,
    /// Cars that wait for their turn, in the order the threaded worker files them.
    waiting: VecDeque<Genome>,
    /// The car on the course.
    driving: Option<(Genome, Drive)>,
}

impl Worker {
    /// A worker without orders.
    pub fn new(evolution: Evolution) -> Self {
        Self {
            evolution,
            orders: VecDeque::new(),
            working: false,
            waiting: VecDeque::new(),
            driving: None,
        }
    }

    /// Queues an order.
    pub fn order(&mut self, order: Order) {
        self.orders.push_back(order);
    }

    /// Works for one slice; returns a generation if that completed it.
    pub fn report(&mut self) -> Option<Report> {
        if !self.working {
            self.orders.pop_front()?.prepare(&mut self.evolution);
            self.working = true;
        }

        let start = Instant::now();
        while start.elapsed() < SLICE {
            if self.driving.is_none() && !self.send_next() {
                self.working = false;
                let result = self.evolution.select();
                return Some(Report::new(&self.evolution, result));
            }

            self.drive_on();
        }

        None
    }

    /// Puts the next car on the start line; returns `false` if everybody has driven.
    fn send_next(&mut self) -> bool {
        if self.waiting.is_empty() {
            self.waiting = self.evolution.missing().into();
        }

        self.driving = self.waiting.pop_front().map(|car| {
            let drive = Drive::new(Blueprint::new(&car.genes), self.evolution.track());

            (car, drive)
        });

        self.driving.is_some()
    }

    /// Continues the current run for a few frames, and files it when it is over.
    fn drive_on(&mut self) {
        let Some((car, mut drive)) = self.driving.take() else {
            return;
        };

        for _ in 0..STRIDE {
            if drive.is_over() {
                self.evolution.record(car, drive.finish());
                return;
            }

            drive.advance();
        }
        self.driving = Some((car, drive));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evolution::{Goal, Settings};
    use crate::lab::start;

    /// Slicing the work changes nothing about the cars, also across a change of course.
    #[test]
    fn slices_add_up_to_the_same_evolution() {
        let settings = Settings {
            goal: Goal::TradeOffs,
            population: 10,
            ..Settings::default()
        };
        let mut whole = start(5, settings);
        let mut worker = Worker::new(start(5, settings));
        let orders = || {
            [
                Order::Advance(settings),
                Order::Advance(settings),
                Order::ChangeTrack(6, settings),
                Order::Restart(7, settings),
                Order::Advance(settings),
            ]
        };
        for order in orders() {
            worker.order(order);
        }

        for order in orders() {
            order.prepare(&mut whole);
            let (generation, recordings) = whole.advance();
            let report = std::iter::repeat_with(|| worker.report())
                .flatten()
                .next()
                .unwrap();

            assert_eq!(report.generation, generation);
            assert_eq!(report.recordings, recordings);
        }
    }
}
