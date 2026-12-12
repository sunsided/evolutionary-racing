//! Drawing in the style of a sketchbook: shapes, text and cars on top of the toolkit's painter.

use evolutionary_racing::count;
use evolutionary_racing::genome::Blueprint;
use evolutionary_racing::sim::Placement;
use game_toolkit::prelude::{Color, Painter};
use rapier2d::prelude::Vector;

/// The background.
pub const PAPER: Color = Color::hex(0x00f7_f4ec);
/// Lines of the squared paper, and other things that should stay in the background.
pub const GRID: Color = Color::hex(0x00e4_dfd1);
/// Text, tyres and outlines.
pub const INK: Color = Color::hex(0x001d_2a30);
/// Secondary text.
pub const MUTED: Color = Color::hex(0x006d_7172);
/// The focused car and its family.
pub const CORAL: Color = Color::hex(0x00d9_5a3a);
/// Every other car.
pub const TEAL: Color = Color::hex(0x000f_9a8c);
/// The second parent.
pub const VIOLET: Color = Color::hex(0x006a_5fc4);

/// Metres that a thumbnail shows at least in both directions; it shows more if the car is bigger.
const THUMBNAIL: Vector = Vector::new(2.0, 1.3);

/// Canvases below this width, in points, are narrow.
const NARROW: f32 = 620.0;

/// A rectangle in window pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Area {
    /// Upper left corner.
    pub min: Vector,
    /// Lower right corner.
    pub max: Vector,
}

impl Area {
    /// The rectangle with its upper left corner at `min`.
    pub fn at(min: Vector, size: Vector) -> Self {
        Self {
            min,
            max: min + size,
        }
    }

    /// Width and height.
    pub fn size(&self) -> Vector {
        self.max - self.min
    }

    /// The middle.
    pub fn centre(&self) -> Vector {
        (self.min + self.max) * 0.5
    }

    /// Whether `point` is inside.
    pub fn contains(&self, point: Vector) -> bool {
        point.cmpge(self.min).all() && point.cmplt(self.max).all()
    }

    /// Smaller by `margin` on every side.
    pub fn inset(&self, margin: f32) -> Self {
        Self {
            min: self.min + margin,
            max: self.max - margin,
        }
    }

    /// Cuts the rectangle horizontally, at `share` of its height from the top.
    pub fn split_rows(&self, share: f32) -> (Self, Self) {
        let y = self.min.y + self.size().y * share;

        (
            Self {
                max: Vector::new(self.max.x, y),
                ..*self
            },
            Self {
                min: Vector::new(self.min.x, y),
                ..*self
            },
        )
    }

    /// Cuts the rectangle vertically, at `share` of its width from the left.
    pub fn split_columns(&self, share: f32) -> (Self, Self) {
        let x = self.min.x + self.size().x * share;

        (
            Self {
                max: Vector::new(x, self.max.y),
                ..*self
            },
            Self {
                min: Vector::new(x, self.min.y),
                ..*self
            },
        )
    }

    /// The cell in `column` and `row` of a regular table over this rectangle.
    pub fn cell(&self, (column, row): (usize, usize), (columns, rows): (usize, usize)) -> Self {
        let size = self.size() / Vector::new(count(columns), count(rows));

        Self::at(
            self.min + size * Vector::new(count(column), count(row)),
            size,
        )
    }
}

/// Maps the course (metres, `y` up) to the window (pixels, `y` down).
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    /// The point in metres that appears at `middle`.
    pub target: Vector,
    /// Where `target` appears, in pixels.
    pub middle: Vector,
    /// Pixels per metre.
    pub scale: f32,
}

impl Camera {
    /// The pixel that shows `point`.
    pub fn show(&self, point: Vector) -> Vector {
        let offset = (point - self.target) * self.scale;

        self.middle + Vector::new(offset.x, -offset.y)
    }
}

/// Where to put text relative to its position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// The text starts there.
    Left,
    /// The text is centred there.
    Centre,
    /// The text ends there.
    Right,
}

/// A painter with a current layer. Within a layer, later shapes cover earlier ones (it draws
/// everything as polygons, since the painter sorts other primitives by kind), and text covers
/// them all.
pub struct Ink<'p, 'a> {
    /// The toolkit's painter.
    painter: &'p mut Painter<'a>,
    /// Pixels per point: how much bigger everything is on a high-resolution display.
    pub k: f32,
    /// The current layer.
    pub layer: i16,
}

impl<'p, 'a> Ink<'p, 'a> {
    /// Starts on layer 0.
    pub fn new(painter: &'p mut Painter<'a>, k: f32) -> Self {
        Self {
            painter,
            k,
            layer: 0,
        }
    }

    /// A filled convex polygon.
    pub fn polygon(&mut self, points: &[Vector], color: Color) {
        let points: Vec<[f32; 2]> = points.iter().map(Vector::to_array).collect();
        self.painter.polygon(&points, color, self.layer);
    }

    /// A straight line, `width` pixels wide.
    pub fn line(&mut self, a: Vector, b: Vector, width: f32, color: Color) {
        let side = (b - a).normalize_or_zero().perp() * width * 0.5;
        self.polygon(&[a - side, b - side, b + side, a + side], color);
    }

    /// Connected lines with round corners.
    pub fn polyline(&mut self, points: &[Vector], width: f32, color: Color) {
        for pair in points.windows(2) {
            self.line(pair[0], pair[1], width, color);
        }

        if width > 2.0 {
            for &point in points {
                self.disc(point, width * 0.5, color);
            }
        }
    }

