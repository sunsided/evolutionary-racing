//! The charts view: the compromises between time, energy and pain in one generation, and the
//! champion's exam, distance and time over all generations.

use evolutionary_racing::count;
use evolutionary_racing::evolution::{Contender, EXAM, Generation, Goal};
use evolutionary_racing::sim::Metrics;
use evolutionary_racing::track::LENGTH;
use rapier2d::prelude::Vector;

use super::{Hit, draw_background, draw_card, draw_note, draw_title, race};
use crate::app::ink::{Align, Area, CORAL, GRID, Ink, MUTED, PAPER, TEAL};
use crate::app::state::{Progress, State};

/// Draws the five charts; the dots of the upper two can be pointed at.
pub fn draw(ink: &mut Ink<'_, '_>, state: &State, area: Area, pointer: Vector) -> Vec<Hit> {
    let (Some((_, generation)), Some(focus)) = (state.shown_pair(), state.focus()) else {
        race::waiting(ink, area);
        return Vec::new();
    };

    draw_background(ink, area);
    let area = area.inset(12.0 * ink.k);
    let margin = if ink.is_narrow(area) { 3.0 } else { 8.0 } * ink.k;
    let narrow = ink.is_narrow(area);
    // Two charts above three, or all five in a column.
    let panel = |row: usize, column: usize| {
        let place = if narrow {
            area.cell((0, row * 2 + column), (1, 5))
        } else {
            area.cell((0, row), (1, 2)).cell((column, 0), (2 + row, 1))
        };

        place.inset(margin)
    };
    let compromises = match state.settings.goal {
        Goal::TradeOffs => ", large dots are the best compromises",
        Goal::Distance => "",
    };
    let subtitle = format!(
        "finishers of generation {}; lower left is better{compromises}",
        generation.number
    );
    let mut scatter = |place, title, quantity| {
        let heading = Heading {
            title,
            subtitle: &subtitle,
        };

        draw_scatter(ink, place, &heading, generation, quantity, focus.genome.id)
    };
    let mut hits = scatter(panel(0, 0), "time against energy", ("J", energy as _));
    hits.extend(scatter(panel(0, 1), "time against pain", ("g", pain as _)));

    let exam = Trend {
        title: "unseen courses finished",
        unit: "",
        range: Some((0.0, count(EXAM))),
        values: |p| p.passed.map(count),
    };
    let distance = Trend {
        title: "champion's distance",
        unit: "m",
        range: Some((0.0, LENGTH)),
        values: |p| p.distance,
    };
    let time = Trend {
        title: "champion's time to the finish",
        unit: "s",
        range: None,
        values: |p| p.time,
    };
    for (column, trend) in [exam, distance, time].iter().enumerate() {
        draw_line(ink, panel(1, column), trend, &state.progress, pointer);
    }

    hits
}

/// A quantity over the generations.
struct Trend {
    /// What it is.
    title: &'static str,
    /// Its unit.
    unit: &'static str,
    /// What the axis covers; `None` fits it to the values.
    range: Option<(f32, f32)>,
    /// Its value in a generation, if it has one there.
    values: fn(&Progress) -> Option<f32>,
}

/// What a scatter plot shows upwards: the unit, and how to read the value off a run.
type Quantity = (&'static str, fn(&Metrics) -> f32);

/// The energy of a run.
fn energy(metrics: &Metrics) -> f32 {
    metrics.energy
}

/// What a run did to the driver.
fn pain(metrics: &Metrics) -> f32 {
    metrics.pain()
}

/// The text above a chart.
struct Heading<'a> {
    /// What it shows.
    title: &'a str,
    /// How to read it.
    subtitle: &'a str,
}

/// A coordinate system.
struct Plot {
    /// The space between the axes, in pixels.
    body: Area,
    /// The values at the left and right end.
    x: (f32, f32),
    /// The values at the bottom and the top.
    y: (f32, f32),
}

