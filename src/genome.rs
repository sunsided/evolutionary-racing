//! The genome (a flat list of numbers) and the car it describes (the [`Blueprint`]).

use std::f32::consts::TAU;
use std::ops::Range;

use rapier2d::prelude::Vector;

/// Hull corners, spaced evenly around the chassis origin.
pub const CORNERS: usize = 8;
/// Wheel slots; each one can be switched off.
pub const WHEELS: usize = 3;
/// Index of the gene for the cruising speed.
const CRUISE: usize = CORNERS;
/// Index of the first wheel's first gene.
const FIRST_WHEEL: usize = CRUISE + 1;
/// Genes per wheel slot: fitted, angle, reach, radius, drive.
const WHEEL_GENES: usize = 5;
/// Length of every genome.
pub const GENES: usize = FIRST_WHEEL + WHEELS * WHEEL_GENES;

/// A wheel slot holds a wheel if its first gene is above this.
const FITTED: f64 = 0.3;
/// Stall torque in N·m that the whole car shares between its driven wheels, so a second driven
/// wheel buys grip, not power.
const ENGINE_TORQUE: f32 = 6.0;

/// Identifies a car over the whole experiment; ids are never reused.
pub type CarId = u32;

/// One individual: its genes, and where they come from.
#[derive(Debug, Clone, PartialEq)]
pub struct Genome {
    /// Unique per car. Survivors keep theirs from generation to generation.
    pub id: CarId,
    /// The cars it was bred from: none for a founder, one for a mutated copy.
    pub parents: Vec<CarId>,
    /// [`GENES`] numbers in `0.0..=1.0`.
    pub genes: Vec<f64>,
}

/// The parts of the genome, in order, for labelling: a name and the genes it covers.
#[must_use]
pub fn sections() -> Vec<(String, Range<usize>)> {
    let wheels = (0..WHEELS).map(|w| {
        let start = FIRST_WHEEL + w * WHEEL_GENES;

        (format!("wheel {}", w + 1), start..start + WHEEL_GENES)
    });

    [
        ("hull".to_owned(), 0..CORNERS),
        ("speed".to_owned(), CRUISE..FIRST_WHEEL),
    ]
    .into_iter()
    .chain(wheels)
    .collect()
}

/// One wheel of a [`Blueprint`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wheel {
    /// Axle position in the chassis frame, in metres.
    pub mount: Vector,
    /// Radius in metres.
    pub radius: f32,
    /// Stall torque of its motor in N·m; `0` for a free-running wheel.
    pub torque: f32,
    /// Speed in rad/s at which its motor stops pushing.
    pub no_load_speed: f32,
}

/// A car as built from a genome: the phenotype. Forward is `+x`, up is `+y`.
#[derive(Debug, Clone, PartialEq)]
pub struct Blueprint {
    /// Corners of the hull, counter-clockwise around the origin; some may lie inside the
    /// convex hull that the car collides with.
    corners: [Vector; CORNERS],
    /// The fitted wheels, `0..=`[`WHEELS`].
    pub wheels: Vec<Wheel>,
}

impl Blueprint {
    /// Decodes `genes`.
    ///
    /// # Panics
    ///
    /// Panics if there are not exactly [`GENES`] genes.
    #[must_use]
    pub fn new(genes: &[f64]) -> Self {
        assert_eq!(genes.len(), GENES, "a genome has {GENES} genes");

        let corners = std::array::from_fn(|i| {
            // A hull twice as long as it is high looks (and drives) like a car.
            let direction = direction(crate::count(i) / crate::count(CORNERS));
            Vector::new(direction.x, direction.y * 0.5) * scale(genes[i], 0.2, 1.1)
        });
        let mut blueprint = Self {
            corners,
            wheels: Vec::new(),
        };
        blueprint.wheels = blueprint.decode_wheels(genes);

        blueprint
    }

    /// Reads the wheel slots and splits the engine's torque between the driven wheels.
    fn decode_wheels(&self, genes: &[f64]) -> Vec<Wheel> {
        let cruise = scale(genes[CRUISE], 2.0, 9.0);
        let mut wheels: Vec<Wheel> = genes[FIRST_WHEEL..]
            .as_chunks::<WHEEL_GENES>()
            .0
            .iter()
            .filter(|slot| slot[0] > FITTED)
            .map(|slot| {
                let radius = scale(slot[3], 0.12, 0.6);

                Wheel {
                    mount: self.towards_edge(scale(slot[1], 0.0, 1.0)) * scale(slot[2], 0.3, 1.0),
                    radius,
                    // Its share for now; below a tenth the wheel runs free.
                    torque: if slot[4] < 0.1 {
                        0.0
                    } else {
                        scale(slot[4], 0.0, 1.0)
                    },
                    no_load_speed: cruise / radius,
                }
            })
            .collect();

        let shares: f32 = wheels.iter().map(|w| w.torque).sum();
        if shares > 0.0 {
            for wheel in &mut wheels {
                wheel.torque *= ENGINE_TORQUE / shares;
            }
        }

        wheels
    }

