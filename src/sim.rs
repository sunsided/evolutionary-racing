//! Drives one car over the course, alone in its own physics world, and records the run.
//!
//! The recording is what gets scored and what the app plays back, so the two cannot differ.
//! Same blueprint, same course: same run, bit for bit.

use std::f32::consts::PI;

use rapier2d::prelude::*;

use crate::genome::{Blueprint, Wheel};
use crate::track::{LENGTH, Track};

/// Physics steps per second.
const STEPS_PER_SECOND: f32 = 120.0;
/// Physics steps between two recorded frames.
const STEPS_PER_FRAME: usize = 2;
/// Recorded frames per second.
pub const FRAMES_PER_SECOND: f32 = 60.0;
/// A run ends after this many frames at the latest (90 s).
const MAX_FRAMES: usize = 90 * 60;
/// A run ends after this many frames without progress (4 s).
const PATIENCE: usize = 4 * 60;
/// What counts as progress, in metres.
const PROGRESS: f32 = 0.3;
/// How far the ground's solid pieces reach down, in metres.
const GROUND_DEPTH: f32 = 4.0;
/// Mass of the hull per area, in kg/m².
const HULL_DENSITY: f32 = 1.0;
/// Mass of a wheel per area, in kg/m². Being heavier than the hull keeps big wheels from being
/// the answer to everything: their mass grows with the square of the radius, and the engine has
/// to lift it over every bump. Much heavier, and cars rather shed wheels than carry them.
const WHEEL_DENSITY: f32 = 2.0;
/// Friction of the hull on the ground.
const HULL_FRICTION: f32 = 1.0;
/// Mass of the driver in kg, sitting at the chassis origin. Without it, a hull could become a
/// weightless needle that drags behind a wheel for free.
const DRIVER_MASS: f32 = 1.0;
/// Dragging the hull all the way hurts as much as being shaken by this many g.
const SCRAPE_PAIN: f32 = 5.0;
/// Collision group of the car's parts, which pass through each other.
const CAR: Group = Group::GROUP_1;
/// Collision group of the ground.
const GROUND: Group = Group::GROUP_2;

/// How a run went.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Farthest point reached in metres, at most [`LENGTH`].
    pub distance: f32,
    /// Duration in seconds until the finish line, or until the car gave up.
    pub time: f32,
    /// Electrical energy the motors drew, in joules. A stalled motor draws the most.
    pub energy: f32,
    /// Root mean square acceleration of the chassis in g: how badly the driver is shaken.
    pub shake: f32,
    /// How many metres the hull was dragged over the ground.
    pub scrape: f32,
}

impl Metrics {
    /// The average of several runs. It has only [finished](Metrics::finished) if all of them
    /// have.
    ///
    /// # Panics
    ///
    /// Panics if there are no `runs`.
    #[must_use]
    pub fn average(runs: &[Self]) -> Self {
        assert!(!runs.is_empty(), "nothing to average");
        let mean = |value: fn(&Self) -> f32| {
            runs.iter().map(value).sum::<f32>() / crate::count(runs.len())
        };

        Self {
            distance: mean(|m| m.distance),
            time: mean(|m| m.time),
            energy: mean(|m| m.energy),
            shake: mean(|m| m.shake),
            scrape: mean(|m| m.scrape),
        }
    }

    /// What the ride does to the driver, who sits in the hull: the shaking, plus up to
    /// [`SCRAPE_PAIN`] for the share of the way spent on the belly.
    #[must_use]
    pub fn pain(&self) -> f32 {
        self.shake + SCRAPE_PAIN * (self.scrape / self.distance.max(1.0)).min(1.0)
    }

    /// Whether the car crossed the finish line.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.distance >= LENGTH
    }
}

/// Position and orientation of one rigid body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// World position in metres.
    pub at: Vector,
    /// Counter-clockwise rotation in radians, `-π..=π`.
    pub angle: f32,
}

/// Everything that happened in one run.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    /// The car that drove.
    pub blueprint: Blueprint,
    /// How it went.
    pub metrics: Metrics,
    /// One entry per frame: the chassis, then the wheels in blueprint order. Never empty.
    frames: Vec<Vec<Placement>>,
}

impl Recording {
    /// Duration in seconds.
    #[must_use]
    pub fn duration(&self) -> f32 {
        crate::count(self.frames.len() - 1) / FRAMES_PER_SECOND
    }

