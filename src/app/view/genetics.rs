//! The genetics view: two generations with the lines of descent between them, the genes of
//! the focused car next to those of its parents, and the gene pool.

use std::collections::BTreeMap;

use evolutionary_racing::count;
use evolutionary_racing::evolution::{Contender, Generation};
use evolutionary_racing::genome::{Blueprint, CarId, GENES, Genome, sections};
use game_toolkit::prelude::Color;
use rapier2d::prelude::Vector;

use super::{Hit, draw_background, draw_card, draw_title, race, result};
use crate::app::ink::{Align, Area, CORAL, GRID, INK, Ink, MUTED, PAPER, TEAL, VIOLET};
use crate::app::state::{Car, State};

/// Cars per row of the family picture.
const COLUMNS: usize = 20;
/// The same on a narrow canvas.
const NARROW_COLUMNS: usize = 10;
/// Rows of parents and of children, at most.
const ROWS: usize = 4;
/// Height of a heading with its subtitle, in points.
const HEADING: f32 = 50.0;

/// Draws the view; every car in it can be pointed at.
pub fn draw(ink: &mut Ink<'_, '_>, state: &State, area: Area) -> Vec<Hit> {
    let (Some((before, generation)), Some(focus)) = (state.shown_pair(), state.focus()) else {
        race::waiting(ink, area);
        return Vec::new();
    };

    draw_background(ink, area);
    let narrow = ink.is_narrow(area);
    let margin = if narrow { 10.0 } else { 20.0 };
    let share = if narrow { 0.58 } else { 0.66 };
    let (family, genes) = area.inset(margin * ink.k).split_rows(share);
    let hits = draw_family(ink, before, generation, &focus.genome, family);
    let (inheritance, pool) = if narrow {
        genes.split_rows(0.55)
    } else {
        genes.split_columns(0.6)
    };
    draw_inheritance(ink, state, &focus, inheritance);
    draw_gene_pool(ink, generation, &focus.genome, pool);

    hits
}

/// Last generation's survivors above, their children below, and lines from parent to child.
fn draw_family(
    ink: &mut Ink<'_, '_>,
    before: Option<&Generation>,
    generation: &Generation,
    focus: &Genome,
    area: Area,
) -> Vec<Hit> {
    let (parents, children): (Vec<_>, Vec<_>) =
        generation.contenders.iter().partition(|c| c.veteran);
    let k = ink.k;
    let columns = if ink.is_narrow(area) {
        NARROW_COLUMNS
    } else {
        COLUMNS
    };
    let number = generation.number;
    let kept = "boxed cars stay for the next generation, faded ones are dropped";
    if parents.is_empty() {
        let title = format!("generation {number}: the founders, drawn at random");
        draw_title(ink, area, &title, kept);
        let below = Area {
            min: area.min + Vector::new(0.0, HEADING * k),
            ..area
        };

        return Roster::new(&children, below, columns).draw(ink, focus);
    }

    let (upper, lower) = area.split_rows(0.47);
    let last = before.map_or(number - 1, |g| g.number);
    let title = format!("survivors of generation {last}, best first");
    draw_title(
        ink,
        upper,
        &title,
        "lines lead to their children; red is the family of the selected car",
    );
    draw_title(
        ink,
        Area {
            min: lower.min + Vector::new(0.0, 34.0 * k),
            ..lower
        },
        &format!(
            "generation {number}: {} children compete with them",
            children.len()
        ),
        kept,
    );
    let top = Roster::new(
        &parents,
        Area {
            min: upper.min + Vector::new(0.0, HEADING * k),
            ..upper
        },
        columns,
    );
    let bottom = Roster::new(
        &children,
        Area {
            min: lower.min + Vector::new(0.0, (34.0 + HEADING) * k),
            max: lower.max - Vector::new(0.0, 14.0 * k),
        },
        columns,
    );
    draw_descent(ink, &top, &bottom, focus);

    let mut hits = top.draw(ink, focus);
    hits.extend(bottom.draw(ink, focus));

    hits
}

/// Cars in rows.
struct Roster<'a> {
    /// The cars and their places.
    places: Vec<(&'a Contender, Area)>,
}

