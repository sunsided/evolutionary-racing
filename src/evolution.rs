//! One generation after another, bred and selected by NSGA-II.
//!
//! [`Nsga2::run`] evaluates cars one by one and only returns at the end, but the app wants
//! every generation, and whoever drives the cars wants to choose how: on all cores, or bit by
//! bit between the frames of a browser. So each generation is its own short run that starts
//! from the last survivors. It is rehearsed before it counts, always with the same random
//! numbers:
//!
//! ```mermaid
//! graph LR
//!     S[survivors] --> M{missing: who has no score yet?}
//!     M -- starting cars, then their children --> D[drive them, record the runs]
//!     D --> M
//!     M -- nobody --> R[select: the real run]
//!     R --> S
//! ```
//!
//! NSGA-II picks parents by their scores, so the starting cars need theirs before the children
//! are rehearsed. They usually have them, but not on new courses or when random cars fill up a
//! grown population. The children's own scores only matter once all of them are bred.
//!
//! On a single course, evolution learns that course by heart. With [`Courses::Any`], every
//! generation therefore gets a few new ones, and a car counts by its average. How well that
//! works shows in an exam: the champion also drives [`EXAM`] courses that nobody is bred on.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use evolutionary_planning::map_elites::{Archive, Grid};
use evolutionary_planning::nsga2::{self, Nsga2};
use evolutionary_planning::operators::real::{Bounds, Clamp, Gaussian, UniformReset};
use evolutionary_planning::operators::sequence::UniformCrossover;
use evolutionary_planning::operators::{
    Crossover, Initializer, Mutation, Repair, Variation, crossover_fn, initializer_fn, mix,
    mutation_fn, repair_fn,
};
use evolutionary_planning::pareto::{hypervolume, non_dominated_sort};
use evolutionary_planning::{Limits, SplitMix64, multi_objective_fn};
use rand_core::Rng;
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;

use crate::genome::{Blueprint, CarId, Design, GENES, Genome, WHEELS};
#[cfg(not(target_arch = "wasm32"))]
use crate::sim::drive;
use crate::sim::{Metrics, Recording};
use crate::track::{LENGTH, Track};

/// The generations NSGA-II has counted once it has scored the cars it starts from.
const STARTERS: u64 = 1;
/// Marks a car that crossover made and that has no id of its own yet.
const UNBORN: CarId = 0;
/// Time, energy and pain that count as the worst case when measuring the Pareto front.
const REFERENCE: [f64; 3] = [90.0, 10_000.0, 10.0];
/// Courses per generation with [`Courses::Any`]. With fewer, luck decides too often; every one
/// costs a run per car.
const COURSES: usize = 3;
/// Courses in the exam.
pub const EXAM: usize = 20;
/// Added to the archive cost of cars that did not finish, so any finisher beats them.
const NOT_FINISHED: f64 = 1_000.0;

/// What the cars are selected for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    /// Get as far as possible; nothing else counts.
    Distance,
    /// Get to the finish. Among those that do: fast, frugal and painless, with no weights;
    /// NSGA-II keeps the whole range of compromises.
    TradeOffs,
}

impl Goal {
    /// Writes the costs of a run into `costs` and returns by how much it misses the
    /// constraint.
    ///
    /// For [`Goal::TradeOffs`] the metres missing to the finish are a constraint violation.
    /// As a fourth objective they would fill the front with cars that save energy by staying
    /// at the start.
    fn judge(self, metrics: &Metrics, costs: &mut [f64]) -> f64 {
        match self {
            Self::Distance => {
                costs[0] = f64::from(-metrics.distance);

                0.0
            }
            Self::TradeOffs => {
                costs.copy_from_slice(&trade_offs(metrics));

                f64::from(LENGTH - metrics.distance)
            }
        }
    }

    /// The number of costs.
    fn objectives(self) -> usize {
        match self {
            Self::Distance => 1,
            Self::TradeOffs => REFERENCE.len(),
        }
    }
}

/// Time, energy and pain as costs.
fn trade_offs(metrics: &Metrics) -> [f64; 3] {
    [metrics.time, metrics.energy, metrics.pain()].map(f64::from)
}

/// Where the cars have to prove themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Courses {
    /// On one course, the same in every generation.
    This,
    /// On several courses that are new in every generation.
    Any,
}