    /// Chassis and wheels at `time` seconds, interpolated; the car stays where it ended.
    #[must_use]
    pub fn at(&self, time: f32) -> Vec<Placement> {
        let position = (time * FRAMES_PER_SECOND).clamp(0.0, crate::count(self.frames.len() - 1));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to the frame range"
        )]
        let frame = position as usize;
        let next = (frame + 1).min(self.frames.len() - 1);

        self.frames[frame]
            .iter()
            .zip(&self.frames[next])
            .map(|(a, b)| blend(a, b, position.fract()))
            .collect()
    }
}

/// The placement `t` of the way from `a` to `b`, turning the short way round.
fn blend(a: &Placement, b: &Placement, t: f32) -> Placement {
    let turn = (b.angle - a.angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI;

    Placement {
        at: a.at.lerp(b.at, t),
        angle: a.angle + turn * t,
    }
}

/// Sends `blueprint` over `track` until it finishes, gives up or runs out of time.
#[must_use]
pub fn drive(blueprint: Blueprint, track: &Track) -> Recording {
    let mut drive = Drive::new(blueprint, track);
    while !drive.is_over() {
        drive.advance();
    }

    drive.finish()
}

/// A run that can be interrupted after every frame. [`drive`] does it in one go, with the same
/// result.
pub struct Drive {
    /// The car that drives.
    blueprint: Blueprint,
    /// Its physics.
    run: Run,
    /// The frames so far; see [`Recording`].
    frames: Vec<Vec<Placement>>,
    /// Whether the solver blew up.
    failed: bool,
}

impl Drive {
    /// Puts `blueprint` on the start line of `track`.
    #[must_use]
    pub fn new(blueprint: Blueprint, track: &Track) -> Self {
        let run = Run::new(&blueprint, track);

        Self {
            frames: vec![run.placements()],
            run,
            blueprint,
            failed: false,
        }
    }

    /// Whether the car has finished, given up or run out of time.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.failed || self.run.is_over(self.frames.len())
    }

    /// Drives on for one frame.
    pub fn advance(&mut self) {
        for _ in 0..STEPS_PER_FRAME {
            self.run.step();
        }

        let placements = self.run.placements();
        // A solver blow-up ends the run; the car keeps what it reached before.
        self.failed = placements.iter().any(|p| !p.at.is_finite());
        if !self.failed {
            self.run.note_progress(self.frames.len());
            self.frames.push(placements);
        }
    }

    /// Ends the run and returns what happened.
    #[must_use]
    pub fn finish(self) -> Recording {
        Recording {
            blueprint: self.blueprint,
            metrics: self.run.metrics(self.frames.len() - 1),
            frames: self.frames,
        }
    }
}

/// A run in progress.
struct Run {
    /// The physics of this car only.
    world: PhysicsWorld,
    /// The chassis.
    chassis: RigidBodyHandle,
    /// The hull, the part of the chassis that can touch the ground.
    hull: ColliderHandle,
    /// The wheels with their bodies.
    wheels: Vec<(Wheel, RigidBodyHandle)>,
    /// Farthest chassis position so far.
    farthest: f32,
    /// Position and frame of the last progress worth the name.
    milestone: (f32, usize),
    /// Energy drawn so far, in joules.
    energy: f32,
    /// Metres the hull was dragged so far.
    scrape: f32,
    /// Sum over all steps of the squared chassis acceleration in (m/s²)².
    squared_acceleration: f32,
    /// Steps taken.
    steps: usize,
}

impl Run {
    /// Puts the car on the start line, just above the ground.
    fn new(blueprint: &Blueprint, track: &Track) -> Self {
        let mut world = PhysicsWorld::default();
        world.integration_parameters.dt = 1.0 / STEPS_PER_SECOND;
        lay_ground(&mut world, track);

        let start = Vector::new(0.0, 0.02 - blueprint.extent().0.y);
        let (chassis, hull) = insert_chassis(&mut world, blueprint, start);
        let wheels = blueprint
            .wheels
            .iter()
            .map(|wheel| (*wheel, insert_wheel(&mut world, chassis, wheel, start)))
            .collect();

        Self {
            world,
            chassis,
            hull,
            wheels,
            farthest: 0.0,
            milestone: (0.0, 0),
            energy: 0.0,
            scrape: 0.0,
            squared_acceleration: 0.0,
            steps: 0,
        }
    }

    /// Advances the physics by one step and meters it.
    fn step(&mut self) {
        let before = self.world.bodies[self.chassis].linvel();
        self.world.step();
        let after = self.world.bodies[self.chassis].linvel();

        self.steps += 1;
        self.squared_acceleration += ((after - before) * STEPS_PER_SECOND).length_squared();
        self.energy += self.power() / STEPS_PER_SECOND;
        self.scrape += self.scraping_speed() / STEPS_PER_SECOND;
    }

