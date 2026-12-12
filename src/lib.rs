//! Evolves little cars that drive over a zigzag obstacle course.
//!
//! This library is the headless half: it knows nothing about windows or drawing. The binary
//! shows what it produces.
//!
//! ```mermaid
//! graph LR
//!     genome[genome: 24 numbers] --> blueprint[blueprint: hull, wheels, motors]
//!     blueprint --> sim[sim: one rapier world per car]
//!     tracks[tracks: a few per generation] --> sim
//!     sim --> metrics[distance, time, energy, pain]
//!     metrics --> evolution[evolution: NSGA-II round]
//!     evolution --> genome
//!     lab[lab: worker thread] --> evolution
//! ```

pub mod evolution;
pub mod genome;
pub mod lab;
pub mod sim;
pub mod track;

/// A small count as `f32`, for layout, averages and interpolation.
#[must_use]
pub fn count(n: usize) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "counts of cars, genes, frames and generations are far below 2^24"
    )]
    let n = n as f32;

    n
}
