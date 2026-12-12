//! Evolves without a window and prints one line per generation:
//! `cargo run --release --example evolve -- [generations] [seed] [distance]`.

use std::sync::Arc;
use std::time::Instant;

use evolutionary_racing::evolution::{Evolution, Goal, Settings};
use evolutionary_racing::track::Track;

/// Runs the experiment described by the command line.
fn main() {
    let mut args = std::env::args().skip(1);
    let generations = args.next().and_then(|a| a.parse().ok()).unwrap_or(30);
    let seed = args.next().and_then(|a| a.parse().ok()).unwrap_or(102);
    let goal = args.next().map_or(Goal::TradeOffs, |_| Goal::Distance);
    let settings = Settings {
        goal,
        ..Settings::default()
    };

    let start = Instant::now();
    let mut evolution = Evolution::new(settings, Arc::new(Track::new(seed)), seed);
    for _ in 0..generations {
        let (generation, _) = evolution.advance();
        let best = generation.champion();
        let finishers = (generation.contenders.iter())
            .filter(|c| c.metrics.finished())
            .count();
        println!(
            "gen {:3}  best {:5.1} m {:5.1} s {:6.0} J pain {:4.1} g  finishers {finishers:2}  \
             coverage {:.3}  designs {:2}  {:5.1} s elapsed",
            generation.number,
            best.metrics.distance,
            best.metrics.time,
            best.metrics.energy,
            best.metrics.pain(),
            generation.coverage,
            evolution.designs().len(),
            start.elapsed().as_secs_f32(),
        );
    }
}