    /// How fast the hull slides over the ground right now, in m/s; `0.0` if it does not touch.
    fn scraping_speed(&self) -> f32 {
        let chassis = &self.world.bodies[self.chassis];

        self.world
            .contact_pairs_with(self.hull)
            .filter(|pair| pair.total_impulse_magnitude() > 0.0)
            .filter_map(|pair| pair.find_deepest_contact())
            .map(|(manifold, contact)| {
                let hull_first = manifold.data.rigid_body1 == Some(self.chassis);
                let local = if hull_first {
                    contact.local_p1
                } else {
                    contact.local_p2
                };
                let velocity = chassis.velocity_at_point(chassis.position() * local);

                velocity.perp_dot(manifold.data.normal).abs()
            })
            .fold(0.0, f32::max)
    }

    /// Electrical power the motors draw right now, in watts: for a DC motor that is torque
    /// times no-load speed, of which the part it does not turn into motion becomes heat.
    fn power(&self) -> f32 {
        let chassis_spin = self.world.bodies[self.chassis].angvel();

        self.wheels
            .iter()
            .map(|(wheel, body)| {
                // Forward is clockwise, so forward spin is negative.
                let speed = chassis_spin - self.world.bodies[*body].angvel();
                let torque = wheel.torque * (1.0 - speed / wheel.no_load_speed);

                torque.max(0.0) * wheel.no_load_speed
            })
            .sum()
    }

    /// Where chassis and wheels are.
    fn placements(&self) -> Vec<Placement> {
        std::iter::once(self.chassis)
            .chain(self.wheels.iter().map(|(_, body)| *body))
            .map(|body| {
                let body = &self.world.bodies[body];

                Placement {
                    at: body.translation(),
                    angle: body.rotation().angle(),
                }
            })
            .collect()
    }

    /// Updates the farthest point and the milestone after frame number `frame`.
    fn note_progress(&mut self, frame: usize) {
        self.farthest = self
            .farthest
            .max(self.world.bodies[self.chassis].translation().x);
        if self.farthest > self.milestone.0 + PROGRESS {
            self.milestone = (self.farthest, frame);
        }
    }

    /// Whether the run ends after `frames` frames.
    fn is_over(&self, frames: usize) -> bool {
        self.farthest >= LENGTH || frames > MAX_FRAMES || frames > self.milestone.1 + PATIENCE
    }

    /// The result of a run of `frames` frames.
    fn metrics(&self, frames: usize) -> Metrics {
        let mean_square = self.squared_acceleration / crate::count(self.steps.max(1));

        Metrics {
            distance: self.farthest.min(LENGTH),
            time: crate::count(frames) / FRAMES_PER_SECOND,
            energy: self.energy,
            shake: mean_square.sqrt() / 9.81,
            scrape: self.scrape,
        }
    }
}

/// Adds the course as one solid block per leg, so fast wheels cannot slip through.
fn lay_ground(world: &mut PhysicsWorld, track: &Track) {
    let down = Vector::new(0.0, -GROUND_DEPTH);
    for leg in track.surface.windows(2) {
        let corners = vec![leg[0] + down, leg[1] + down, leg[1], leg[0]];
        let block = ColliderBuilder::convex_polyline(corners)
            .expect("the surface runs left to right, so every leg has an area")
            .friction(1.0)
            .collision_groups(groups(GROUND, CAR));
        world.insert_collider(block, None);
    }
}

/// Adds the chassis with its origin, where the driver sits, at `start`.
fn insert_chassis(
    world: &mut PhysicsWorld,
    blueprint: &Blueprint,
    start: Vector,
) -> (RigidBodyHandle, ColliderHandle) {
    let hull = ColliderBuilder::convex_hull(blueprint.corners())
        .expect("corners surround the origin, so the hull has an area")
        .density(HULL_DENSITY)
        .friction(HULL_FRICTION)
        .friction_combine_rule(CoefficientCombineRule::Max)
        .collision_groups(groups(CAR, GROUND));
    // A disc, for the driver's share of the moment of inertia.
    let driver = MassProperties::from_ball(DRIVER_MASS / (PI * 0.15 * 0.15), 0.15);
    let body = moving_body(start).additional_mass_properties(driver);

    world.insert(body, hull)
}