impl Courses {
    /// The seeds of the courses for generation `number` of the experiment with `seed`.
    fn seeds(self, seed: u64, number: usize) -> impl Iterator<Item = u64> {
        let (first, amount) = match self {
            Self::This => (seed, 1),
            Self::Any => (seed.wrapping_add((number * COURSES) as u64), COURSES),
        };

        (0..).take(amount).map(move |i| first.wrapping_add(i))
    }
}

/// The knobs of the evolution; changes apply from the next generation on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// What to select for.
    pub goal: Goal,
    /// Where to drive.
    pub courses: Courses,
    /// Cars per generation, at least 2.
    pub population: usize,
    /// Share of children with two parents; the others are mutated copies.
    pub crossover_rate: f64,
    /// Expected share of genes that change in a child.
    pub mutation_rate: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            goal: Goal::TradeOffs,
            courses: Courses::Any,
            population: 40,
            crossover_rate: 0.8,
            mutation_rate: 0.08,
        }
    }
}

/// A car that drove, and what became of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Contender {
    /// Its genes and ancestry.
    pub genome: Genome,
    /// Its run, or the average of its runs if there were several courses.
    pub metrics: Metrics,
    /// Its Pareto front among the contenders, `0` being the best.
    pub front: usize,
    /// Whether it was carried over from the generation before, instead of bred for this one.
    pub veteran: bool,
    /// Whether it is kept for the next generation.
    pub survived: bool,
}

/// One generation: the survivors of the last one and their children, competing for the same
/// places.
#[derive(Debug, Clone, PartialEq)]
pub struct Generation {
    /// Counts from `0`, the random founders.
    pub number: usize,
    /// All contenders, best first. Never empty.
    pub contenders: Vec<Contender>,
    /// How much of the space between worst case and perfection the finishers cover, `0..=1`:
    /// the hypervolume of their time, energy and pain.
    pub coverage: f64,
    /// How many of the [`EXAM`] courses the champion finishes; `None` until it has been
    /// [graded](Evolution::grade).
    pub passed: Option<usize>,
}

impl Generation {
    /// The best car: the fastest to finish, or else the one that got farthest.
    ///
    /// # Panics
    ///
    /// Never: a generation has contenders.
    #[must_use]
    pub fn champion(&self) -> &Contender {
        &self.contenders[0]
    }
}

/// The best car found for every [`Design`], over all generations.
pub type DesignMap = Archive<(Genome, Metrics)>;

/// Runs by car, one for every course.
pub type Recordings = BTreeMap<CarId, Vec<Arc<Recording>>>;

/// The evolution of cars.
pub struct Evolution {
    /// The knobs.
    pub settings: Settings,
    /// Decides the courses, see [`Courses::seeds`].
    seed: u64,
    /// The courses everyone drives in the coming generation, or in the latest one until
    /// somebody asks who is [missing](Evolution::missing).
    tracks: Vec<Arc<Track>>,
    /// The courses of the exam.
    exam: Vec<Arc<Track>>,
    /// The last car that took the exam, and how many courses it finished.
    graded: Option<(CarId, usize)>,
    /// Source of all randomness.
    rng: SplitMix64,
    /// The id of the next car.
    next_id: CarId,
    /// The number of the next generation.
    next_number: usize,
    /// The cars that made it through the last selection.
    survivors: Vec<Genome>,
    /// The runs of the survivors, so nobody drives twice.
    recordings: Recordings,
    /// The cars that were recorded for the coming generation.
    newcomers: Vec<Genome>,
    /// The best car per design.
    designs: DesignMap,
}

impl Evolution {
    /// Starts from scratch; `seed` decides everything that follows.
    #[must_use]
    pub fn new(settings: Settings, seed: u64) -> Self {
        // Nobody gets there by counting up from a seed of their own.
        let exam = (0..)
            .take(EXAM)
            .map(|i| Arc::new(Track::new(u64::MAX - i)))
            .collect();

        Self {
            settings,
            seed,
            tracks: Vec::new(),
            exam,
            graded: None,
            rng: SplitMix64::new(seed),
            next_id: UNBORN + 1,
            next_number: 0,
            survivors: Vec::new(),
            recordings: Recordings::new(),
            newcomers: Vec::new(),
            designs: empty_design_map(),
        }
    }

    /// The courses of the latest generation, or of the coming one if it has been started.
    #[must_use]
    pub fn tracks(&self) -> &[Arc<Track>] {
        &self.tracks
    }

    /// The courses of the exam.
    #[must_use]
    pub fn exam(&self) -> &[Arc<Track>] {
        &self.exam
    }

