//! The obstacle course: a zigzag line that gets steeper towards the finish.

use evolutionary_planning::{SplitMix64, chance, uniform};
use rapier2d::prelude::Vector;

/// Distance from the start line (`x = 0`) to the finish line, in metres.
pub const LENGTH: f32 = 60.0;
/// The flat ground behind the start and after the finish reaches this far, in metres.
const RUN_OFF: f32 = 30.0;
/// Flat ground before the first obstacle, in metres.
const RUN_UP: f32 = 3.0;

/// One course.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// The seed it was made from; the same seed gives the same course.
    pub seed: u64,
    /// The surface from left to right, `x` strictly increasing.
    pub surface: Vec<Vector>,
}

impl Track {
    /// Lays out the course for `seed`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        let mut rng = SplitMix64::new(seed);
        let mut surface = vec![Vector::new(-RUN_OFF, 0.0), Vector::new(RUN_UP, 0.0)];
        let (mut at, mut rising) = (Vector::new(RUN_UP, 0.0), true);
        while at.x < LENGTH {
            at += zigzag(at.x / LENGTH, rising, &mut rng);
            surface.push(at);
            // Mostly zig after zag; now and then a double step.
            rising ^= chance(&mut rng, 0.85);
        }
        surface.push(at + Vector::new(RUN_OFF, 0.0));

        Self { seed, surface }
    }

    /// The height of the surface at `x`, clamped to the ends of the course.
    #[must_use]
    pub fn height(&self, x: f32) -> f32 {
        let i = self
            .surface
            .partition_point(|p| p.x < x)
            .clamp(1, self.surface.len() - 1);
        let (a, b) = (self.surface[i - 1], self.surface[i]);

        a.lerp(b, ((x - a.x) / (b.x - a.x)).clamp(0.0, 1.0)).y
    }
}

/// One leg of the course at `progress` (`0.0..=1.0`) of its length.
fn zigzag(progress: f32, rising: bool, rng: &mut SplitMix64) -> Vector {
    let length = random(rng, 0.5, 1.6);
    let steepest = 28.0 + 26.0 * progress;
    let angle = random(rng, 0.35, 1.0) * steepest.to_radians();

    Vector::new(
        length,
        length * angle.tan() * if rising { 1.0 } else { -1.0 },
    )
}

/// A uniform `f32` in `low..high`.
fn random(rng: &mut SplitMix64, low: f64, high: f64) -> f32 {
    #[expect(clippy::cast_possible_truncation, reason = "small metre values")]
    let value = uniform(rng, low, high) as f32;

    value
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Courses run left to right past the finish, and the seed decides them.
    #[test]
    fn courses_reach_the_finish() {
        for seed in 0..50 {
            let track = Track::new(seed);

            assert!(track.surface.windows(2).all(|w| w[0].x < w[1].x));
            assert!(track.surface.last().unwrap().x > LENGTH);
            assert_eq!(track, Track::new(seed));
        }
        assert_ne!(Track::new(1), Track::new(2));
    }
}
