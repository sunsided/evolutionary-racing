//! Tabs and the side panel, in egui.

use evolutionary_racing::evolution::{Courses, EXAM, Goal};
use evolutionary_racing::genome::Blueprint;
use game_toolkit::prelude::{Color, egui};
use rapier2d::prelude::Vector;

use super::ink::{Area, CORAL, GRID, INK, MUTED, PAPER};
use super::state::{Auto, Car, Lineup, State};
use super::view::View;

/// Width of the side panel in points.
const WIDTH: f32 = 290.0;
/// In windows narrower or lower than this many points, the controls are at the bottom, and
/// closed until somebody wants them.
const SMALL_WINDOW: (f32, f32) = (800.0, 500.0);

/// Makes egui look like the rest.
pub fn apply_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = to_egui(PAPER);
    visuals.override_text_color = Some(to_egui(INK));
    visuals.selection.bg_fill = to_egui(CORAL.lerp(PAPER, 0.6));
    visuals.selection.stroke.color = to_egui(INK);
    visuals.widgets.noninteractive.bg_stroke.color = to_egui(GRID);
    ctx.set_theme(egui::Theme::Light);
    ctx.set_visuals(visuals);
}

/// The toolkit's colour as egui's.
fn to_egui(color: Color) -> egui::Color32 {
    let [r, g, b, _] = color.to_array().map(|channel| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a channel in 0..=1 gives 0..=255"
        )]
        let byte = (channel * 255.0).round() as u8;

        byte
    });

    egui::Color32::from_rgb(r, g, b)
}

/// Shows the panels and returns the space they leave, in window pixels.
pub fn show(ctx: &egui::Context, state: &mut State) -> Area {
    let builder = egui::UiBuilder::new()
        .layer_id(egui::LayerId::background())
        .max_rect(ctx.content_rect());
    let mut root = egui::Ui::new(ctx.clone(), egui::Id::unique("root"), builder);
    let window = ctx.content_rect();
    let small = window.width() < SMALL_WINDOW.0 || window.height() < SMALL_WINDOW.1;
    egui::Panel::top("tabs").show(&mut root, |ui| show_tabs(ui, state, small));
    let open = state.controls_open;
    let controls = |ui: &mut egui::Ui| {
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| show_controls(ui, state));
    };
    if !small {
        egui::Panel::right("controls")
            .exact_size(WIDTH)
            .show(&mut root, controls);
    } else if open {
        egui::Panel::bottom("controls below")
            .exact_size(window.height() * 0.45)
            .show(&mut root, controls);
    }

    let rest = root.available_rect_before_wrap();
    let k = ctx.pixels_per_point();

    Area {
        min: Vector::new(rest.min.x, rest.min.y) * k,
        max: Vector::new(rest.max.x, rest.max.y) * k,
    }
}

/// One tab per view. Where there is room, also the keys; in `small` windows, which are likely
/// to be on a phone, a button for the controls instead.
fn show_tabs(ui: &mut egui::Ui, state: &mut State, small: bool) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if small {
            ui.spacing_mut().item_spacing.x = 2.0;
        }
        for (i, view) in View::ALL.into_iter().enumerate() {
            let label = if small {
                egui::RichText::new(view.title()).size(14.0)
            } else {
                egui::RichText::new(format!("{} {}", i + 1, view.title())).size(16.0)
            };
            ui.selectable_value(&mut state.view, view, label);
        }

        let right = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(right, |ui| {
            if small {
                let label = egui::RichText::new("Controls").size(14.0);
                ui.toggle_value(&mut state.controls_open, label);
            } else {
                let keys = "Space pause   N next generation   T turbo";
                ui.label(quiet(keys));
            }
        });
    });
    ui.add_space(4.0);
}

/// The side panel from top to bottom.
fn show_controls(ui: &mut egui::Ui, state: &mut State) {
    show_evolution(ui, state);
    show_replay(ui, state);
    show_breeding(ui, state);
    show_course(ui, state);
    if let Some(car) = state.focus() {
        show_car(ui, state, &car);
    }
}