    /// The best car found so far for every design.
    #[must_use]
    pub fn designs(&self) -> &DesignMap {
        &self.designs
    }

    /// Moves on to the courses of `seed`, where the survivors have to prove themselves again.
    pub fn change_seed(&mut self, seed: u64) {
        self.seed = seed;
    }

    /// Lays out the courses for the coming generation, unless that has been done.
    fn lay_out_courses(&mut self) {
        let seeds = || self.settings.courses.seeds(self.seed, self.next_number);
        if self.tracks.iter().map(|track| track.seed).eq(seeds()) {
            return;
        }

        let tracks: Vec<Arc<Track>> = seeds().map(|seed| Arc::new(Track::new(seed))).collect();
        // Averages over ever new courses are roughly comparable; a single course is not.
        if tracks.len() == 1 || self.tracks.len() == 1 {
            self.designs = empty_design_map();
        }
        self.tracks = tracks;
        self.recordings.clear();
        self.newcomers.clear();
    }

    /// Breeds, drives and selects one generation, on all cores, and examines its champion.
    /// Returns it with the runs of all contenders.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn advance(&mut self) -> (Generation, Recordings) {
        loop {
            let missing = self.missing();
            if missing.is_empty() {
                break;
            }

            let runs: Vec<Vec<Recording>> = missing
                .par_iter()
                .map(|car| drive_all(car, &self.tracks))
                .collect();
            for (car, runs) in missing.into_iter().zip(runs) {
                self.record(car, runs);
            }
        }

        let (mut generation, recordings) = self.select();
        if generation.passed.is_none() {
            let runs = drive_all(&generation.champion().genome, &self.exam);
            self.grade(&mut generation, &runs);
        }

