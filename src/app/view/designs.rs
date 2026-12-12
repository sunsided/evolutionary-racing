//! The designs view: the best car of every class, by wheel count, position of the biggest
//! wheel, and hull shape.

use evolutionary_racing::genome::{Blueprint, WHEELS};
use game_toolkit::prelude::Color;
use rapier2d::prelude::Vector;

use super::{Hit, draw_background, draw_card, draw_title, race, result};
use crate::app::ink::{Align, Area, CORAL, INK, Ink, MUTED, TEAL};
use crate::app::state::{Car, State};

/// Where the biggest wheel can be.
const POSITIONS: [&str; 3] = ["rear", "middle", "front"];
/// How a hull can look.
const HULLS: [&str; 3] = ["slim", "medium", "tall"];

/// Combinations of position and hull.
const SHAPES: usize = POSITIONS.len() * HULLS.len();

/// Draws the map; every car in it can be pointed at.
pub fn draw(ink: &mut Ink<'_, '_>, state: &State, area: Area) -> Vec<Hit> {
    let (Some(designs), Some(focus)) = (&state.designs, state.focus()) else {
        race::waiting(ink, area);
        return Vec::new();
    };

    draw_background(ink, area);
    let k = ink.k;
    let layout = Layout::new(area, ink.is_narrow(area), k);
    draw_title(
        ink,
        layout.heading,
        &format!("{} different designs", designs.len()),
        if state.tracks.len() > 1 {
            "the best of its kind so far, each on its own courses, so luck helps (MAP-Elites)"
        } else {
            "the best car of its kind so far, dropped or not (MAP-Elites archive)"
        },
    );
    layout.draw_labels(ink);

    let mut hits = Vec::new();
    let best = designs.best().map(|elite| elite.genome.0.id);
    for index in 0..WHEELS * SHAPES {
        let card = layout.place(index / SHAPES, index % SHAPES).inset(3.0 * k);
        draw_card(ink, card);
        let Some(elite) = designs.get(index) else {
            let at = card.centre() - Vector::new(0.0, 8.0 * k);
            ink.text(at, Align::Centre, "none yet", 12.0, MUTED);
            continue;
        };

        let car = Car {
            genome: elite.genome.0.clone(),
            metrics: elite.genome.1,
        };
        let color = if Some(car.genome.id) == best {
            CORAL
        } else {
            TEAL
        };
        if car.genome.id == focus.genome.id {
            ink.frame(card, 2.5 * k, CORAL);
        }
        draw_design(ink, card, &car, color);
        hits.push(Hit { area: card, car });
    }

    hits
}

/// A car with its result below.
fn draw_design(ink: &mut Ink<'_, '_>, card: Area, car: &Car, color: Color) {
    let caption = card.max.y - 22.0 * ink.k;
    let picture = Area {
        min: card.min,
        max: Vector::new(card.max.x, caption),
    };
    let (fade, text) = if car.metrics.finished() {
        (0.0, INK)
    } else {
        (0.5, MUTED)
    };
    ink.thumbnail(&Blueprint::new(&car.genome.genes), picture, color, fade);
    let at = Vector::new(card.centre().x, caption);
    ink.text(at, Align::Centre, &result(car), 14.0, text);
}

/// Where everything goes: a row per wheel count on a wide canvas, a column per wheel count on a
/// narrow one.
struct Layout {
    /// The space for the title.
    heading: Area,
    /// The cards.
    table: Area,
    /// Whether the canvas is narrow.
    narrow: bool,
}

impl Layout {
    /// Divides up `area` at `k` pixels per point.
    fn new(area: Area, narrow: bool, k: f32) -> Self {
        let heading = area.inset(if narrow { 10.0 } else { 20.0 } * k);
        let labels = if narrow { [70.0, 80.0] } else { [70.0, 110.0] };
        let table = Area {
            min: heading.min + Vector::from(labels) * k,
            max: heading.max,
        };

        Self {
            heading,
            table,
            narrow,
        }
    }

    /// The card for a wheel count and a shape, both counted from `0`.
    fn place(&self, wheels: usize, shape: usize) -> Area {
        if self.narrow {
            self.table.cell((wheels, shape), (WHEELS, SHAPES))
        } else {
            self.table.cell((shape, wheels), (SHAPES, WHEELS))
        }
    }

    /// Writes the names of the classes around the table.
    fn draw_labels(&self, ink: &mut Ink<'_, '_>) {
        for wheels in 0..WHEELS {
            let plural = if wheels == 0 { "" } else { "s" };
            let name = format!("{} wheel{plural}", wheels + 1);
            let card = self.place(wheels, 0);
            if self.narrow {
                self.draw_above(ink, card, 20.0, &name, INK);
            } else {
                self.draw_beside(ink, card, -8.0, &name, INK);
            }
        }

        for shape in 0..SHAPES {
            let (position, hull) = (POSITIONS[shape / HULLS.len()], HULLS[shape % HULLS.len()]);
            let card = self.place(0, shape);
            let hull = format!("{hull} hull");
            if self.narrow {
                self.draw_beside(ink, card, -16.0, position, INK);
                self.draw_beside(ink, card, 0.0, &hull, MUTED);
                continue;
            }

            self.draw_above(ink, card, 22.0, &hull, MUTED);
            if shape % HULLS.len() == 1 {
                let name = format!("biggest wheel: {position}");
                self.draw_above(ink, card, 46.0, &name, INK);
            }
        }
    }

    /// A column label, `lift` points above the table.
    fn draw_above(&self, ink: &mut Ink<'_, '_>, card: Area, lift: f32, name: &str, color: Color) {
        let at = Vector::new(card.centre().x, self.table.min.y - lift * ink.k);
        ink.text(at, Align::Centre, name, 13.0, color);
    }

    /// A row label, `drop` points below the middle of the row.
    fn draw_beside(&self, ink: &mut Ink<'_, '_>, card: Area, drop: f32, name: &str, color: Color) {
        let k = ink.k;
        let at = Vector::new(self.table.min.x - 6.0 * k, card.centre().y + drop * k);
        let size = if self.narrow { 11.0 } else { 13.0 };
        ink.text(at, Align::Right, name, size, color);
    }
}
