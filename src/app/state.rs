//! What the app knows about the experiment, and the orders it gives to the lab.

use std::collections::VecDeque;
use std::sync::Arc;

use evolutionary_racing::evolution::{Contender, DesignMap, Generation, Settings};
use evolutionary_racing::genome::{Blueprint, CarId, Genome};
use evolutionary_racing::lab::{Lab, Report};
use evolutionary_racing::sim::{Metrics, drive};
use evolutionary_racing::track::Track;

use super::race::{Entry, Race};
use super::view::View;

/// Generations kept for looking back; older ones are dropped.
const HISTORY: usize = 500;
/// At most this many champions race each other.
const CHAMPIONS: usize = 8;

/// Who decides when the next generation is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auto {
    /// The race: the next generation comes when the current one has driven.
    Watch,
    /// Nobody waits for races.
    Turbo,
    /// The user.
    Off,
}

/// Who is on the course in the race view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lineup {
    /// Everybody in the latest generation.
    Contenders,
    /// Champions of different generations.
    Champions,
    /// The selected car.
    Solo,
}

/// A car somebody might want to look at.
#[derive(Debug, Clone, PartialEq)]
pub struct Car {
    /// Its genes and ancestry.
    pub genome: Genome,
    /// Its run on the current course.
    pub metrics: Metrics,
}

impl From<&Contender> for Car {
    fn from(contender: &Contender) -> Self {
        Self {
            genome: contender.genome.clone(),
            metrics: contender.metrics,
        }
    }
}

/// The figures of one generation that the charts show, for the whole experiment.
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    /// Generation number.
    pub number: usize,
    /// Distance of the champion in metres.
    pub distance: f32,
    /// Time of the champion in seconds, if it finished.
    pub time: Option<f32>,
}

/// Everything the views show.
pub struct State {
    /// The evolution, on its own thread.
    lab: Lab,
    /// The knobs; they go out with every order.
    pub settings: Settings,
    /// Seed for the next new course or fresh start.
    pub seed: u64,
    /// The view on the canvas.
    pub view: View,
    /// When the next generation comes.
    pub auto: Auto,
    /// The latest generations on the current course, oldest first.
    pub history: VecDeque<Generation>,
    /// The generation the genetics view shows, by number; `None` follows the latest.
    pub shown: Option<usize>,
    /// Every generation on the current course in figures.
    pub progress: Vec<Progress>,
    /// Every car that was the first to beat all before it, ready to race again.
    champions: Vec<Entry>,
    /// The best car per design; `None` until the first report.
    pub designs: Option<DesignMap>,
    /// The course; `None` until the first report.
    pub track: Option<Arc<Track>>,
    /// The car the user picked; `None` follows the champion.
    pinned: Option<Car>,
    /// Who races.
    pub lineup: Lineup,
    /// The replay.
    pub race: Race,
    /// The latest generation, ready to race.
    grid: Vec<Entry>,
    /// The generation whose contenders race, or raced last. Turbo leaves it behind.
    pub racing: usize,
    /// A generation that waits for the current race to end.
    next: Option<Report>,
    /// Whether the user asked for the next generation, so that it must not wait.
    impatient: bool,
    /// Whether the controls are open; only small windows can close them.
    pub controls_open: bool,
}

impl State {
    /// Opens the lab with an experiment from `seed`.
    pub fn new(seed: u64, view: View) -> Self {
        let settings = Settings::default();

        Self {
            lab: Lab::open(seed, settings),
            settings,
            seed,
            view,
            auto: Auto::Watch,
            history: VecDeque::new(),
            shown: None,
            progress: Vec::new(),
            champions: Vec::new(),
            designs: None,
            track: None,
            pinned: None,
            lineup: Lineup::Contenders,
            race: Race::default(),
            grid: Vec::new(),
            racing: 0,
            next: None,
            impatient: false,
            controls_open: false,
        }
    }

    /// One frame: takes in reports, runs the replay, and orders what is due.
    pub fn update(&mut self, dt: f32) {
        self.race.advance(dt);
        if self.next.is_none() {
            self.next = self.lab.report();
        }

        let watching = self.auto == Auto::Watch && self.lineup == Lineup::Contenders;
        let wait = watching && !self.impatient && !self.race.is_over();
        if !wait && let Some(report) = self.next.take() {
            self.impatient = self.impatient && self.lab.is_busy();
            self.take_in(report);
        }

        let due = match self.auto {
            // Ahead of time, so that there is less to wait for at the end.
            Auto::Watch => watching && self.race.is_decided(),
            Auto::Turbo => true,
            Auto::Off => false,
        };
        if due {
            self.advance();
        }

        if self.race.is_over() && !watching {
            // Evolution may have moved on during the race.
            if self.lineup == Lineup::Contenders {
                self.race_contenders();
            } else {
                self.race.restart();
            }
        }
    }

    /// Files a report and, unless that would interrupt something, puts its cars on the grid.
    fn take_in(&mut self, report: Report) {
        let new_course = self.track.as_ref() != Some(&report.track);
        if new_course || report.generation.number == 0 {
            self.forget();
        }

        self.grid = (report.generation.contenders.iter())
            .map(|c| Entry {
                id: c.genome.id,
                label: None,
                recording: Arc::clone(&report.recordings[&c.genome.id]),
            })
            .collect();
        self.file(report.generation);
        self.designs = Some(report.designs);
        self.track = Some(report.track);

        let interrupts = self.auto == Auto::Turbo && !self.race.is_over();
        if self.lineup == Lineup::Contenders && !interrupts {
            self.race_contenders();
        }
    }