        (generation, recordings)
    }

    /// Files the `runs` of the champion of `generation` on the [exam](Evolution::exam)
    /// courses.
    pub fn grade(&mut self, generation: &mut Generation, runs: &[Recording]) {
        let passed = runs.iter().filter(|run| run.metrics.finished()).count();
        self.graded = Some((generation.champion().genome.id, passed));
        generation.passed = Some(passed);
    }

    /// The cars whose runs have to be [recorded](Evolution::record) before the coming
    /// generation can go on. Ask again after that: first come the cars it starts from, then
    /// their children. Once nobody is missing, it is time to [select](Evolution::select).
    #[must_use]
    pub fn missing(&mut self) -> Vec<Genome> {
        self.lay_out_courses();

        let starters = self.rehearse(STARTERS);
        if starters.is_empty() && !self.survivors.is_empty() {
            return self.rehearse(STARTERS + 1);
        }

        starters
    }

    /// Goes through the first `generations` of the coming round and returns the cars that have
    /// no score yet.
    fn rehearse(&self, generations: u64) -> Vec<Genome> {
        let unknown = RefCell::new(Vec::new());
        self.round(generations, |genome| {
            let known = self.metrics(genome.id);
            if known.is_none() {
                unknown.borrow_mut().push(genome.clone());
            }

            known
        });

        unknown.into_inner()
    }

    /// What is known about a car on the current courses.
    fn metrics(&self, id: CarId) -> Option<Metrics> {
        let runs = self.recordings.get(&id)?;
        let runs: Vec<Metrics> = runs.iter().map(|run| run.metrics).collect();

        Some(Metrics::average(&runs))
    }

    /// Files the runs of one of the [missing](Evolution::missing) cars, one for every
    /// [course](Evolution::tracks).
    pub fn record(&mut self, car: Genome, runs: Vec<Recording>) {
        let design = runs[0].blueprint.design();
        self.recordings
            .insert(car.id, runs.into_iter().map(Arc::new).collect());

        if let (Some(design), Some(metrics)) = (design, self.metrics(car.id)) {
            let entry = (car.clone(), metrics);
            self.designs
                .insert(entry, design_cost(&metrics), descriptor(design));
        }
        self.newcomers.push(car);
    }

    /// Decides who survives. Returns the generation with the runs of all contenders.
    ///
    /// # Panics
    ///
    /// Panics if cars are still [missing](Evolution::missing).
    pub fn select(&mut self) -> (Generation, Recordings) {
        // The founders only have to be scored; survivors also breed.
        let generations = if self.survivors.is_empty() {
            STARTERS
        } else {
            STARTERS + 1
        };
        let (survivors, rng, next_id) = self.round(generations, |genome| {
            assert_eq!(
                self.recordings[&genome.id][0].blueprint,
                Blueprint::new(&genome.genes),
                "the rehearsal bred a different car {}",
                genome.id
            );

            self.metrics(genome.id)
        });
        let veterans = std::mem::replace(&mut self.survivors, survivors);
        (self.rng, self.next_id) = (rng, next_id);

        let generation = self.conclude(veterans);
        let recordings = self.recordings.clone();
        self.recordings
            .retain(|id, _| self.survivors.iter().any(|s| s.id == *id));

        (generation, recordings)
    }

    /// One NSGA-II run over `generations`, the starting cars being the first, scoring cars with
    /// `score` (`None`: not known yet, which only a rehearsal may say). Returns the survivors
    /// and the state of the random numbers and ids afterwards.
    fn round(
        &self,
        generations: u64,
        score: impl Fn(&Genome) -> Option<Metrics>,
    ) -> (Vec<Genome>, SplitMix64, CarId) {
        let mut rng = self.rng.clone();
        let next_id = Cell::new(self.next_id);
        let goal = self.settings.goal;
        let mut problem =
            multi_objective_fn(goal.objectives(), |genome: &Genome, costs: &mut [f64]| {
                score(genome).map_or(0.0, |metrics| goal.judge(&metrics, costs))
            });
        let config = nsga2::Config {
            population_size: self.settings.population,
            crossover_rate: self.settings.crossover_rate,
            mutation_rate: 1.0,
        };

        let outcome = Nsga2::new(config, self.variation(&next_id)).run(
            &mut problem,
            &mut Limits::generations(generations),
            &mut (),
            &mut rng,
        );
        let survivors = outcome.population.into_iter().map(|e| e.genome).collect();

        (survivors, rng, next_id.get())
    }

    /// The operators: start from the survivors (and random cars if there are too few), mix
    /// the genes of two parents one by one, nudge or redraw some, and register the birth.
    fn variation<'a>(
        &self,
        next_id: &'a Cell<CarId>,
    ) -> Variation<
        impl Initializer<Genome> + use<'a>,
        impl Crossover<Genome> + use<'a>,
        impl Mutation<Genome> + use<'a>,
        impl Repair<Genome> + use<'a>,
    > {
        let bounds = Bounds::uniform(GENES, 0.0, 1.0);
        let rate = Some(self.settings.mutation_rate);
        let mut mutation = mix(
            Gaussian { sigma: 0.12, rate },
            0.8,
            UniformReset {
                bounds: bounds.clone(),
                rate,
            },
            0.2,
        );
        let mut seeds: VecDeque<Genome> = self.survivors.iter().cloned().collect();
        let mut random = bounds.clone();
        let mut clamp = Clamp(bounds);

        Variation {
            init: initializer_fn(move |mut rng: &mut dyn Rng| {
                seeds.pop_front().unwrap_or_else(|| Genome {
                    id: take_id(next_id),
                    parents: Vec::new(),
                    genes: random.initialize(&mut rng),
                })
            }),
            crossover: crossover_fn(|a: &Genome, b: &Genome, mut rng: &mut dyn Rng| {
                UniformCrossover::default()
                    .crossover(&a.genes, &b.genes, &mut rng)
                    .map(|genes| Genome {
                        id: UNBORN,
                        parents: vec![a.id, b.id],
                        genes,
                    })
            }),
            mutation: mutation_fn(move |child: &mut Genome, mut rng: &mut dyn Rng| {
                mutation.mutate(&mut child.genes, &mut rng);
            }),
            repair: repair_fn(move |child: &mut Genome, mut rng: &mut dyn Rng| {
                clamp.repair(&mut child.genes, &mut rng);
                register_birth(child, next_id);
            }),
        }
    }

    /// Writes up the generation that `veterans` and the newcomers just fought out. On new
    /// courses the veterans drove again and are among the newcomers as well; those that had no
    /// place in a smaller population did not, and are left out.
    fn conclude(&mut self, mut veterans: Vec<Genome>) -> Generation {
        veterans.retain(|v| self.recordings.contains_key(&v.id));
        let mut newcomers = std::mem::take(&mut self.newcomers);
        newcomers.retain(|n| veterans.iter().all(|v| v.id != n.id));
        let cars = veterans
            .into_iter()
            .map(|genome| (genome, true))
            .chain(newcomers.into_iter().map(|genome| (genome, false)));
        let mut contenders: Vec<Contender> = cars
            .filter_map(|(genome, veteran)| {
                Some(Contender {
                    metrics: self.metrics(genome.id)?,
                    front: 0,
                    veteran,
                    survived: self.survivors.iter().any(|s| s.id == genome.id),
                    genome,
                })
            })
            .collect();
        assign_fronts(&mut contenders, self.settings.goal);
        contenders.sort_by(|a, b| design_cost(&a.metrics).total_cmp(&design_cost(&b.metrics)));

        // Best first, so a smaller population next time drops the worst.
        self.survivors = (contenders.iter())
            .filter(|c| c.survived)
            .map(|c| c.genome.clone())
            .collect();

        let number = self.next_number;
        self.next_number += 1;
        let passed = self
            .graded
            .filter(|(id, _)| *id == contenders[0].genome.id)
            .map(|(_, passed)| passed);

        Generation {
            number,
            passed,
            coverage: coverage(&contenders),
            contenders,
        }
    }
}