/// A section heading.
fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    ui.separator();
    ui.label(egui::RichText::new(text).size(15.0).strong());
}

/// Text in the colour for secondary things.
fn quiet(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).color(to_egui(MUTED))
}

/// Which generation it is, what comes next, and the look back.
fn show_evolution(ui: &mut egui::Ui, state: &mut State) {
    let latest = state.history.back().map_or(0, |g| g.number);
    ui.add_space(6.0);
    ui.label(egui::RichText::new(format!("Generation {latest}")).size(20.0));
    if let Some(passed) = state.history.back().and_then(|g| g.passed) {
        let exam = format!("The champion finishes {passed} of {EXAM} unseen courses");
        ui.label(quiet(exam))
            .on_hover_text("The exam: always the same courses, and nobody is bred on them");
    }
    ui.horizontal(|ui| {
        ui.selectable_value(&mut state.auto, Auto::Watch, "Watch")
            .on_hover_text("The next generation comes when the race is over");
        ui.selectable_value(&mut state.auto, Auto::Turbo, "Turbo")
            .on_hover_text("Evolve as fast as the computer can");
        ui.selectable_value(&mut state.auto, Auto::Off, "Hold")
            .on_hover_text("Only go on when told to");
        if ui.button("Next").clicked() {
            state.hurry();
        }
    });

    let first = state.history.front().map_or(0, |g| g.number);
    if matches!(state.view, View::Genetics | View::Charts) && latest > first {
        let mut shown = state.shown.unwrap_or(latest);
        let slider = egui::Slider::new(&mut shown, first..=latest).text("look back");
        if ui.add(slider).changed() {
            state.shown = (shown < latest).then_some(shown);
        }
    }
}

/// Who races, and how fast time goes by.
fn show_replay(ui: &mut egui::Ui, state: &mut State) {
    heading(ui, "Replay");
    ui.horizontal(|ui| {
        let lineup = state.lineup;
        if ui
            .selectable_label(lineup == Lineup::Contenders, "Everybody")
            .clicked()
        {
            state.race_contenders();
        }
        let champions = ui.selectable_label(lineup == Lineup::Champions, "Champions");
        if champions
            .on_hover_text("The best cars of different generations")
            .clicked()
        {
            state.race_champions();
            state.view = View::Race;
        }
        if ui
            .selectable_label(lineup == Lineup::Solo, "Selected")
            .clicked()
        {
            state.race_solo();
            state.view = View::Race;
        }
    });
    ui.add(
        egui::Slider::new(&mut state.race.speed, 0.1..=8.0)
            .logarithmic(true)
            .text("speed"),
    );
    ui.horizontal(|ui| {
        ui.checkbox(&mut state.race.paused, "Pause");
        if ui.button("From the start").clicked() {
            state.race.restart();
        }
    });
}

/// Goal and rates of the evolution.
fn show_breeding(ui: &mut egui::Ui, state: &mut State) {
    heading(ui, "Breeding");
    let settings = &mut state.settings;
    ui.radio_value(
        &mut settings.goal,
        Goal::Distance,
        "Distance is all that counts",
    );
    ui.radio_value(
        &mut settings.goal,
        Goal::TradeOffs,
        "Finish, then time, energy, pain",
    )
    .on_hover_text("No weights: NSGA-II keeps every sensible compromise");
    ui.add(egui::Slider::new(&mut settings.population, 10..=100).text("cars"));
    ui.add(egui::Slider::new(&mut settings.crossover_rate, 0.0..=1.0).text("two parents"));
    ui.add(egui::Slider::new(&mut settings.mutation_rate, 0.0..=0.5).text("mutation"));
}