/// Adds a wheel and its motor to a chassis whose origin is at `start`.
fn insert_wheel(
    world: &mut PhysicsWorld,
    chassis: RigidBodyHandle,
    wheel: &Wheel,
    start: Vector,
) -> RigidBodyHandle {
    let tyre = ColliderBuilder::ball(wheel.radius)
        .density(WHEEL_DENSITY)
        .friction(1.2)
        .collision_groups(groups(CAR, GROUND));
    let (body, _) = world.insert(moving_body(start + wheel.mount), tyre);

    let mut axle = RevoluteJointBuilder::new()
        .local_anchor1(wheel.mount)
        .contacts_enabled(false);
    if wheel.torque > 0.0 {
        // Torque falls linearly from stall to zero at the no-load speed: a DC motor.
        axle = axle
            .motor_model(MotorModel::ForceBased)
            .motor_velocity(-wheel.no_load_speed, wheel.torque / wheel.no_load_speed);
    }
    world.insert_impulse_joint(chassis, body, axle);

    body
}

/// A body that moves and never falls asleep (its run ends instead).
fn moving_body(at: Vector) -> RigidBodyBuilder {
    RigidBodyBuilder::dynamic().translation(at).can_sleep(false)
}

/// Members of `member` that only touch members of `other`.
fn groups(member: Group, other: Group) -> InteractionGroups {
    InteractionGroups::new(member, other, InteractionTestMode::And)
}

#[cfg(test)]
mod tests {
    use evolutionary_planning::SplitMix64;
    use evolutionary_planning::operators::{Initializer, real::Bounds};

    use super::*;
    use crate::genome::GENES;

    /// Caching scores and playing back recordings both rest on this.
    #[test]
    fn same_car_same_run() {
        let track = Track::new(7);
        let mut rng = SplitMix64::new(7);
        for _ in 0..10 {
            let genes = Bounds::uniform(GENES, 0.0, 1.0).initialize(&mut rng);

            assert_eq!(
                drive(Blueprint::new(&genes), &track),
                drive(Blueprint::new(&genes), &track)
            );
        }
    }

    /// A car without wheels stays at the start, draws nothing and gives up.
    #[test]
    fn no_wheels_no_progress() {
        let recording = drive(Blueprint::new(&[0.0; GENES]), &Track::new(1));

        assert!(recording.metrics.distance < PROGRESS);
        assert!(recording.metrics.energy <= 0.0);
        assert!(recording.duration() < 5.0);
    }

    /// The motors push forward, and no car outruns its cruising speed by much.
    #[test]
    fn a_plain_cart_drives_forward() {
        let mut genes = vec![0.5; GENES];
        genes[9] = 1.0;
        genes[10] = 0.6; // rear
        genes[14] = 1.0;
        genes[15] = 0.9; // front
        genes[19] = 0.0;
        let recording = drive(Blueprint::new(&genes), &Track::new(1));

        assert!(recording.metrics.distance > 3.0, "{:?}", recording.metrics);
        assert!(recording.metrics.distance / recording.metrics.time < 7.0);
        assert!(recording.metrics.energy > 0.0);
    }

    /// A single wheel has to drag the hull behind it, which costs speed and hurts.
    #[test]
    fn dragging_the_hull_does_not_pay() {
        let mut genes = vec![0.5; GENES];
        genes[9] = 1.0;
        genes[10] = 0.0; // the only wheel, in front
        genes[14] = 0.0;
        genes[19] = 0.0;
        let dragged = drive(Blueprint::new(&genes), &Track::new(1)).metrics;
        genes[14] = 1.0;
        genes[15] = 0.5; // a second one at the back
        let carried = drive(Blueprint::new(&genes), &Track::new(1)).metrics;

        assert!(dragged.scrape / dragged.distance > 0.3, "{dragged:?}");
        assert!(carried.scrape / carried.distance < 0.1, "{carried:?}");
        assert!(dragged.distance / dragged.time < carried.distance / carried.time);
        assert!(dragged.pain() - dragged.shake > carried.pain() - carried.shake);
    }

    /// One missed finish is enough to count as not finished.
    #[test]
    fn the_average_finishes_only_if_every_run_does() {
        let run = |distance| Metrics {
            distance,
            time: distance,
            energy: 0.0,
            shake: 0.0,
            scrape: 0.0,
        };

        assert!(Metrics::average(&[run(LENGTH); 3]).finished());
        let missed = Metrics::average(&[run(LENGTH), run(LENGTH), run(30.0)]);
        assert!(!missed.finished());
        assert!((missed.time - 50.0).abs() < 1e-3);
    }
}