/// Sends `car` over all `tracks`, on all cores.
#[cfg(not(target_arch = "wasm32"))]
fn drive_all(car: &Genome, tracks: &[Arc<Track>]) -> Vec<Recording> {
    tracks
        .par_iter()
        .map(|track| drive(Blueprint::new(&car.genes), track))
        .collect()
}

/// Hands out the next id.
fn take_id(next_id: &Cell<CarId>) -> CarId {
    next_id.replace(next_id.get() + 1)
}

/// Gives a child its own id. Without crossover it arrives as a copy of its only parent.
fn register_birth(child: &mut Genome, next_id: &Cell<CarId>) {
    if child.id != UNBORN {
        child.parents = vec![child.id];
    }

    child.id = take_id(next_id);
}

/// A design map with a cell per [`Design`]: wheel count, biggest wheel, hull shape.
fn empty_design_map() -> DesignMap {
    Archive::new(Grid::new(
        vec![0.5, -0.5, -0.5],
        vec![3.5, 2.5, 2.5],
        vec![WHEELS, 3, 3],
    ))
}

/// The coordinates of `design` in the design map.
fn descriptor(design: Design) -> Vec<f64> {
    [design.wheels, design.biggest_wheel, design.hull]
        .map(|class| f64::from(crate::count(class)))
        .to_vec()
}

/// A single number to rank cars by: the time of finishers, then by missing metres.
fn design_cost(metrics: &Metrics) -> f64 {
    if metrics.finished() {
        f64::from(metrics.time)
    } else {
        NOT_FINISHED + f64::from(LENGTH - metrics.distance)
    }
}

/// Sorts `contenders` into Pareto fronts, the way the selection sees them.
fn assign_fronts(contenders: &mut [Contender], goal: Goal) {
    let mut violations = Vec::with_capacity(contenders.len());
    let mut points = Vec::with_capacity(contenders.len());
    for contender in contenders.iter() {
        let mut costs = vec![0.0; goal.objectives()];
        violations.push(goal.judge(&contender.metrics, &mut costs));
        points.push(costs);
    }

    for (rank, front) in non_dominated_sort(&points, &violations).iter().enumerate() {
        for &i in front {
            contenders[i].front = rank;
        }
    }
}