impl Plot {
    /// Draws card, heading and axes; the ranges are widened to round numbers.
    fn draw(
        ink: &mut Ink<'_, '_>,
        area: Area,
        heading: &Heading<'_>,
        (x, x_unit): ((f32, f32), &str),
        (y, y_unit): ((f32, f32), &str),
    ) -> Self {
        let k = ink.k;
        draw_card(ink, area);
        draw_title(ink, area.inset(14.0 * k), heading.title, heading.subtitle);
        let body = Area {
            min: area.min + Vector::new(64.0, 68.0) * k,
            max: area.max - Vector::new(24.0, 36.0) * k,
        };
        // Flat charts, as on a phone held sideways, have no room for four labels.
        let rows = (body.size().y / (22.0 * k)).clamp(1.0, 4.0);
        let (x_step, y_step) = (round_step(x, 4.0), round_step(y, rows));
        let plot = Self {
            body,
            x: widen(x, x_step),
            y: widen(y, y_step),
        };

        for value in ticks(plot.y, y_step) {
            let left = plot.place(plot.x.0, value);
            ink.line(left, Vector::new(plot.body.max.x, left.y), k, GRID);
            let at = left - Vector::new(8.0, 8.0) * k;
            ink.text(
                at,
                Align::Right,
                format!("{value} {y_unit}").trim(),
                12.0,
                MUTED,
            );
        }
        for value in ticks(plot.x, x_step) {
            let at = plot.place(value, plot.y.0) + Vector::new(0.0, 8.0 * k);
            ink.text(
                at,
                Align::Centre,
                format!("{value} {x_unit}").trim(),
                12.0,
                MUTED,
            );
        }

        plot
    }

    /// The pixel for a pair of values.
    fn place(&self, x: f32, y: f32) -> Vector {
        let share = Vector::new(
            (x - self.x.0) / (self.x.1 - self.x.0),
            1.0 - (y - self.y.0) / (self.y.1 - self.y.0),
        );

        self.body.min + self.body.size() * share
    }
}

/// A step of 1, 2 or 5 times a power of ten that divides a range into about `parts`.
fn round_step((low, high): (f32, f32), parts: f32) -> f32 {
    let rough = ((high - low) / parts).max(0.1);
    let power = 10.0_f32.powf(rough.log10().floor());

    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|factor| factor * power)
        .find(|step| *step >= rough * 0.999)
        .unwrap_or(10.0 * power)
}

/// The range from multiple to multiple of `step` around `low..high`, never empty.
fn widen((low, high): (f32, f32), step: f32) -> (f32, f32) {
    let low = (low / step).floor() * step;

    (low, ((high / step).ceil() * step).max(low + step))
}

/// The multiples of `step` in a range made by [`widen`].
fn ticks((low, high): (f32, f32), step: f32) -> impl Iterator<Item = f32> {
    std::iter::successors(Some(0_usize), |i| Some(i + 1))
        // Rounded, so that a tick prints as 0.3 and not as 0.30000001.
        .map(move |i| ((low + count(i) * step) * 100.0).round() / 100.0)
        .take_while(move |value| *value <= high + step * 0.01)
}

/// The smallest range that holds all `values`.
fn range(values: impl Iterator<Item = f32>) -> (f32, f32) {
    values.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), v| {
        (low.min(v), high.max(v))
    })
}

