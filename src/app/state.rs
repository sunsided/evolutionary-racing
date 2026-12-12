//! What the app knows about the experiment, and the orders it gives to the lab.

use std::collections::VecDeque;
use std::sync::Arc;

use evolutionary_racing::evolution::{Contender, DesignMap, Generation, Recordings, Settings};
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
    /// Its run, or the average of its runs on several courses.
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
    /// Distance of the champion in metres. `None` if that was on another course, which says
    /// nothing about this one.
    pub distance: Option<f32>,
    /// Time of the champion in seconds, if it finished; `None` on another course as well.
    pub time: Option<f32>,
    /// How many of the exam courses the champion finishes. Always comparable.
    pub passed: Option<usize>,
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
    /// The latest generations, oldest first. A change of the course starts over, unless new
    /// courses are the rule.
    pub history: VecDeque<Generation>,
    /// The generation the genetics view shows, by number; `None` follows the latest.
    pub shown: Option<usize>,
    /// Every generation of the experiment in figures.
    pub progress: Vec<Progress>,
    /// Every new champion, with the number of its first generation as one.
    champions: Vec<(usize, Car)>,
    /// The best car per design; `None` until the first report.
    pub designs: Option<DesignMap>,
    /// The courses of the latest generation; empty until the first report.
    pub tracks: Vec<Arc<Track>>,
    /// The course to watch, an index into `tracks`.
    course: usize,
    /// The car the user picked; `None` follows the champion.
    pinned: Option<Car>,
    /// Who races.
    pub lineup: Lineup,
    /// The replay.
    pub race: Race,
    /// The runs of the latest generation.
    recordings: Recordings,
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
            tracks: Vec::new(),
            course: 0,
            pinned: None,
            lineup: Lineup::Contenders,
            race: Race::default(),
            recordings: Recordings::new(),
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
            // Ahead of time, so that there is less to wait for at the end. The browser needs
            // all the time it can get.
            Auto::Watch => watching && (cfg!(target_arch = "wasm32") || self.race.is_decided()),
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

    /// Files a report and, unless that would interrupt something, sends its cars on the course.
    fn take_in(&mut self, report: Report) {
        if report.generation.number == 0 {
            self.progress.clear();
            self.forget();
        } else if !self.is_comparable(&report.tracks) {
            self.forget();
        }

        self.file(report.generation);
        self.recordings = report.recordings;
        self.designs = Some(report.designs);
        self.tracks = report.tracks;
        self.course = self.course.min(self.tracks.len() - 1);

        let interrupts = self.auto == Auto::Turbo && !self.race.is_over();
        if self.lineup == Lineup::Contenders && !interrupts {
            self.race_contenders();
        }
    }

    /// Whether results on `tracks` continue the ones so far: on the same course they do, and
    /// so do averages over ever new ones.
    fn is_comparable(&self, tracks: &[Arc<Track>]) -> bool {
        let averages = tracks.len() > 1 && self.tracks.len() > 1;

        averages || tracks == self.tracks
    }

    /// Drops what belongs to another course or experiment.
    fn forget(&mut self) {
        self.history.clear();
        self.shown = None;
        self.champions.clear();
        self.pinned = None;
        self.lineup = Lineup::Contenders;
        self.race.clear();
        for past in &mut self.progress {
            (past.distance, past.time) = (None, None);
        }
    }

    /// Adds a generation to the books.
    fn file(&mut self, generation: Generation) {
        let champion = generation.champion();
        self.progress.push(Progress {
            number: generation.number,
            distance: Some(champion.metrics.distance),
            time: champion.metrics.finished().then_some(champion.metrics.time),
            passed: generation.passed,
        });
        let reigning = self.champions.last().map(|(_, car)| car.genome.id);
        if reigning != Some(champion.genome.id) {
            self.champions.push((generation.number, champion.into()));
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

    /// Sends the survivors to the courses of the current seed.
    pub fn change_seed(&mut self) {
        self.impatient = true;
        self.lab.change_seed(self.seed, self.settings);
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

    /// The course to watch, as an index into the [courses](State::tracks).
    pub fn course(&self) -> usize {
        self.course
    }

    /// Watches another course, with the same cars as before.
    pub fn watch_course(&mut self, course: usize) {
        self.course = course;
        match self.lineup {
            Lineup::Contenders => self.race_contenders(),
            Lineup::Champions => self.race_champions(),
            Lineup::Solo => self.race_solo(),
        }
    }

    /// Races the latest generation.
    pub fn race_contenders(&mut self) {
        let (Some(generation), Some(track)) = (self.history.back(), self.tracks.get(self.course))
        else {
            return;
        };
        let entries = (generation.contenders.iter())
            .map(|c| Entry {
                id: c.genome.id,
                label: None,
                recording: Arc::clone(&self.recordings[&c.genome.id][self.course]),
            })
            .collect();

        self.lineup = Lineup::Contenders;
        self.racing = generation.number;
        self.race.start(Arc::clone(track), entries);
    }

    /// Races champions from the whole experiment against each other, first and latest included.
    pub fn race_champions(&mut self) {
        let Some(track) = self.tracks.get(self.course) else {
            return;
        };
        let last = self.champions.len().saturating_sub(1);
        let places = self.champions.len().min(CHAMPIONS);
        let entries = (0..places)
            .map(|i| &self.champions[i * last / places.saturating_sub(1).max(1)])
            .rev()
            .map(|(number, car)| Entry {
                label: Some(format!("gen {number}")),
                ..self.enter(car, track)
            })
            .collect();

        self.lineup = Lineup::Champions;
        self.race.start(Arc::clone(track), entries);
    }

    /// Races the focused car alone.
    pub fn race_solo(&mut self) {
        let (Some(car), Some(track)) = (self.focus(), self.tracks.get(self.course)) else {
            return;
        };
        let entry = self.enter(&car, track);

        self.lineup = Lineup::Solo;
        self.race.start(Arc::clone(track), vec![entry]);
    }

    /// Enters `car` for a race on `track`, the course to watch. Cars from the past have to drive
    /// it first.
    fn enter(&self, car: &Car, track: &Track) -> Entry {
        let id = car.genome.id;
        // shortcut: drives on the window's thread, a hitch of well under a second for a few
        // cars; hand it to the lab if races of old cars get bigger.
        let recording = self.recordings.get(&id).map_or_else(
            || Arc::new(drive(Blueprint::new(&car.genome.genes), track)),
            |runs| Arc::clone(&runs[self.course]),
        );

        Entry {
            id,
            label: None,
            recording,
        }
    }
}

#[cfg(test)]
mod tests {
    use evolutionary_racing::evolution::Courses;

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

    /// The exam goes on across a switch to a single course; figures from other courses do not.
    #[test]
    fn only_the_exam_is_remembered_across_courses() {
        let mut state = State::new(1, View::Race);
        state.settings.population = 10;
        let wait_for = |state: &mut State, number: usize| {
            while state.progress.len() <= number {
                state.hurry();
                state.update(0.0);
            }
        };
        wait_for(&mut state, 2);
        assert!(state.progress.iter().all(|p| p.distance.is_some()));
        while state.lab.is_busy() {
            state.update(0.0);
        }

        state.settings.courses = Courses::This;
        let next = state.progress.len();
        wait_for(&mut state, next);

        assert_eq!(state.tracks.len(), 1);
        assert!(state.progress.iter().all(|p| p.passed.is_some()));
        assert!(state.progress[..next].iter().all(|p| p.distance.is_none()));
        assert!(state.progress[next].distance.is_some());
    }

    /// All lineups can race on every course, also cars that are long gone.
    #[test]
    fn every_course_can_be_watched() {
        let mut state = State::new(1, View::Race);
        state.settings.population = 10;
        while state.history.len() < 4 {
            state.hurry();
            state.update(0.0);
        }

        for lineup in [Lineup::Contenders, Lineup::Champions, Lineup::Solo] {
            state.lineup = lineup;
            for course in 0..state.tracks.len() {
                state.watch_course(course);

                assert_eq!(state.race.track(), Some(&state.tracks[course]));
            }
        }
    }
}
