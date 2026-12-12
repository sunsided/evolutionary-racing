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
//! are rehearsed. They usually have them, but not on a new course or when random cars fill up a
//! grown population. The children's own scores only matter once all of them are bred.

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

/// The knobs of the evolution; changes apply from the next generation on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// What to select for.
    pub goal: Goal,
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
    /// Its run.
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

/// Runs by car.
pub type Recordings = BTreeMap<CarId, Arc<Recording>>;

/// The evolution of cars for one course.
pub struct Evolution {
    /// The knobs.
    pub settings: Settings,
    /// The course everyone drives.
    track: Arc<Track>,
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
    /// Starts from scratch on `track`; `seed` decides everything that follows.
    #[must_use]
    pub fn new(settings: Settings, track: Arc<Track>, seed: u64) -> Self {
        Self {
            settings,
            track,
            rng: SplitMix64::new(seed),
            next_id: UNBORN + 1,
            next_number: 0,
            survivors: Vec::new(),
            recordings: Recordings::new(),
            newcomers: Vec::new(),
            designs: empty_design_map(),
        }
    }

    /// The course.
    #[must_use]
    pub fn track(&self) -> &Arc<Track> {
        &self.track
    }

    /// The best car found so far for every design.
    #[must_use]
    pub fn designs(&self) -> &DesignMap {
        &self.designs
    }

    /// Moves the survivors to another course, where they have to prove themselves again.
    pub fn change_track(&mut self, track: Arc<Track>) {
        self.track = track;
        self.recordings.clear();
        self.newcomers.clear();
        self.designs = empty_design_map();
    }

    /// Breeds, drives and selects one generation, on all cores. Returns it with the runs of
    /// all contenders.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn advance(&mut self) -> (Generation, Recordings) {
        loop {
            let missing = self.missing();
            if missing.is_empty() {
                return self.select();
            }

            let runs: Vec<Recording> = missing
                .par_iter()
                .map(|car| drive(Blueprint::new(&car.genes), &self.track))
                .collect();
            for (car, run) in missing.into_iter().zip(runs) {
                self.record(car, run);
            }
        }
    }

    /// The cars whose runs have to be [recorded](Evolution::record) before the coming
    /// generation can go on. Ask again after that: first come the cars it starts from, then
    /// their children. Once nobody is missing, it is time to [select](Evolution::select).
    #[must_use]
    pub fn missing(&self) -> Vec<Genome> {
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
            let known = self.recordings.get(&genome.id).map(|run| run.metrics);
            if known.is_none() {
                unknown.borrow_mut().push(genome.clone());
            }

            known
        });

        unknown.into_inner()
    }

    /// Files the run of one of the [missing](Evolution::missing) cars.
    pub fn record(&mut self, car: Genome, run: Recording) {
        if let Some(design) = run.blueprint.design() {
            let entry = (car.clone(), run.metrics);
            self.designs
                .insert(entry, design_cost(&run.metrics), descriptor(design));
        }

        self.recordings.insert(car.id, Arc::new(run));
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
            let run = &self.recordings[&genome.id];
            assert_eq!(
                run.blueprint,
                Blueprint::new(&genome.genes),
                "the rehearsal bred a different car {}",
                genome.id
            );

            Some(run.metrics)
        });
        let veterans = std::mem::replace(&mut self.survivors, survivors);
        (self.rng, self.next_id) = (rng, next_id);

        let generation = self.conclude(veterans);
        let recordings = self.recordings.clone();
        self.recordings
            .retain(|id, _| self.survivors.iter().any(|s| s.id == *id));

        (generation, recordings)
    }

    /// One NSGA-II run over `generations`, the starting cars being the first, scoring cars with `score` (`None`: not known
    /// yet, which only a rehearsal may say). Returns the survivors and the state of the random
    /// numbers and ids afterwards.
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

    /// Writes up the generation that `veterans` and the newcomers just fought out. On a new
    /// course the veterans drove again and are among the newcomers as well.
    fn conclude(&mut self, veterans: Vec<Genome>) -> Generation {
        let mut newcomers = std::mem::take(&mut self.newcomers);
        newcomers.retain(|n| veterans.iter().all(|v| v.id != n.id));
        let cars = veterans
            .into_iter()
            .map(|genome| (genome, true))
            .chain(newcomers.into_iter().map(|genome| (genome, false)));
        let mut contenders: Vec<Contender> = cars
            .map(|(genome, veteran)| Contender {
                metrics: self.recordings[&genome.id].metrics,
                front: 0,
                veteran,
                survived: self.survivors.iter().any(|s| s.id == genome.id),
                genome,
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

        Generation {
            number,
            coverage: coverage(&contenders),
            contenders,
        }
    }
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

    /// A small experiment after `generations` generations.
    fn evolve(goal: Goal, generations: usize) -> (Evolution, Vec<Generation>) {
        let settings = Settings {
            goal,
            population: 16,
            ..Settings::default()
        };
        let mut evolution = Evolution::new(settings, Arc::new(Track::new(3)), 11);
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
        evolution.change_track(Arc::new(Track::new(4)));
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
}
