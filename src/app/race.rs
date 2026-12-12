//! The race view: plays back recorded runs side by side.

use std::sync::Arc;

use evolutionary_racing::count;
use evolutionary_racing::genome::CarId;
use evolutionary_racing::sim::{Placement, Recording};
use evolutionary_racing::track::{LENGTH, Track};
use rapier2d::prelude::Vector;

use super::ink::{Align, Area, CORAL, Camera, GRID, INK, Ink, MUTED, PAPER, TEAL};
use super::state::{Lineup, State};
use super::view::Hit;

/// Most metres of course visible across the canvas.
const MOST_VISIBLE: f32 = 13.0;
/// Least metres of course visible across the canvas.
const LEAST_VISIBLE: f32 = 6.0;
/// Between those, a metre is this many points wide.
const METRE: f32 = 85.0;
/// The replay goes on for this many seconds after the first car finished.
const CELEBRATION: f32 = 4.0;
/// Height of the strip with the whole course, in points.
const STRIP: f32 = 96.0;
/// Layer of the strip and other things above the cars.
const OVERLAY: i16 = 2;

/// A car on the starting grid.
#[derive(Debug, Clone)]
pub struct Entry {
    /// Whose run it is.
    pub id: CarId,
    /// Shown above the car, if it needs telling apart.
    pub label: Option<String>,
    /// Its run.
    pub recording: Arc<Recording>,
}

/// A replay of several runs at once.
pub struct Race {
    /// The course; `None` before the first race.
    track: Option<Arc<Track>>,
    /// Everybody on the course.
    entries: Vec<Entry>,
    /// Seconds since the start.
    time: f32,
    /// Seconds of race per second.
    pub speed: f32,
    /// Whether time stands still.
    pub paused: bool,
    /// What the camera looks at, following its subject with a delay; `None` until it has one.
    target: Option<Vector>,
}

impl Default for Race {
    fn default() -> Self {
        Self {
            track: None,
            entries: Vec::new(),
            time: 0.0,
            speed: 1.5,
            paused: false,
            target: None,
        }
    }
}

impl Race {
    /// The course of the race, if there has been one.
    pub fn track(&self) -> Option<&Arc<Track>> {
        self.track.as_ref()
    }

    /// Puts `entries`, which drove on `track`, on its start line.
    pub fn start(&mut self, track: Arc<Track>, entries: Vec<Entry>) {
        self.track = Some(track);
        self.entries = entries;
        self.restart();
    }

    /// Takes everybody off the course.
    pub fn clear(&mut self) {
        self.track = None;
        self.entries.clear();
        self.restart();
    }

    /// Runs the same race again.
    pub fn restart(&mut self) {
        self.time = 0.0;
        self.target = None;
    }

    /// Lets `dt` seconds pass, unless paused.
    pub fn advance(&mut self, dt: f32) {
        if !self.paused {
            self.time += dt * self.speed;
        }

        if let Some(subject) = self.leader().map(|(_, at)| at) {
            let target = self.target.get_or_insert(subject);
            *target = target.lerp(subject, 1.0 - (-6.0 * dt * self.speed.max(1.0)).exp());
        }
    }

    /// Whether there is nothing left to see.
    pub fn is_over(&self) -> bool {
        self.time > self.end()
    }

    /// Whether the race is in its last seconds, with the winner across the line or nobody left
    /// to expect there.
    pub fn is_decided(&self) -> bool {
        self.time > self.end() - CELEBRATION
    }

    /// The time when there is nothing left to see.
    fn end(&self) -> f32 {
        let runs = || self.entries.iter().map(|e| &e.recording);
        let first_finish = runs()
            .filter(|run| run.metrics.finished())
            .map(|run| run.duration() + CELEBRATION)
            .fold(f32::INFINITY, f32::min);
        let last_stop = runs().map(|run| run.duration() + 1.0).fold(0.0, f32::max);

        first_finish.min(last_stop)
    }

    /// The car in front right now, and where it is.
    fn leader(&self) -> Option<(usize, Vector)> {
        self.entries
            .iter()
            .map(|e| e.recording.at(self.time)[0].at)
            .enumerate()
            .max_by(|(_, a), (_, b)| a.x.total_cmp(&b.x))
    }
}