    /// Drops what belongs to another course or experiment.
    fn forget(&mut self) {
        self.history.clear();
        self.shown = None;
        self.progress.clear();
        self.champions.clear();
        self.pinned = None;
        self.lineup = Lineup::Contenders;
        self.race.start(Vec::new());
    }

    /// Adds a generation to the books.
    fn file(&mut self, generation: Generation) {
        let champion = generation.champion();
        self.progress.push(Progress {
            number: generation.number,
            distance: champion.metrics.distance,
            time: champion.metrics.finished().then_some(champion.metrics.time),
        });
        let reigning = self.champions.last().map(|entry| entry.id);
        if reigning != Some(champion.genome.id) {
            // The champion comes first in the generation, and so it does on the grid.
            self.champions.extend(self.grid.first().map(|entry| Entry {
                label: Some(format!("gen {}", generation.number)),
                ..entry.clone()
            }));
        }

        self.history.push_back(generation);
        if self.history.len() > HISTORY {
            self.history.pop_front();
        }
    }

    /// Orders the next generation, unless one is already on its way.
    pub fn advance(&mut self) {
        if !self.lab.is_busy() && self.next.is_none() {
            self.lab.advance(self.settings);
        }
    }

    /// Orders the next generation and does not wait for the race to end.
    pub fn hurry(&mut self) {
        self.impatient = true;
        self.advance();
    }

    /// Sends the survivors to the course with the current seed.
    pub fn change_track(&mut self) {
        self.impatient = true;
        self.lab.change_track(self.seed, self.settings);
    }

    /// Starts over with the current seed.
    pub fn restart(&mut self) {
        self.impatient = true;
        self.lab.restart(self.seed, self.settings);
    }

    /// Selects a car, or with `None` whoever is champion.
    pub fn pin(&mut self, car: Option<Car>) {
        self.pinned = car;
        if self.lineup == Lineup::Solo {
            self.race_solo();
        }
    }

    /// Whether the user picked the focused car.
    pub fn is_pinned(&self) -> bool {
        self.pinned.is_some()
    }

    /// The car everything revolves around: the picked one or the latest champion.
    pub fn focus(&self) -> Option<Car> {
        let champion = || Some(self.history.back()?.champion().into());

        self.pinned.clone().or_else(champion)
    }

    /// The generation the genetics view shows, and the one before it if it is still known.
    pub fn shown_pair(&self) -> Option<(Option<&Generation>, &Generation)> {
        let first = self.history.front()?.number;
        let last = self.history.len() - 1;
        let index = self
            .shown
            .map_or(last, |n| n.saturating_sub(first).min(last));
        let before = index.checked_sub(1).map(|i| &self.history[i]);

        Some((before, &self.history[index]))
    }

    /// Looks a car up in the books, latest generation first.
    pub fn find(&self, id: CarId) -> Option<Car> {
        self.history
            .iter()
            .rev()
            .flat_map(|generation| &generation.contenders)
            .find(|c| c.genome.id == id)
            .map(Car::from)
    }

    /// Races the latest generation.
    pub fn race_contenders(&mut self) {
        self.lineup = Lineup::Contenders;
        self.racing = self.history.back().map_or(0, |g| g.number);
        self.race.start(self.grid.clone());
    }

    /// Races champions from the whole experiment against each other, first and latest included.
    pub fn race_champions(&mut self) {
        let last = self.champions.len().saturating_sub(1);
        let places = self.champions.len().min(CHAMPIONS);
        let entries = (0..places)
            .map(|i| self.champions[i * last / places.saturating_sub(1).max(1)].clone())
            .rev()
            .collect();

        self.lineup = Lineup::Champions;
        self.race.start(entries);
    }

    /// Races the focused car alone. Cars from the past drive again and repeat their run exactly.
    pub fn race_solo(&mut self) {
        let (Some(car), Some(track)) = (self.focus(), &self.track) else {
            return;
        };
        let recorded = (self.grid.iter().chain(&self.champions))
            .find(|entry| entry.id == car.genome.id)
            .map(|entry| Arc::clone(&entry.recording));
        let recording =
            recorded.unwrap_or_else(|| Arc::new(drive(Blueprint::new(&car.genome.genes), track)));

        self.lineup = Lineup::Solo;
        self.race.start(vec![Entry {
            id: car.genome.id,
            label: None,
            recording,
        }]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turbo does not interrupt a race, but the next one is between the latest cars, also if no
    /// generation arrives just when the race ends.
    #[test]
    fn the_next_race_is_up_to_date() {
        let mut state = State::new(1, View::Race);
        state.auto = Auto::Turbo;
        while state.history.len() < 3 {
            state.update(0.0);
        }
        // No more news from here on.
        while state.lab.is_busy() {
            state.lab.report();
        }
        state.auto = Auto::Off;
        assert_eq!(state.racing, 0);

        state.update(1000.0);

        let latest = state.history.back().map(|generation| generation.number);
        assert_eq!(Some(state.racing), latest);
    }
}
