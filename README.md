# evolutionary-racing

Little cars evolve to drive over a zigzag obstacle course, and you watch how they do it.
**[Watch it in the browser](https://sunsided.github.io/evolutionary-racing/)**, on a phone as well.

Built on [game-toolkit](https://github.com/sunsided/game-toolkit) for the window,
[evolutionary-planning](https://github.com/sunsided/evolutionary-planning) for the evolution
and [rapier](https://rapier.rs) for the physics.

![Champions of different generations racing each other](docs/race.png)
![Two generations, the lines of descent and the genes of the champion](docs/genetics.png)
![Compromises between the goals, and how many unseen courses the champions finish](docs/charts.png)

```sh
task run                          # or: cargo run --release
task run -- --seed 7 --view genetics --generations 30
task evolve -- 50 102             # without a window, one line per generation
task web                          # in the browser, at http://localhost:8080
task web:build                    # the same as static files, in dist/
task test
task check
```

## What you see

| View | Shows |
|---|---|
| Race | Every contender of the generation at once, the champions of different generations against each other, or one selected car. With several courses per generation, pick the one to watch. |
| Genetics | Last generation's survivors, their children, and who descends from whom. Below: which gene of the selected car came from which parent, which ones mutated, and how uniform the gene pool is. |
| Designs | The best car of each kind, by wheel count, position of the biggest wheel and hull shape. |
| Charts | Time against energy and against pain for all finishers, and the champion's progress: unseen courses finished, distance and time. |

Click any car to select it. `1`-`4` switch views, `Space` pauses, `N` breeds the next
generation, `T` toggles turbo, `Esc` quits.

## How it works

- **Genome:** 24 numbers: 8 hull corners, a cruising speed, and 3 wheel slots (fitted, angle,
  distance from the middle, radius, share of the engine). All cars have the same total engine
  torque, so more driven wheels mean more grip, not more power.
- **Weight and pain:** wheels are twice as heavy per area as the hull, and a driver of 1 kg sits in
  the middle of it. So big wheels cost something, and a hull that drags over the ground brakes the
  car. Pain is what the driver feels: the shaking, plus the share of the way spent on the belly.
- **Run:** each car drives alone in its own physics world and is recorded. The app plays back
  the recording that was scored. The same genome always drives the same run.
- **Courses:** on a single course, evolution learns that course by heart. So every generation gets
  three new ones, the same for all its cars, and the average counts; survivors have to prove
  themselves again each time. "Only one" keeps a single course instead.
- **Exam:** every champion also drives 20 fixed courses that nobody is bred on. Distances and times
  on ever new courses depend on how hard those are; exam results do not. Over 8 experiments of 80
  generations, the last 20 champions finished 40 % of them when bred on one fixed course and 69 %
  with three new ones per generation. One or two new courses did about as well most of the time,
  but each had an experiment that got stuck near zero.
- **Selection:** NSGA-II. With the goal "distance", only the distance counts. Otherwise the
  missing metres to the finish are a constraint: as long as nobody finishes, distance decides;
  finishers compete on time, motor energy and pain without any weights. As plain objectives,
  time and energy would reward cars that never leave the start.
- **Breeding:** uniform crossover, so every gene can be traced to a parent, then small nudges
  and the occasional redraw.

`src/evolution.rs` explains how NSGA-II is run one generation at a time and on all cores.

## In the browser

`task web:build` writes a static site to `dist/` that runs from any path. It needs
[trunk](https://trunkrs.dev) and `rustup target add wasm32-unknown-unknown`, and uses WebGPU, or
WebGL2 where there is none. The evolution works the same way, but the same seed can take a different
course than natively. Browsers offer no threads to it: the cars drive in slices of a few
milliseconds between the frames (`src/lab/sliced.rs`), so turbo is slower there. In small windows
the controls move to the bottom, behind a button.
Every push to `main` is tested and deployed to
[GitHub Pages](https://sunsided.github.io/evolutionary-racing/).

## License

[EUPL-1.2](LICENSE), like game-toolkit.
