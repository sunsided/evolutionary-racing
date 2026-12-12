//! The window: what it shows, what it remembers, and how it reacts.
//!
//! ```mermaid
//! graph LR
//!     lab[Lab: worker thread] -- Report --> state[State]
//!     panel[panel: egui] -- settings, buttons --> state
//!     state -- orders --> lab
//!     state --> view[view: race, genetics, designs, charts]
//!     view -- hits: cars on screen --> state
//! ```

pub mod ink;
mod panel;
pub mod race;
pub mod state;
pub mod view;

use std::path::PathBuf;
use std::sync::OnceLock;

use game_toolkit::prelude::*;
use rapier2d::prelude::Vector;

use self::ink::{Area, Ink, PAPER};
use self::state::{Auto, State};
use self::view::{Hit, View};

/// Seconds between reaching the requested generation and taking the screenshot.
const SCREENSHOT_DELAY: f32 = 5.0;

/// What the command line can ask for.
#[derive(Debug, Clone)]
pub struct Options {
    /// Seed of the first experiment.
    pub seed: u64,
    /// The view to open with.
    pub view: View,
    /// Skip ahead to this generation before showing any races.
    pub generations: usize,
    /// Save the window to this file once that is done, then quit.
    pub screenshot: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            seed: 102,
            view: View::Race,
            generations: 0,
            screenshot: None,
        }
    }
}

/// The command line, on its way from `main` to [`App::init`], which takes no arguments.
static OPTIONS: OnceLock<Options> = OnceLock::new();

/// Sets the options for the [`App`] that is about to run; only the first call counts.
pub fn set_options(options: Options) {
    let _ = OPTIONS.set(options);
}

/// The running app.
pub struct App {
    /// egui, for the panel and the tabs.
    ui: Ui,
    /// Everything there is to show.
    state: State,
    /// The part of the window that the panels leave to the view, in pixels.
    canvas: Area,
    /// The cars on screen in the last frame.
    hits: Vec<Hit>,
    /// The generation to run ahead to, until it is reached.
    run_ahead: Option<usize>,
    /// Where the screenshot goes, and the seconds left until then.
    screenshot: Option<(PathBuf, f32)>,
}

impl Game for App {
    fn init(ctx: &mut Context) -> Result<Self> {
        let options = OPTIONS.get().cloned().unwrap_or_default();
        let ui = Ui::new(&ctx.gfx)?;
        panel::apply_style(&ui.ctx);
        let mut state = State::new(options.seed, options.view);
        let run_ahead = (options.generations > 0).then_some(options.generations);
        if run_ahead.is_some() {
            state.auto = Auto::Turbo;
        }

        Ok(Self {
            ui,
            state,
            canvas: Area::default(),
            hits: Vec::new(),
            run_ahead,
            screenshot: options.screenshot.map(|path| (path, SCREENSHOT_DELAY)),
        })
    }

    fn raw_window_event(&mut self, ctx: &mut Context, event: &winit::event::WindowEvent) -> bool {
        use winit::event::WindowEvent;

        let consumed = self.ui.on_window_event(event);
        // The canvas is the view's, whatever egui thinks of the empty space between its panels.
        // A finger has no position before it touches down.
        let pointer = match event {
            WindowEvent::Touch(touch) => {
                let at = touch.location.cast::<f32>();

                Vector::new(at.x, at.y)
            }
            _ => mouse(ctx),
        };
        let on_canvas = matches!(
            event,
            WindowEvent::MouseInput { .. }
                | WindowEvent::CursorMoved { .. }
                | WindowEvent::Touch(_)
        ) && self.canvas.contains(pointer);

        consumed && !on_canvas
    }

    fn update(&mut self, ctx: &mut Context, dt: f32) {
        self.handle_keys(ctx);
        if ctx.input.mouse_pressed(MouseButton::Left) && self.canvas.contains(mouse(ctx)) {
            let hit = self.hits.iter().find(|hit| hit.area.contains(mouse(ctx)));
            self.state.pin(hit.map(|hit| hit.car.clone()));
        }

        self.state.update(dt);
        self.finish_run_ahead();
        self.take_screenshot(ctx, dt);
    }

    fn render(&mut self, ctx: &mut Context, frame: &mut Frame) {
        let cursor = mouse(ctx);
        let k = self.ui.ctx.pixels_per_point();
        {
            let mut painter = frame.painter(&mut ctx.gfx);
            painter.clear(PAPER);
            let mut ink = Ink::new(&mut painter, k);
            self.hits = view::draw(&mut ink, &mut self.state, self.canvas, cursor);
            if self.canvas.contains(cursor)
                && let Some(hit) = self.hits.iter().find(|hit| hit.area.contains(cursor))
            {
                view::draw_tooltip(&mut ink, &hit.car, cursor, self.canvas);
            }
        }

        let (state, canvas) = (&mut self.state, &mut self.canvas);
        self.ui.run(&mut ctx.gfx, frame, |egui| {
            *canvas = panel::show(egui, state);
        });
    }
}

impl App {
    /// Keyboard shortcuts; the panel names them.
    fn handle_keys(&mut self, ctx: &mut Context) {
        let pressed = |key| ctx.input.key_pressed(key);
        for (key, view) in [Key::Digit1, Key::Digit2, Key::Digit3, Key::Digit4]
            .into_iter()
            .zip(View::ALL)
        {
            if pressed(key) {
                self.state.view = view;
            }
        }

        if pressed(Key::Space) {
            self.state.race.paused ^= true;
        }
        if pressed(Key::KeyT) {
            self.state.auto = match self.state.auto {
                Auto::Turbo => Auto::Watch,
                Auto::Watch | Auto::Off => Auto::Turbo,
            };
        }
        if pressed(Key::KeyN) {
            self.state.hurry();
        }
        // A page cannot close itself.
        if pressed(Key::Escape) && !cfg!(target_arch = "wasm32") {
            ctx.quit();
        }
    }

    /// Leaves turbo mode once the requested generation is there.
    fn finish_run_ahead(&mut self) {
        let reached = (self.state.history.back()).map_or(0, |generation| generation.number);
        if self.run_ahead.is_some_and(|target| reached >= target) {
            self.run_ahead = None;
            self.state.auto = Auto::Watch;
            self.state.race_contenders();
        }
    }

    /// Counts down to the screenshot, takes it, and quits when it is on disk.
    fn take_screenshot(&mut self, ctx: &mut Context, dt: f32) {
        let Some((path, countdown)) = &mut self.screenshot else {
            return;
        };
        if self.run_ahead.is_some() {
            return;
        }

        let before = *countdown;
        *countdown -= dt;
        if before > 0.0 && *countdown <= 0.0 {
            ctx.gfx.request_screenshot(path.clone());
        }

        if *countdown < -1.0 {
            ctx.quit();
        }
    }
}

/// The mouse position in window pixels.
fn mouse(ctx: &Context) -> Vector {
    ctx.input.mouse_pos().into()
}