/// Draws the replay and returns nothing to click on but the cars.
pub fn draw(ink: &mut Ink<'_, '_>, state: &State, area: Area) -> Vec<Hit> {
    let (Some(track), Some((leader, start))) = (state.race.track(), state.race.leader()) else {
        waiting(ink, area);
        return Vec::new();
    };

    let race = &state.race;
    let camera = camera(race.target.unwrap_or(start), track, area, ink.k);
    ink.squared_paper(area, camera.show(Vector::ZERO), camera.scale * 0.5);
    draw_ground(ink, track, &camera, area);

    let placements: Vec<Vec<Placement>> = (race.entries.iter())
        .map(|entry| entry.recording.at(race.time))
        .collect();
    let star = star(state, leader);
    let hits = draw_cars(ink, state, &placements, star, &camera, area);
    draw_strip(ink, track, &placements, star, area);
    draw_heading(ink, state, &placements, star, area);

    hits
}

/// The message before the first generation has driven.
pub fn waiting(ink: &mut Ink<'_, '_>, area: Area) {
    let text = "the founders are out on their first run ...";
    let size = if ink.is_narrow(area) { 13.0 } else { 18.0 };
    ink.text(area.centre(), Align::Centre, text, size, MUTED);
}

/// The car that gets the colour: the one the user picked if it races, or else the leader.
fn star(state: &State, leader: usize) -> usize {
    let picked = state.focus().filter(|_| state.is_pinned());

    picked
        .and_then(|car| (state.race.entries.iter()).position(|entry| entry.id == car.genome.id))
        .unwrap_or(leader)
}

/// A camera that keeps `target` left of the middle, with the course in the lower half.
fn camera(target: Vector, track: &Track, area: Area, k: f32) -> Camera {
    let size = area.size();
    // The average height around the car, so that the view does not jump with every bump.
    let height = (0..9)
        .map(|i| track.height(target.x - 4.0 + count(i)))
        .sum::<f32>()
        / 9.0;

    Camera {
        target: Vector::new(target.x, height),
        middle: area.min + size * Vector::new(0.45, 0.55),
        scale: size.x / (size.x / (METRE * k)).clamp(LEAST_VISIBLE, MOST_VISIBLE),
    }
}

/// The ground with its distance marks and the finish line.
fn draw_ground(ink: &mut Ink<'_, '_>, track: &Track, camera: &Camera, area: Area) {
    let surface: Vec<Vector> = track.surface.iter().map(|&p| camera.show(p)).collect();
    for leg in surface.windows(2) {
        let visible = leg[1].x > area.min.x && leg[0].x < area.max.x;
        if visible {
            let floor = |p: Vector| Vector::new(p.x, area.max.y);
            ink.polygon(&[leg[0], leg[1], floor(leg[1]), floor(leg[0])], GRID);
            ink.polyline(leg, 3.0 * ink.k, INK);
        }
    }

    for mark in (0..=12).map(|i| count(i) * 5.0) {
        let at = camera.show(Vector::new(mark, track.height(mark)));
        if at.x > area.min.x && at.x < area.max.x {
            let below = at + Vector::new(0.0, 10.0 * ink.k);
            ink.text(below, Align::Centre, &format!("{mark} m"), 12.0, MUTED);
        }
    }
    draw_flag(ink, camera, Vector::new(LENGTH, track.height(LENGTH)));
}

/// A chequered flag planted at `foot`.
fn draw_flag(ink: &mut Ink<'_, '_>, camera: &Camera, foot: Vector) {
    let top = foot + Vector::new(0.0, 2.6);
    ink.line(camera.show(foot), camera.show(top), 3.0 * ink.k, INK);
    for i in 0..12 {
        let (column, row) = (i % 4, i / 4);
        let corner = camera.show(top + Vector::new(count(column), -count(row)) * 0.25);
        let color = if (column + row) % 2 == 0 { INK } else { PAPER };
        let size = Vector::splat(camera.scale * 0.25);
        ink.fill(Area::at(corner, size), color);
    }
}

/// All cars, the star on top, with their labels.
fn draw_cars(
    ink: &mut Ink<'_, '_>,
    state: &State,
    placements: &[Vec<Placement>],
    star: usize,
    camera: &Camera,
    area: Area,
) -> Vec<Hit> {
    let others = (0..placements.len()).filter(|&i| i != star);
    let fade = if state.lineup == Lineup::Contenders {
        0.5
    } else {
        0.0
    };
    let mut hits = Vec::new();
    for i in others.chain([star]) {
        let entry = &state.race.entries[i];
        let at = camera.show(placements[i][0].at);
        let reach = Vector::splat(camera.scale);
        let on_screen = at.x > area.min.x - reach.x * 2.0 && at.x < area.max.x + reach.x * 2.0;
        if !on_screen {
            continue;
        }

        let (color, fade) = if i == star {
            (CORAL, 0.0)
        } else {
            (TEAL, fade)
        };
        ink.car(
            &entry.recording.blueprint,
            &placements[i],
            camera,
            color,
            fade,
        );
        if let Some(label) = &entry.label {
            draw_label(ink, label, at - Vector::new(0.0, reach.y * 1.2), star == i);
        }

        if let Some(car) = state.find(entry.id) {
            hits.push(Hit {
                area: Area::at(at - reach * 0.6, reach * 1.2),
                car,
            });
        }
    }
    // The star is drawn last and on top, so it is found first.
    hits.reverse();

    hits
}

