Airflow: fans, ducts, cooling, wind
ROUGH ESTIMATE, unvalidated against physical tests. Known limits: pressure
drop in ducts reads 3 to 10 times too high, rounded bodies are unknown ("How far to trust it").

A flow() is a box of air round the parts. The solver moves the air until its averages stop
drifting; checks then read flow, speed, direction, pressure, temperature and wind force out
of it. Every number has a band.

  flow("cooling", in=[[-35, -6, -6], [120, 76, 50]], ambient=25, grid=2.5) {
      fan("fan", at=frame([-7, 35, 22], [0, 90, 0]), type="40x10");
      gate("slot", at=frame([91, 35, 22], [0, 90, 0]), size=[20, 40]);
      heat("Heatsink", watts=2);
      probe("over the sink", at=[58, 35, 32]);
  }
  check(flow_rate("slot", setup="cooling") >= 1.5, "at least 1.5 m3/h");
  check(temperature("Heatsink", setup="cooling") <= 80, "heat sink below 80 C");

  It belongs in the file the person has open, not in a second design that includes it: they follow
  one link (`guide start`, One design).
  `check --only "cooling"` solves just this one.
  Too slow for every `check`? flow("cooling", manual=true, ...) in the same file, no second design:
  - A plain `check` does not start it. A result it has for the design as it is counts as always.
  - Without one its checks are unknown, "not run", with the command that runs it: exit code 1, so
    nothing passes that was not tested. Run it when the shape is settled, and before you hand over.
  - Adding or removing the mark keeps the result.

What stands in the air
  - Every solid part shown in `state` is a wall, ref=true parts too. ignore("Part") leaves one out.
  - A table or a room that only the study needs: part("Counter", ref=true, hidden=true) in the same
    file, state("in the room", show=["Counter"]), and state="in the room" in the flow().
  - The sides of the box are open to still air. Left out, in= is the parts with room around.
    A tight box is faster, but a fan needs about its own diameter of air behind it.
  - A frame with rotation [0, 90, 0] points its +Z along +X: the way the air is blown.

What moves it
  fan(name, at, type="60x25")            a typical fan; 30x10 40x10 40x20 50x10 60x25 80x25
                                         92x25 120x25 140x25. Its band is wider: yours differs
  fan(name, at, d=, free=, pressure=)    the two ends of its curve, m3/h and Pa
  fan(name, at, d=, curve=[[0, 32], [6, 24], [13.6, 0]])   the curve from its data sheet
  inlet(name, at, d= or size=, rate= or speed=)   air fed in, whatever the pressure
  wind([10, 0, 0])                       the whole box in a stream, m/s (36 km/h is 10)
  heat("Part", watts=) and gravity()     warm air rises
  outlet(...)                            only where a wall of the box needs a way out
  gate(...), probe(...)                  measure only

What can be asked (`reopenscad guide NAME` for each)
  flow_rate(opening, setup)  m3/h        pressure_drop(from, to, setup)  Pa
  fan_pressure(fan, setup)   Pa: with flow_rate of the fan, its working point
  speed(at, setup)  m/s                  direction(at, setup)  a unit vector
  velocity(at, setup)  [x, y, z] m/s     max_speed(setup, in=)  min_speed(setup, in=)
  temperature(of, setup)  C: the hottest place of a part, or a probe     max_temperature(setup)
  drag(part, setup)  lift(part, setup, up=)  air_force(part, setup)  N, in wind()
  `at` is a probe's name or a point. Prefer probes: a point works only when all has settled.
  Down the outlet? check(direction("exit", setup="air") * [0, 0, 1] >= 0.8, "leaves straight");

Heat
  - heat() needs a material with k (W/(m K)); the built-in ones have it. A printed part also
    needs infill= and walls=. Parts without k take no heat: temperatures then read high.
  - Check every warmed part against what its material stands; nothing does it for you:
      check(temperature("Case", setup="air") <= petg.max_temp, "the case stays firm");
  - Radiation is not counted (reads high). Parts that touch count as one piece there, without
    the gap a real joint has (reads low).

  `39 -35/+16` is a lopsided band: the truth lies between 4 and 55.

How far to trust it: the word in the brackets
  smooth flow     slow air in wide passages: 5 to 15 %, temperatures 15 to 30 % of the rise
  turbulent       fast air in the open: 30 %, temperatures 40 % of the rise
  rough estimate  fast air between walls (most fans in a case, most ducts), few cells across,
                  warm air rising by itself, wind forces: 40 % or more, temperatures
                  50 % of the rise
  Fast air between walls: the solver reads friction too high, in ducts 3 to 10 times. So
  a pressure drop there is an upper limit, the speed in the middle may be half of what is
  shown, and a fan may blow more than shown. "Drop below 60 Pa" can pass, "above" cannot.
  The shares are fixed, not measured for your case. A check passes only if it holds for the
  whole band, so leave room: ask for 1.5 m3/h where 5 are likely. A finer grid seldom helps.
  Good for: comparing two layouts, finding dead corners, "is it roughly enough".
  Not for: the last 20 %, noise, leaks, fan swirl, dust.
  Wind: a shape with sharp edges gets a rough estimate. A rounded or streamlined one gets
  "unknown": a ball came out 29 % too high in tests, a wing-like body did not converge.

Time
  - The estimate on stderr is a range: air must pass the box 3 times at least, 12 at most.
    A jet that keeps swinging runs to the cap; what has not settled is then unknown.
  - Cost grows with the 4th power of 1/grid: grid=2 takes 16 times as long as grid=4.
  - Left out, the grid is chosen (9 cells across the narrowest opening). 8 are needed across
    every opening, gap and body in the wind, 4 in any passage with fast air.
  - Measured on a busy 8-core machine: 50k cells 2 to 8 minutes, 250k cells 5 minutes in
    steady wind. On an idle one expect a third of that. The slowest are jets into a case.
  - Keep it fast: a tight in=; hub=0 on a fan (the ring round a hub is the narrowest opening);
    ignore() for small parts; no heat in plastic parts, they take
    too long to warm; manual=true, or --no-solve while you work on something else.
  - On a Mac with an Apple chip flow() runs on the graphics processor by itself, with the same
    answers. --no-gpu (or REOPENSCAD_NO_GPU=1) keeps it on the processor.
    Where there is no graphics processor, or it fails, the processor does the work by itself: the
    `solve` line says where it ran and why, and --json has `ran_on` and `fell_back`.
  - --solve-limit 300 stops a solve after 5 minutes: unknown, and nothing is kept.

See it
  reopenscad render FILE --flow cooling                          smoke lines, coloured by speed
  reopenscad render FILE --flow cooling --show speed --cut y=35  a slice; also pressure, temperature
  shot(3, sim="cooling", show="streamlines") in an animation     also speed, pressure, temperature

Unknown, and what to do
  too close to call       leave more room between what you ask and what is likely
  not settled             ask at a probe or gate further from the jet, or a tighter in=
  too coarse, a gap only  the grid= it names
  not a closed solid      the mesh has a hole or a tear, or bodies touch along an edge: close it
                          at the place named, or ignore() the part; another grid= does not help
  inside from outside     the mesh is closed, the grid falls badly on it: a grid= 5 % smaller
  squeezed the air        a narrow place no opening is at: put a gate() in it
  backwards through fan   another fan or the wind beats it: its curve ends there
  no air in front of it   the opening lies in a wall or outside the box
  too little air round    leave out in=, or make the box larger

Examples: designs/solver-examples/cooled-case, bent-duct, box-in-wind (.reopenscad)