    /// The point where a ray from the origin, `turn` of a full turn counter-clockwise from
    /// forward, leaves the polygon of the corners.
    fn towards_edge(&self, turn: f32) -> Vector {
        let ray = direction(turn);
        let distance = (0..CORNERS)
            .filter_map(|i| {
                let a = self.corners[i];
                let edge = self.corners[(i + 1) % CORNERS] - a;
                let denominator = ray.perp_dot(edge);
                let along_ray = a.perp_dot(edge) / denominator;
                let along_edge = a.perp_dot(ray) / denominator;

                (along_ray > 0.0 && (-1e-4..=1.0001).contains(&along_edge)).then_some(along_ray)
            })
            .fold(0.0, f32::max);

        ray * distance
    }

    /// The corners, for colliding and drawing; take their convex hull.
    #[must_use]
    pub fn corners(&self) -> &[Vector] {
        &self.corners
    }

    /// The convex hull of the chassis, counter-clockwise.
    #[must_use]
    pub fn hull(&self) -> Vec<Vector> {
        rapier2d::parry::transformation::convex_hull(&self.corners)
    }

    /// The corners of the box around hull and wheels: lower left, upper right.
    #[must_use]
    pub fn extent(&self) -> (Vector, Vector) {
        let discs = self.wheels.iter().map(|w| (w.mount, w.radius));

        self.corners
            .iter()
            .map(|&c| (c, 0.0))
            .chain(discs)
            .fold((Vector::ZERO, Vector::ZERO), |(low, high), (centre, r)| {
                (low.min(centre - r), high.max(centre + r))
            })
    }

    /// What kind of design this is; `None` without wheels.
    #[must_use]
    pub fn design(&self) -> Option<Design> {
        let biggest = self
            .wheels
            .iter()
            .max_by(|a, b| a.radius.total_cmp(&b.radius))?;
        let (low, high) = self
            .corners
            .iter()
            .fold((Vector::ZERO, Vector::ZERO), |(low, high), &corner| {
                (low.min(corner), high.max(corner))
            });
        let size = high - low;

        Some(Design {
            wheels: self.wheels.len(),
            biggest_wheel: third(biggest.mount.x, -0.25, 0.25),
            hull: third(size.y / size.x, 0.4, 0.6),
        })
    }
}

/// The class of a car: how many wheels, where the biggest one sits, and the hull's shape. The
/// same grouping as in the video that inspired this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Design {
    /// Number of wheels, `1..=`[`WHEELS`].
    pub wheels: usize,
    /// Position of the biggest wheel: rear, middle, front as `0..3`.
    pub biggest_wheel: usize,
    /// Height of the hull relative to its length: slim, medium, tall as `0..3`.
    pub hull: usize,
}

/// Which of the ranges below `a`, up to `b`, and above holds `value`.
fn third(value: f32, a: f32, b: f32) -> usize {
    usize::from(value >= a) + usize::from(value > b)
}

/// The unit vector `turn` of a full turn counter-clockwise from forward.
fn direction(turn: f32) -> Vector {
    Vector::from_angle(turn * TAU)
}

/// Maps a gene from `0.0..=1.0` to `low..=high`.
fn scale(gene: f64, low: f32, high: f32) -> f32 {
    #[expect(clippy::cast_possible_truncation, reason = "a gene in 0..=1 fits f32")]
    let gene = gene as f32;

    low + gene * (high - low)
}

#[cfg(test)]
mod tests {
    use evolutionary_planning::SplitMix64;
    use evolutionary_planning::operators::{Initializer, real::Bounds};

    use super::*;

    /// Any genome in bounds builds a car with its axles on the chassis and one shared engine.
    #[test]
    fn random_genomes_are_buildable() {
        let mut rng = SplitMix64::new(3);
        let mut bounds = Bounds::uniform(GENES, 0.0, 1.0);
        for _ in 0..1_000 {
            let car = Blueprint::new(&bounds.initialize(&mut rng));
            let torque: f32 = car.wheels.iter().map(|w| w.torque).sum();

            assert!(torque < ENGINE_TORQUE * 1.001);
            assert!(car.hull().len() >= 3);
            for wheel in &car.wheels {
                assert!(wheel.mount.length() > 0.02 && wheel.mount.length() < 1.2);
            }
        }
    }

    /// The sections cover the genome without gaps.
    #[test]
    fn sections_cover_every_gene() {
        let mut next = 0;
        for (_, range) in sections() {
            assert_eq!(range.start, next);
            next = range.end;
        }
        assert_eq!(next, GENES);
    }
}