/// See [`Generation::coverage`].
fn coverage(contenders: &[Contender]) -> f64 {
    let points: Vec<[f64; 3]> = contenders
        .iter()
        .filter(|c| c.metrics.finished())
        .map(|c| trade_offs(&c.metrics))
        .collect();

    hypervolume(&points, &REFERENCE) / REFERENCE.iter().product::<f64>()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small experiment on one course after `generations` generations.
    fn evolve(goal: Goal, generations: usize) -> (Evolution, Vec<Generation>) {
        evolve_on(Courses::This, goal, generations)
    }

    /// A small experiment after `generations` generations.
    fn evolve_on(courses: Courses, goal: Goal, generations: usize) -> (Evolution, Vec<Generation>) {
        let settings = Settings {
            goal,
            courses,
            population: 16,
            ..Settings::default()
        };
        let mut evolution = Evolution::new(settings, 1);
        let history = (0..generations).map(|_| evolution.advance().0).collect();

        (evolution, history)
    }

    /// Cars get better, never worse, and a seed reproduces the whole experiment.
    #[test]
    fn evolution_makes_progress() {
        for goal in [Goal::Distance, Goal::TradeOffs] {
            let (_, history) = evolve(goal, 10);
            let distances: Vec<f32> = history
                .iter()
                .map(|g| g.champion().metrics.distance)
                .collect();

            assert!(distances.is_sorted(), "{distances:?}");
            assert!(distances[9] > distances[0] * 1.5, "{distances:?}");
            assert_eq!(history, evolve(goal, 10).1);
        }
    }

    /// Every generation is the last one's survivors plus as many children of theirs.
    #[test]
    fn bookkeeping_adds_up() {
        let (_, history) = evolve(Goal::TradeOffs, 5);
        for pair in history.windows(2) {
            let survivors: Vec<CarId> = (pair[0].contenders.iter())
                .filter(|c| c.survived)
                .map(|c| c.genome.id)
                .collect();
            let (veterans, children): (Vec<_>, Vec<_>) =
                pair[1].contenders.iter().partition(|c| c.veteran);

            assert_eq!(
                (survivors.len(), veterans.len(), children.len()),
                (16, 16, 16)
            );
            assert!(veterans.iter().all(|v| survivors.contains(&v.genome.id)));
            for child in children {
                assert!((1..=2).contains(&child.genome.parents.len()));
                assert!(child.genome.parents.iter().all(|p| survivors.contains(p)));
                assert!(!survivors.contains(&child.genome.id));
            }
        }
    }

    /// A new course re-examines the same cars and keeps breeding from them.
    #[test]
    fn survivors_move_to_a_new_track() {
        let (mut evolution, history) = evolve(Goal::TradeOffs, 3);
        evolution.change_seed(2);
        let (next, _) = evolution.advance();

        assert_eq!(next.number, 3);
        assert_eq!(next.contenders.len(), 32);
        for veteran in next.contenders.iter().filter(|c| c.veteran) {
            assert!((history[2].contenders.iter()).any(|c| c.genome == veteran.genome));
        }
    }

    /// Random cars that fill up a grown population are scored before anybody breeds.
    #[test]
    fn population_can_change_size() {
        let (mut evolution, _) = evolve(Goal::TradeOffs, 3);
        for population in [30, 10] {
            evolution.settings.population = population;
            let (generation, _) = evolution.advance();
            let survivors = generation.contenders.iter().filter(|c| c.survived);

            assert_eq!(survivors.count(), population);
        }
    }

    /// Every generation drives new courses, veterans included, and the seed decides them all.
    #[test]
    fn any_course_means_new_courses_for_everybody() {
        let (mut evolution, history) = evolve_on(Courses::Any, Goal::TradeOffs, 3);
        let before = evolution.tracks().to_vec();
        let (next, recordings) = evolution.advance();

        assert_eq!(evolution.tracks().len(), 3);
        assert!(evolution.tracks().iter().all(|t| !before.contains(t)));
        assert_eq!(next.contenders.len(), 32);
        for car in &next.contenders {
            let runs = &recordings[&car.genome.id];
            let distances: f32 = runs.iter().map(|run| run.metrics.distance).sum();

            assert_eq!(runs.len(), 3);
            assert!((car.metrics.distance - distances / 3.0).abs() < 1e-3);
        }
        assert_eq!(history, evolve_on(Courses::Any, Goal::TradeOffs, 3).1);
    }

    /// Veterans without a place in a smaller population do not drive the new courses.
    #[test]
    fn population_can_shrink_on_new_courses() {
        let (mut evolution, _) = evolve_on(Courses::Any, Goal::TradeOffs, 2);
        evolution.settings.population = 10;
        let (generation, _) = evolution.advance();

        assert_eq!(generation.contenders.len(), 20);
    }

    /// The exam is the same for everybody, and a champion takes it once.
    #[test]
    fn champions_are_examined() {
        let (evolution, history) = evolve(Goal::TradeOffs, 6);

        for generation in &history {
            let champion = &generation.champion().genome;
            let passed = drive_all(champion, evolution.exam())
                .iter()
                .filter(|run| run.metrics.finished())
                .count();

            assert_eq!(generation.passed, Some(passed));
        }
    }

    /// The design map forgets results from a single course, where times can be much better than
    /// any average.
    #[test]
    fn the_design_map_starts_over_after_a_single_course() {
        let (mut evolution, _) = evolve(Goal::TradeOffs, 5);
        evolution.settings.courses = Courses::Any;
        let (generation, _) = evolution.advance();

        for (_, elite) in evolution.designs().elites() {
            let id = elite.genome.0.id;
            assert!(
                generation
                    .contenders
                    .iter()
                    .any(|c| c.genome.id == id && c.metrics == elite.genome.1)
            );
        }
    }
}