/// A dot per finisher: its time to the right, `value` in `unit` upwards.
fn draw_scatter(
    ink: &mut Ink<'_, '_>,
    area: Area,
    heading: &Heading<'_>,
    generation: &Generation,
    (unit, value): Quantity,
    focus: u32,
) -> Vec<Hit> {
    let mut cars: Vec<&Contender> = (generation.contenders.iter())
        .filter(|c| c.metrics.finished())
        .collect();
    if cars.is_empty() {
        draw_card(ink, area);
        draw_title(
            ink,
            area.inset(14.0 * ink.k),
            heading.title,
            heading.subtitle,
        );
        let text = "nobody has finished yet; until then only distance counts";
        let line = Area {
            min: Vector::new(area.min.x + 14.0 * ink.k, area.centre().y),
            max: area.max - 14.0 * ink.k,
        };
        ink.text_within(line.min, line.size().x, text, 14.0, MUTED);
        return Vec::new();
    }

    // Drawn from the least to the most interesting.
    cars.sort_by_key(|c| (c.genome.id == focus, c.front == 0));
    let x = range(cars.iter().map(|c| c.metrics.time));
    let y = range(cars.iter().map(|c| value(&c.metrics)));
    let plot = Plot::draw(ink, area, heading, (x, "s"), (y, unit));
    let k = ink.k;
    let mut hits: Vec<Hit> = Vec::new();
    for car in cars {
        let at = plot.place(car.metrics.time, value(&car.metrics));
        let color = if car.genome.id == focus { CORAL } else { TEAL };
        if car.front == 0 {
            ink.disc(at, 7.0 * k, PAPER);
            ink.disc(at, 5.5 * k, color);
        } else {
            ink.disc(
                at,
                3.0 * k,
                color.lerp(PAPER, if car.genome.id == focus { 0.0 } else { 0.4 }),
            );
        }
        hits.push(Hit {
            area: Area::at(at - 12.0 * k, Vector::splat(24.0 * k)),
            car: car.into(),
        });
    }
    hits.reverse();

    hits
}

/// A line over all generations, with a crosshair under the pointer. Generations without a
/// value leave a gap.
fn draw_line(
    ink: &mut Ink<'_, '_>,
    area: Area,
    &Trend {
        title,
        unit,
        range: fixed,
        values,
    }: &Trend,
    progress: &[Progress],
    pointer: Vector,
) {
    let points: Vec<(f32, f32)> = (progress.iter())
        .filter_map(|p| Some((count(p.number), values(p)?)))
        .collect();
    let heading = Heading {
        title,
        subtitle: "by generation",
    };
    if points.is_empty() {
        draw_card(ink, area);
        draw_title(
            ink,
            area.inset(14.0 * ink.k),
            heading.title,
            heading.subtitle,
        );
        ink.text(
            area.centre(),
            Align::Centre,
            "nobody has finished yet",
            14.0,
            MUTED,
        );
        return;
    }

    let generations = range(progress.iter().map(|p| count(p.number)));
    let span = fixed.unwrap_or_else(|| range(points.iter().map(|p| p.1)));
    let plot = Plot::draw(ink, area, &heading, (generations, ""), (span, unit));
    let k = ink.k;
    let line: Vec<Vector> = thin_out(&points)
        .into_iter()
        .map(|(x, y)| plot.place(x, y))
        .collect();
    ink.polyline(&line, 2.0 * k, CORAL);
    if let Some(end) = line.last() {
        ink.disc(*end, 4.5 * k, CORAL);
    }

    draw_crosshair(ink, &plot, &points, unit, (pointer, area));
}

/// At most about a thousand of `points`, evenly spread, so that long experiments stay cheap
/// to draw. The last one is always among them.
fn thin_out(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let step = points.len().div_ceil(1_000);
    let mut thin: Vec<(f32, f32)> = points.iter().rev().step_by(step).copied().collect();
    thin.reverse();

    thin
}

/// Marks the point nearest to the pointer and names its values.
fn draw_crosshair(
    ink: &mut Ink<'_, '_>,
    plot: &Plot,
    points: &[(f32, f32)],
    unit: &str,
    (pointer, card): (Vector, Area),
) {
    let distance = |p: &(f32, f32)| (plot.place(p.0, p.1).x - pointer.x).abs();
    let nearest = (points.iter()).min_by(|a, b| distance(a).total_cmp(&distance(b)));
    let Some(&(x, y)) = nearest.filter(|_| plot.body.contains(pointer)) else {
        return;
    };

    let k = ink.k;
    let at = plot.place(x, y);
    let (top, bottom) = (plot.body.min.y, plot.body.max.y);
    ink.line(Vector::new(at.x, top), Vector::new(at.x, bottom), k, MUTED);
    ink.disc(at, 6.5 * k, PAPER);
    ink.disc(at, 5.0 * k, CORAL);
    let lines = [
        format!("{y:.1} {unit}").trim().to_owned(),
        format!("generation {x}"),
    ];
    draw_note(ink, &lines, pointer, card);
}