impl<'a> Roster<'a> {
    /// Distributes `cars` over `area`, row by row, with at least `columns` in each.
    fn new(cars: &[&'a Contender], area: Area, columns: usize) -> Self {
        let columns = columns.max(cars.len().div_ceil(ROWS));
        let table = (columns, cars.len().div_ceil(columns).max(1));
        let places = (cars.iter().enumerate())
            .map(|(i, &car)| (car, area.cell((i % columns, i / columns), table)))
            .collect();

        Self { places }
    }

    /// Draws everybody: the focused family in red, dropped cars faded, kept ones in a box.
    fn draw(&self, ink: &mut Ink<'_, '_>, focus: &Genome) -> Vec<Hit> {
        for (car, area) in &self.places {
            Self::draw_car(ink, car, *area, focus);
        }

        (self.places.iter())
            .map(|&(car, area)| Hit {
                area,
                car: car.into(),
            })
            .collect()
    }

    /// One car with its result.
    fn draw_car(ink: &mut Ink<'_, '_>, car: &Contender, area: Area, focus: &Genome) {
        let k = ink.k;
        let inner = area.inset(2.0 * k);
        let selected = car.genome.id == focus.id;
        if car.survived {
            ink.fill(inner, PAPER);
            let (width, color) = if selected { (2.5, CORAL) } else { (1.0, MUTED) };
            ink.frame(inner, width * k, color);
        } else if selected {
            ink.frame(inner, 2.5 * k, CORAL);
        }

        let color = if is_family(&car.genome, focus) {
            CORAL
        } else {
            TEAL
        };
        let fade = if car.survived { 0.0 } else { 0.65 };
        let (picture, caption) = inner.split_rows(0.74);
        ink.thumbnail(&Blueprint::new(&car.genome.genes), picture, color, fade);
        // Where a caption does not fit, the tooltip has the number.
        let width = area.size().x / k;
        if width > 30.0 {
            let at = Vector::new(caption.centre().x, caption.min.y - 2.0 * k);
            ink.text(
                at,
                Align::Centre,
                &result(&Car::from(car)),
                (width / 4.5).clamp(8.0, 11.0),
                MUTED,
            );
        }
    }
}

/// Whether `car` is `focus`, its parent or its child.
fn is_family(car: &Genome, focus: &Genome) -> bool {
    car.id == focus.id || focus.parents.contains(&car.id) || car.parents.contains(&focus.id)
}

/// A line from every parent to every child of it, the focused family on top.
fn draw_descent(
    ink: &mut Ink<'_, '_>,
    parents: &Roster<'_>,
    children: &Roster<'_>,
    focus: &Genome,
) {
    let k = ink.k;
    let feet: BTreeMap<CarId, Vector> = (parents.places.iter())
        .map(|(car, area)| {
            let foot = Vector::new(area.centre().x, area.max.y - 2.0 * k);

            (car.genome.id, foot)
        })
        .collect();
    let mut lines = Vec::new();
    for (child, area) in &children.places {
        let head = Vector::new(area.centre().x, area.min.y + 2.0 * k);
        for parent in &child.genome.parents {
            if let Some(&foot) = feet.get(parent) {
                let family = child.genome.id == focus.id || *parent == focus.id;
                lines.push((family, foot, head));
            }
        }
    }

    lines.sort_by_key(|(family, ..)| *family);
    for (family, foot, head) in lines {
        if family {
            ink.line(foot, head, 1.8 * k, CORAL);
        } else {
            ink.line(foot, head, k, MUTED.with_alpha(0.28));
        }
    }
}

/// The genes of `car` below those of its parents, coloured by origin.
fn draw_inheritance(ink: &mut Ink<'_, '_>, state: &State, car: &Car, area: Area) {
    let k = ink.k;
    let title = format!("genes of car {}", car.genome.id);
    let parents: Vec<Option<Car>> = (car.genome.parents.iter())
        .map(|&id| state.find(id))
        .collect();
    let story = match car.genome.parents.as_slice() {
        [] => "a founder: all genes drawn at random",
        [_] => "a copy of one parent with mutations",
        _ => "every gene comes from one parent or the other, or has mutated",
    };
    draw_title(ink, area, &title, story);

    let body = Area {
        min: area.min + Vector::new(70.0, HEADING + 18.0) * k,
        max: area.max - Vector::new(24.0 * k, 22.0 * k),
    };
    let rows = car.genome.parents.len() + 1;
    for (i, (id, parent)) in car.genome.parents.iter().zip(&parents).enumerate() {
        let row = body.cell((0, i), (1, rows));
        label_row(ink, row, &format!("car {id}"));
        if let Some(parent) = parent {
            draw_genes(ink, row, &parent.genome.genes, |_| [TEAL, VIOLET][i.min(1)]);
        }
    }

    let row = body.cell((0, rows - 1), (1, rows));
    label_row(ink, row, &format!("car {}", car.genome.id));
    draw_genes(ink, row, &car.genome.genes, |gene| {
        origin_color(car, &parents, gene)
    });
    draw_sections(ink, body);
    draw_origin_legend(ink, body, car.genome.parents.len());
}

/// The colour for where gene number `gene` of `car` comes from.
fn origin_color(car: &Car, parents: &[Option<Car>], gene: usize) -> Color {
    let same = |parent: usize| {
        #[expect(clippy::float_cmp, reason = "inherited genes are copied bit for bit")]
        let same = matches!(parents.get(parent), Some(Some(p))
            if p.genome.genes[gene] == car.genome.genes[gene]);

        same
    };

    match (same(0), same(1)) {
        _ if parents.iter().any(Option::is_none) || parents.is_empty() => MUTED,
        (true, true) => MUTED,
        (true, false) => TEAL,
        (false, true) => VIOLET,
        (false, false) => CORAL,
    }
}

/// Writes the name of a row to its left.
fn label_row(ink: &mut Ink<'_, '_>, row: Area, name: &str) {
    let at = Vector::new(row.min.x - 8.0 * ink.k, row.centre().y - 8.0 * ink.k);
    ink.text(at, Align::Right, name, 12.0, INK);
}

/// One bar per gene, as high as its value.
fn draw_genes(ink: &mut Ink<'_, '_>, row: Area, genes: &[f64], color: impl Fn(usize) -> Color) {
    let k = ink.k;
    for (i, &gene) in genes.iter().enumerate() {
        let slot = row.cell((i, 0), (GENES, 1)).inset(2.0 * k);
        ink.fill(slot, GRID);
        let bar = slot.split_rows(1.0 - to_share(gene)).1;
        ink.fill(bar, color(i));
    }
}

/// A gene as a share for layout.
fn to_share(gene: f64) -> f32 {
    #[expect(clippy::cast_possible_truncation, reason = "a gene in 0..=1 fits f32")]
    let share = gene as f32;

    share
}

/// The names of the genome's parts above their genes.
fn draw_sections(ink: &mut Ink<'_, '_>, body: Area) {
    let k = ink.k;
    let y = body.min.y - 18.0 * k;
    let size = (body.size().x / k / 45.0).clamp(7.0, 11.0);
    for (name, genes) in sections() {
        let first = body.cell((genes.start, 0), (GENES, 1)).min.x + 2.0 * k;
        let end = body.cell((genes.end - 1, 0), (GENES, 1)).max.x - 2.0 * k;
        let middle = f32::midpoint(first, end);
        ink.text(Vector::new(middle, y), Align::Centre, &name, size, MUTED);
        let line = y + 16.0 * k;
        ink.line(Vector::new(first, line), Vector::new(end, line), k, MUTED);
    }
}

/// What the colours of the bars mean, for a car with this many `parents`.
fn draw_origin_legend(ink: &mut Ink<'_, '_>, body: Area, parents: usize) {
    let k = ink.k;
    let entries: &[(Color, &str)] = match parents {
        0 => &[],
        1 => &[(TEAL, "inherited"), (CORAL, "mutated")],
        _ => &[
            (TEAL, "first parent"),
            (VIOLET, "second parent"),
            (MUTED, "same in both"),
            (CORAL, "mutated"),
        ],
    };
    // Smaller if the entries would not fit next to each other.
    let names: f32 = (entries.iter())
        .map(|(_, name)| ink.text_width(name, 12.0) + 33.0 * k)
        .sum();
    let shrink = (body.size().x / names.max(1.0)).min(1.0);
    let (k, size) = (k * shrink, 12.0 * shrink);
    let mut at = Vector::new(body.min.x, body.max.y + 6.0 * k);
    for (color, name) in entries {
        let key = Area::at(at + Vector::new(0.0, 3.0 * k), Vector::splat(10.0 * k));
        ink.fill(key, *color);
        at.x += 15.0 * k;
        ink.text(at, Align::Left, name, size, MUTED);
        at.x += ink.text_width(name, size) + 18.0 * k;
    }
}

/// The genes of all survivors as a table of shades: a column of one shade is a settled gene.
fn draw_gene_pool(ink: &mut Ink<'_, '_>, generation: &Generation, focus: &Genome, area: Area) {
    let k = ink.k;
    let title = format!("gene pool after generation {}", generation.number);
    draw_title(
        ink,
        area,
        &title,
        "a row per survivor; dark is a high value, an even column is settled",
    );

    let body = Area {
        min: area.min + Vector::new(0.0, HEADING + 18.0) * k,
        max: area.max - Vector::new(0.0, 22.0 * k),
    };
    draw_card(ink, body);
    let survivors: Vec<&Contender> = (generation.contenders.iter())
        .filter(|c| c.survived)
        .collect();
    for (row, car) in survivors.iter().enumerate() {
        let strip = body.cell((0, row), (1, survivors.len()));
        for (i, &gene) in car.genome.genes.iter().enumerate() {
            ink.fill(
                strip.cell((i, 0), (GENES, 1)),
                PAPER.lerp(INK, 0.08 + 0.85 * to_share(gene)),
            );
        }

        if car.genome.id == focus.id {
            let marker = Vector::new(strip.min.x - 7.0 * k, strip.centre().y);
            ink.disc(marker, 3.5 * k, CORAL);
        }
    }
    draw_sections(ink, body);
    let caption = Vector::new(body.min.x, body.max.y + 6.0 * k);
    let spread = format!("average spread {:.2}", average_spread(&survivors));
    ink.text(caption, Align::Left, &spread, 12.0, MUTED);
}

/// The standard deviation of a gene among `cars`, averaged over all genes: about 0.29 for
/// random genomes, 0 for clones.
fn average_spread(cars: &[&Contender]) -> f32 {
    let n = count(cars.len().max(1));
    let deviation = |gene: usize| {
        let values = || cars.iter().map(|c| to_share(c.genome.genes[gene]));
        let mean = values().sum::<f32>() / n;

        (values().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt()
    };

    (0..GENES).map(deviation).sum::<f32>() / count(GENES)
}
