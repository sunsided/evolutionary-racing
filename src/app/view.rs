//! The four views on the canvas, and what they share.

mod charts;
mod designs;
mod genetics;

use rapier2d::prelude::Vector;

use super::ink::{Align, Area, GRID, INK, Ink, MUTED, PAPER};
use super::race;
use super::state::{Car, State};

/// The layer of tooltips, above everything else.
const TOOLTIP: i16 = 10;

/// What the canvas shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Cars driving over the course.
    Race,
    /// Who descends from whom, and which genes went where.
    Genetics,
    /// The best car of every class of design.
    Designs,
    /// Compromises between the goals, and progress over time.
    Charts,
}

impl View {
    /// All views, in the order of their tabs.
    pub const ALL: [Self; 4] = [Self::Race, Self::Genetics, Self::Designs, Self::Charts];

    /// The name on the tab.
    pub fn title(self) -> &'static str {
        match self {
            Self::Race => "Race",
            Self::Genetics => "Genetics",
            Self::Designs => "Designs",
            Self::Charts => "Charts",
        }
    }
}

/// A car on the canvas that reacts to the mouse.
pub struct Hit {
    /// Where it is, in window pixels.
    pub area: Area,
    /// The car.
    pub car: Car,
}

/// Draws the current view into `area` and returns the cars one can point at, topmost first.
pub fn draw(ink: &mut Ink<'_, '_>, state: &mut State, area: Area, pointer: Vector) -> Vec<Hit> {
    match state.view {
        View::Race => race::draw(ink, state, area),
        View::Genetics => genetics::draw(ink, state, area),
        View::Designs => designs::draw(ink, state, area),
        View::Charts => charts::draw(ink, state, area, pointer),
    }
}

/// The result of a run in one line: the time, or how far it got.
pub fn result(car: &Car) -> String {
    if car.metrics.finished() {
        format!("{:.1} s", car.metrics.time)
    } else {
        format!("{:.1} m", car.metrics.distance)
    }
}

/// A box with the figures of `car` next to the pointer.
pub fn draw_tooltip(ink: &mut Ink<'_, '_>, car: &Car, pointer: Vector, canvas: Area) {
    let outcome = if car.metrics.finished() {
        "finished in"
    } else {
        "got to"
    };
    let lines = [
        format!("{outcome} {}", result(car)),
        format!(
            "{:.0} J   pain {:.1} g",
            car.metrics.energy,
            car.metrics.pain()
        ),
        format!("car {}", car.genome.id),
    ];
    draw_note(ink, &lines, pointer, canvas);
}

/// A box of text next to the pointer; the first line carries the message.
fn draw_note(ink: &mut Ink<'_, '_>, lines: &[String], pointer: Vector, canvas: Area) {
    let k = ink.k;
    let width = (lines.iter())
        .map(|line| ink.text_width(line, 14.0))
        .fold(0.0, f32::max);
    let size = Vector::new(width + 20.0 * k, count_lines(lines) * 19.0 * k + 14.0 * k);
    let at = (pointer + 16.0 * k).min(canvas.max - size);

    let layer = std::mem::replace(&mut ink.layer, TOOLTIP);
    let area = Area::at(at, size);
    ink.fill(area, PAPER);
    ink.frame(area, k, MUTED);
    for (i, line) in lines.iter().enumerate() {
        let offset = Vector::new(10.0, 7.0 + 19.0 * evolutionary_racing::count(i)) * k;
        let color = if i == 0 { INK } else { MUTED };
        ink.text(at + offset, Align::Left, line, 14.0, color);
    }
    ink.layer = layer;
}

/// The number of `lines` as a factor for heights.
fn count_lines(lines: &[String]) -> f32 {
    evolutionary_racing::count(lines.len())
}

/// The common background of the views that are not the race.
fn draw_background(ink: &mut Ink<'_, '_>, area: Area) {
    let step = 32.0 * ink.k;
    ink.squared_paper(area, area.min, step);
}

/// A heading with an explanation below, along the top of `area`.
fn draw_title(ink: &mut Ink<'_, '_>, area: Area, title: &str, subtitle: &str) {
    let width = area.size().x;
    ink.text_within(area.min, width, title, 18.0, INK);
    let below = area.min + Vector::new(0.0, 25.0 * ink.k);
    ink.text_within(below, width, subtitle, 13.0, MUTED);
}

/// A card that other things are drawn on.
fn draw_card(ink: &mut Ink<'_, '_>, area: Area) {
    ink.fill(area, PAPER);
    ink.frame(area, ink.k, GRID);
}