/// A name tag above a car.
fn draw_label(ink: &mut Ink<'_, '_>, label: &str, at: Vector, strong: bool) {
    let color = if strong { INK } else { MUTED };
    ink.layer = 1;
    ink.text(at, Align::Centre, label, 13.0, color);
    ink.layer = 0;
}

/// The whole course at the bottom, with a dot for every car.
fn draw_strip(
    ink: &mut Ink<'_, '_>,
    track: &Track,
    placements: &[Vec<Placement>],
    star: usize,
    area: Area,
) {
    let k = ink.k;
    let strip = Area {
        min: Vector::new(area.min.x, area.max.y - STRIP * k),
        max: area.max,
    };
    ink.layer = OVERLAY;
    ink.fill(strip, PAPER);
    ink.line(strip.min, Vector::new(strip.max.x, strip.min.y), k, MUTED);

    let (low, high) = (track.surface.iter()).fold((0.0_f32, 0.0_f32), |(low, high), p| {
        (low.min(p.y), high.max(p.y))
    });
    // Its full width, and as much of its height as fits.
    let room = strip.inset(20.0 * k);
    let scale = room.size() / Vector::new(LENGTH, (high - low).max(1.0));
    let scale = Vector::new(scale.x, -scale.y.min(scale.x));
    let map = |p: Vector| {
        let middle = Vector::new(LENGTH * 0.5, f32::midpoint(low, high));

        room.centre() + (p - middle) * scale
    };
    let bends = (track.surface.iter())
        .map(|p| p.x)
        .filter(|x| (0.0..LENGTH).contains(x));
    let course: Vec<Vector> = (std::iter::once(0.0).chain(bends).chain([LENGTH]))
        .map(|x| map(Vector::new(x, track.height(x))))
        .collect();
    ink.polyline(&course, 1.5 * k, INK);

    let dot = |i: usize| map(placements[i][0].at + Vector::new(0.0, 0.4));
    for i in (0..placements.len()).filter(|&i| i != star) {
        ink.disc(dot(i), 3.0 * k, TEAL);
    }
    ink.disc(dot(star), 6.0 * k, PAPER);
    ink.disc(dot(star), 5.0 * k, CORAL);
    ink.layer = 0;
}

/// What is going on, and how the star is doing.
fn draw_heading(
    ink: &mut Ink<'_, '_>,
    state: &State,
    placements: &[Vec<Placement>],
    star: usize,
    area: Area,
) {
    let k = ink.k;
    let entry = &state.race.entries[star];
    let title = match state.lineup {
        Lineup::Contenders => {
            format!(
                "generation {}: {} contenders",
                state.racing,
                placements.len()
            )
        }
        Lineup::Champions => "champions of their time".to_owned(),
        Lineup::Solo => format!("car {} on its own", entry.id),
    };
    let distance = placements[star][0].at.x.clamp(0.0, LENGTH);
    let time = state.race.time.min(entry.recording.metrics.time);

    ink.layer = OVERLAY;
    let corner = area.min + 24.0 * k;
    ink.text_within(corner, area.size().x - 48.0 * k, &title, 22.0, INK);
    let figures = format!("car {}   {distance:.1} m   {time:.1} s", entry.id);
    ink.text(
        corner + Vector::new(0.0, 32.0 * k),
        Align::Left,
        &figures,
        16.0,
        MUTED,
    );

    let finishers = (state.race.entries.iter())
        .map(|e| &e.recording)
        .filter(|run| run.metrics.finished() && run.duration() <= state.race.time)
        .count();
    let news = match (state.race.is_over(), finishers) {
        (true, _) => "breeding the next generation ...".to_owned(),
        (false, 0) => String::new(),
        (false, n) => format!("{n} at the finish"),
    };
    let below = corner + Vector::new(0.0, 56.0 * k);
    ink.text(below, Align::Left, &news, 16.0, INK.lerp(CORAL, 0.8));
    ink.layer = 0;
}
