//! Watch little cars evolve: the window around [`evolutionary_racing`].

mod app;

use anyhow::{Context as _, Result, bail};
use game_toolkit::prelude::{AppConfig, run, wgpu::PowerPreference};

use crate::app::view::View;
use crate::app::{App, Options};

/// Opens the window.
fn main() -> Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    env_logger::init();
    app::set_options(parse_options(std::env::args().skip(1))?);

    run::<App>(AppConfig {
        title: "Evolutionary racing".into(),
        width: 1440,
        height: 900,
        msaa_samples: 4,
        // In the browser: the canvas of index.html, which fills the page, and a finger as mouse.
        canvas_id: Some("game".into()),
        web_css_size: true,
        touch_emulates_mouse: true,
        // On laptops with two GPUs, Chrome can fail to show what the fast one draws, and the
        // device is lost. Circles and lines don't need it anyway.
        power_preference: if cfg!(target_arch = "wasm32") {
            PowerPreference::LowPower
        } else {
            PowerPreference::HighPerformance
        },
        ..Default::default()
    })
}

/// Reads the command line; see the usage message for what there is.
///
/// # Errors
///
/// Fails on unknown options, and on missing or malformed values.
fn parse_options(mut args: impl Iterator<Item = String>) -> Result<Options> {
    let mut options = Options::default();
    while let Some(option) = args.next() {
        let mut value = || {
            args.next()
                .with_context(|| format!("{option} needs a value"))
        };
        match option.as_str() {
            "--seed" => options.seed = value()?.parse().context("--seed takes a number")?,
            "--view" => {
                let name = value()?;
                options.view = View::ALL
                    .into_iter()
                    .find(|view| view.title().eq_ignore_ascii_case(&name))
                    .with_context(|| format!("there is no view {name:?}"))?;
            }
            "--generations" => {
                options.generations = value()?.parse().context("--generations takes a number")?;
            }
            "--screenshot" => options.screenshot = Some(value()?.into()),
            _ => bail!(
                "unknown option {option}\n\
                 usage: evolutionary-racing [--seed N] [--view race|genetics|designs|charts]\n\
                 \x20      [--generations N: run ahead to this one]\n\
                 \x20      [--screenshot FILE: save the window 5 s after that, then quit]"
            ),
        }
    }

    Ok(options)
}
