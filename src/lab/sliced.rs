//! The worker for the browser: a little work whenever somebody asks for a report.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use web_time::Instant;

use super::{Order, Report};
use crate::evolution::{Evolution, Generation, Recordings};
use crate::genome::{Blueprint, Genome};
use crate::sim::{Drive, Recording};
use crate::track::Track;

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
    /// What is being done for the current order; `None` between orders.
    stage: Option<Stage>,
}

/// The steps from an order to its report.
enum Stage {
    /// The contenders drive.
    Race {
        /// Cars that wait for their turn, in the order the threaded worker files them.
        waiting: VecDeque<Genome>,
        /// The car on the courses.
        driving: Option<Tour>,
    },
    /// The champion takes the exam.
    Exam {
        /// The generation it won.
        generation: Generation,
        /// The runs of the contenders.
        recordings: Recordings,
        /// The champion on the exam courses.
        driving: Tour,
    },
}

/// A car on its way over several courses, one after the other.
struct Tour {
    /// The car.
    car: Genome,
    /// The courses ahead.
    tracks: VecDeque<Arc<Track>>,
    /// The run in progress; `None` after the last one.
    drive: Option<Drive>,
    /// The runs that are over.
    runs: Vec<Recording>,
}

impl Tour {
    /// Puts `car` on the first start line.
    fn new(car: Genome, tracks: &[Arc<Track>]) -> Self {
        let mut tour = Self {
            car,
            tracks: tracks.iter().cloned().collect(),
            drive: None,
            runs: Vec::new(),
        };
        tour.enter_next_course();

        tour
    }

    /// Puts the car on the next start line, if there is one.
    fn enter_next_course(&mut self) {
        let track = self.tracks.pop_front();
        self.drive = track.map(|track| Drive::new(Blueprint::new(&self.car.genes), &track));
    }

    /// Whether all courses have been driven.
    fn is_over(&self) -> bool {
        self.drive.is_none()
    }

    /// Drives on for a few frames, at most to the end of the current course.
    fn advance(&mut self) {
        let Some(mut drive) = self.drive.take() else {
            return;
        };

        for _ in 0..STRIDE {
            if drive.is_over() {
                self.runs.push(drive.finish());
                self.enter_next_course();
                return;
            }

            drive.advance();
        }
        self.drive = Some(drive);
    }
}

impl Worker {
    /// A worker without orders.
    pub fn new(evolution: Evolution) -> Self {
        Self {
            evolution,
            orders: VecDeque::new(),
            stage: None,
        }
    }

    /// Queues an order.
    pub fn order(&mut self, order: Order) {
        self.orders.push_back(order);
    }

    /// Works for one slice; returns a generation if that completed it.
    pub fn report(&mut self) -> Option<Report> {
        if self.stage.is_none() {
            self.orders.pop_front()?.prepare(&mut self.evolution);
            self.stage = Some(Stage::Race {
                waiting: VecDeque::new(),
                driving: None,
            });
        }

        let start = Instant::now();
        while start.elapsed() < SLICE {
            let report = match self.stage.take()? {
                Stage::Race { waiting, driving } => self.race(waiting, driving),
                Stage::Exam {
                    generation,
                    recordings,
                    driving,
                } => self.examine(generation, recordings, driving),
            };
            if report.is_some() {
                return report;
            }
        }

        None
    }

    /// Continues the race for a few frames. When everybody has driven, the champion goes to the
    /// exam; if it has been there before, that completes the generation.
    fn race(&mut self, mut waiting: VecDeque<Genome>, driving: Option<Tour>) -> Option<Report> {
        if waiting.is_empty() && driving.is_none() {
            waiting = self.evolution.missing().into();
        }

        let next = |car| Tour::new(car, self.evolution.tracks());
        let Some(mut tour) = driving.or_else(|| waiting.pop_front().map(next)) else {
            return self.conclude();
        };

        tour.advance();
        let driving = if tour.is_over() {
            self.evolution.record(tour.car, tour.runs);
            None
        } else {
            Some(tour)
        };
        self.stage = Some(Stage::Race { waiting, driving });

        None
    }

    /// Selects the survivors and sends the champion to the exam, if it needs one.
    fn conclude(&mut self) -> Option<Report> {
        let (generation, recordings) = self.evolution.select();
        if generation.passed.is_some() {
            return Some(Report::new(&self.evolution, (generation, recordings)));
        }

        let champion = generation.champion().genome.clone();
        self.stage = Some(Stage::Exam {
            driving: Tour::new(champion, self.evolution.exam()),
            generation,
            recordings,
        });

        None
    }

    /// Continues the exam for a few frames; the end of it completes the generation.
    fn examine(
        &mut self,
        mut generation: Generation,
        recordings: Recordings,
        mut driving: Tour,
    ) -> Option<Report> {
        driving.advance();
        if driving.is_over() {
            self.evolution.grade(&mut generation, &driving.runs);
            return Some(Report::new(&self.evolution, (generation, recordings)));
        }

        self.stage = Some(Stage::Exam {
            generation,
            recordings,
            driving,
        });

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evolution::{Courses, Settings};

    /// Slicing the work changes nothing about the cars, on one course or on many.
    #[test]
    fn slices_add_up_to_the_same_evolution() {
        let any = Settings {
            population: 10,
            ..Settings::default()
        };
        let this = Settings {
            courses: Courses::This,
            ..any
        };
        let mut whole = Evolution::new(any, 5);
        let mut worker = Worker::new(Evolution::new(any, 5));
        let orders = || {
            [
                Order::Advance(any),
                Order::Advance(any),
                Order::Advance(this),
                Order::ChangeSeed(6, this),
                Order::Restart(7, this),
                Order::Advance(any),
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