    /// A filled circle.
    pub fn disc(&mut self, centre: Vector, radius: f32, color: Color) {
        let corners = if radius > 12.0 { 32 } else { 14 };
        let points: Vec<Vector> = (0..corners)
            .map(|i| {
                let turn = count(i) / count(corners) * std::f32::consts::TAU;

                centre + Vector::from_angle(turn) * radius
            })
            .collect();
        self.polygon(&points, color);
    }

    /// A filled rectangle.
    pub fn fill(&mut self, area: Area, color: Color) {
        let (min, max) = (area.min, area.max);
        let corners = [
            min,
            Vector::new(max.x, min.y),
            max,
            Vector::new(min.x, max.y),
        ];
        self.polygon(&corners, color);
    }

    /// The outline of a rectangle, `width` pixels wide.
    pub fn frame(&mut self, area: Area, width: f32, color: Color) {
        let (min, max) = (area.min, area.max);
        let corners = [
            min,
            Vector::new(max.x, min.y),
            max,
            Vector::new(min.x, max.y),
            min,
        ];
        self.polyline(&corners, width, color);
    }

    /// One line of text, `size` points high, with its top at `at`.
    pub fn text(&mut self, at: Vector, align: Align, text: &str, size: f32, color: Color) {
        let size = size * self.k;
        let offset = match align {
            Align::Left => 0.0,
            Align::Centre => self.painter.measure_text(text, size)[0] * 0.5,
            Align::Right => self.painter.measure_text(text, size)[0],
        };
        self.painter
            .text_ex([at.x - offset, at.y], text, size, color, self.layer);
    }

    /// Like [`Ink::text`] from the left, but smaller if it would be wider than `width` pixels.
    pub fn text_within(&mut self, at: Vector, width: f32, text: &str, size: f32, color: Color) {
        let shrink = (width / self.text_width(text, size).max(1.0)).min(1.0);
        self.text(at, Align::Left, text, size * shrink, color);
    }

    /// Whether `area` is too narrow to put things side by side: a phone held upright.
    pub fn is_narrow(&self, area: Area) -> bool {
        let size = area.size();

        size.x < NARROW * self.k && size.x < size.y
    }

    /// The width in pixels of `text`, `size` points high.
    pub fn text_width(&mut self, text: &str, size: f32) -> f32 {
        self.painter.measure_text(text, size * self.k)[0]
    }

    /// Squared paper that moves with `origin`, its lines `step` pixels apart.
    pub fn squared_paper(&mut self, area: Area, origin: Vector, step: f32) {
        let line = self.k;
        let first = area.min + (origin - area.min).rem_euclid(Vector::splat(step));
        let mut x = first.x;
        while x < area.max.x {
            let (top, bottom) = (Vector::new(x, area.min.y), Vector::new(x, area.max.y));
            self.line(top, bottom, line, GRID);
            x += step;
        }

        let mut y = first.y;
        while y < area.max.y {
            let (left, right) = (Vector::new(area.min.x, y), Vector::new(area.max.x, y));
            self.line(left, right, line, GRID);
            y += step;
        }
    }

    /// A car with its parts at `placements` (chassis first), seen through `camera`. `fade`
    /// goes from `0.0` for full colour to `1.0` for invisible.
    pub fn car(
        &mut self,
        car: &Blueprint,
        placements: &[Placement],
        camera: &Camera,
        color: Color,
        fade: f32,
    ) {
        let Some((chassis, wheels)) = placements.split_first() else {
            return;
        };
        let (paint, dark, light) = (
            color.lerp(PAPER, fade),
            INK.lerp(PAPER, fade),
            PAPER.lerp(INK, 0.04),
        );
        let turn = Vector::from_angle(chassis.angle);
        let mut outline: Vec<Vector> = car
            .hull()
            .into_iter()
            .map(|corner| camera.show(chassis.at + turn.rotate(corner)))
            .collect();
        self.polygon(&outline, paint);
        outline.push(outline[0]);
        self.polyline(&outline, (0.05 * camera.scale).max(1.0), dark);

        for (wheel, placement) in car.wheels.iter().zip(wheels) {
            let centre = camera.show(placement.at);
            let radius = wheel.radius * camera.scale;
            // A free-running wheel shows an empty rim.
            let rim = if wheel.torque > 0.0 { paint } else { light };
            self.disc(centre, radius, dark);
            self.disc(centre, radius * 0.76, rim);
            self.spokes(centre, radius * 0.76, placement.angle, dark);
            self.disc(centre, radius * 0.24, light);
        }
    }

    /// Five spokes, so that one can see the wheel turn.
    fn spokes(&mut self, centre: Vector, radius: f32, angle: f32, color: Color) {
        for i in 0..5 {
            let turn = angle + count(i) / 5.0 * std::f32::consts::TAU;
            // The window's y axis points down.
            let tip = Vector::from_angle(-turn) * radius;
            self.line(centre, centre + tip, (radius * 0.16).max(1.0), color);
        }
    }

    /// A car at rest in the middle of `area`. All but the biggest cars have the same scale.
    pub fn thumbnail(&mut self, car: &Blueprint, area: Area, color: Color, fade: f32) {
        let (low, high) = car.extent();
        let scale = area.size() / (high - low + 0.1).max(THUMBNAIL);
        let camera = Camera {
            target: (low + high) * 0.5,
            middle: area.centre(),
            scale: scale.min_element(),
        };
        let at_rest = |at| Placement { at, angle: 0.0 };
        let placements: Vec<Placement> = std::iter::once(Vector::ZERO)
            .chain(car.wheels.iter().map(|w| w.mount))
            .map(at_rest)
            .collect();
        self.car(car, &placements, &camera, color, fade);
    }
}