/// Where to drive, the seed and what to do with it.
fn show_course(ui: &mut egui::Ui, state: &mut State) {
    heading(ui, "Courses");
    let courses = &mut state.settings.courses;
    ui.horizontal(|ui| {
        ui.radio_value(courses, Courses::Any, "New ones every time")
            .on_hover_text("A few per generation, and the average counts");
        ui.radio_value(courses, Courses::This, "Only one")
            .on_hover_text("The cars learn it by heart");
    });
    if state.tracks.len() > 1 {
        show_course_choice(ui, state);
    }

    ui.horizontal(|ui| {
        ui.label("seed");
        ui.add(egui::DragValue::new(&mut state.seed));
        if ui.button("Other").clicked() {
            state.seed += 1;
        }
    });
    ui.horizontal(|ui| {
        // With new courses every time, the cars move on anyway.
        if state.settings.courses == Courses::This {
            let same_cars = ui.button("Move the cars there");
            if same_cars
                .on_hover_text("Does what they learned work elsewhere?")
                .clicked()
            {
                state.change_seed();
            }
        }
        if ui.button("Start over").clicked() {
            state.restart();
        }
    });
}

/// Which of the latest courses the race view shows.
fn show_course_choice(ui: &mut egui::Ui, state: &mut State) {
    ui.horizontal(|ui| {
        ui.label("watch");
        for course in 0..state.tracks.len() {
            let name = format!("no. {}", course + 1);
            if ui
                .selectable_label(course == state.course(), name)
                .clicked()
            {
                state.watch_course(course);
                state.view = View::Race;
            }
        }
    });
}

/// The focused car in figures.
fn show_car(ui: &mut egui::Ui, state: &mut State, car: &Car) {
    let role = if state.is_pinned() {
        "selected"
    } else {
        "champion"
    };
    heading(ui, &format!("Car {} ({role})", car.genome.id));
    let metrics = &car.metrics;
    let averages = state.tracks.len() > 1;
    if averages {
        ui.label(quiet("on average over its courses"));
    }
    let outcome = match (metrics.finished(), averages) {
        (true, _) => "finished after",
        (false, false) => "gave up after",
        // It may have finished some of them.
        (false, true) => "drove for",
    };
    let wheels = Blueprint::new(&car.genome.genes).wheels;
    let driven = wheels.iter().filter(|w| w.torque > 0.0).count();
    let parents: Vec<String> = car.genome.parents.iter().map(u32::to_string).collect();
    let rows = [
        ("distance", format!("{:.1} m", metrics.distance)),
        (outcome, format!("{:.1} s", metrics.time)),
        ("energy", format!("{:.0} J", metrics.energy)),
        ("shaking", format!("{:.1} g", metrics.shake)),
        ("on its belly", format!("{:.1} m", metrics.scrape)),
        ("pain", format!("{:.1} g", metrics.pain())),
        ("wheels", format!("{}, {driven} driven", wheels.len())),
        (
            "parents",
            if parents.is_empty() {
                "none, a founder".to_owned()
            } else {
                parents.join(" and ")
            },
        ),
    ];
    egui::Grid::new("car").num_columns(2).show(ui, |ui| {
        for (name, value) in rows {
            ui.label(quiet(name));
            ui.label(value);
            ui.end_row();
        }
    });

    if state.is_pinned() {
        if ui.button("Back to the champion").clicked() {
            state.pin(None);
        }
    } else {
        ui.label(quiet("Click any car to select it."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a phone, a tap on the last tab opens the controls, and another one closes them.
    #[test]
    fn controls_open_and_close_on_a_small_screen() {
        let ctx = egui::Context::default();
        let mut state = State::new(1, View::Race);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(390.0, 844.0));
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut area = None;
            ctx.run_pass(input, |ctx| area = Some(show(ctx, &mut state)))
                .drop_without_applying_deltas();

            area.map_or(0.0, |area| area.max.y)
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(360.0, 14.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };

        frame(Vec::new());
        let closed = frame(vec![egui::Event::PointerMoved(egui::pos2(360.0, 14.0))]);
        frame(vec![button(true), button(false)]);
        let open = frame(Vec::new());
        assert!(open < closed * 0.7, "{open} of {closed}");

        frame(vec![button(true), button(false)]);
        frame(Vec::new());
        assert!((frame(Vec::new()) - closed).abs() < 1.0);
    }
}
