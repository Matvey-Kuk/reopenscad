Solvers: is it strong enough, how far does it bend

A solver computes a physical answer from assumptions: material, loads, print settings. A
measurement (`gap`, `thickness`) reads the geometry and is exact. Solved values are estimates.

  1. Give the part a material and print settings        `guide materials`
  2. Say how it is held and loaded, and for how long    `guide loads`
  3. `reopenscad check FILE`: it solves every loads()
  4. Write what it must reach: check(safety("Arm", setup="shelf") >= 2, "holds twice the load")

  All of it goes into the file the person has open, never into a second design that includes it:
  they follow one link (`guide start`, One design).

  $ reopenscad check wall-arm.reopenscad --all
  PASS  2 parts, 4 of 4 checks passed, 51.8 s (51.8 s solving, kept for the next run)
    pass  end sags less than 2.5 mm: deflection 1.48 ± 0.10 <= 2.5 (sustained, grid 0.5 mm,
          table values, not calibrated) at [108.0, 0.0, 12.0]   wall-arm.reopenscad:29
    pass  the arm holds twice the load: safety 2.7 ± 0.3 >= 2 (estimated, factor 2, sustained, grid
          0.5 mm, table values, not calibrated), along layers at [10.5, 0.0, 12.5]
  (long lines are broken here; the design is designs/solver-examples/wall-arm.reopenscad)

Reading a line
  - `1.48 ± 0.10`: the value and its band. Every setup is solved on two grids; the band is
    their difference, never less than 7 % for movement and 15 % for stress.
  - pass only when the condition holds for every number in every band it reads, fail only
    when it holds for none. If that depends on where in the band the truth lies, a finer
    grid is solved once by itself; if that does not settle it, the check is unknown:
    "too close to call". This goes through + - * / abs min max sqrt norm,
    && || ! and ? :. Through anything else (sin, a lookup) a band cannot be followed: unknown.
  - `factor 2, sustained`: the factor asked for, and the load duration the strength is for.
  - `along layers at [..]`: how and where it would break first. Thicken it there.
  - `table values, not calibrated`: the numbers are from the built-in table, not your prints.
  - Without --all a passing strength check still gives one line: the setup nearest to its
    factor, the factor, and what the material's numbers rest on.

Strength: nothing is tested unless a check asks. Write one safety() check for every loads(); 2
is a usual factor, more where someone could get hurt. `$safety = 3;` at top level is a number
to use in them (`>= $safety`) and the factor pictures are coloured against.
A setup that cannot run (not held, grid too coarse) makes the check that reads it unknown; if no
check reads it, the result is ERROR. On a suggested shape (`guide drawover`) it is only a note.

Grid and time
  - The part is cut into cubes with an edge of `$grid` mm. Left out, the grid is chosen: about
    4 cubes through the thinnest loaded wall. `$grid = 0.5;` fixes it, `loads(..., grid=0.5)` for
    one setup: faster or finer, and then never refined by itself.
  - What to expect: 5 to 15 s for a part that is fixed or screwed on. A part that rests on
    something (rest, screw with into=) is solved 8 to 15 times over: about a minute for the
    wall arm (368k cubes), 3 to 6 minutes when a close call is solved again, finer.
  - The estimate and progress are on stderr; the estimate is good to a factor of 3.
  - Keep it fast: `$grid` a third of the thinnest loaded wall while the shape is changing (the
    wall arm: 13 s at 1 mm, 6 s at 1.6, the same answers within the band); thicker walls
    allow larger cubes; --no-solve while only the look changes; leave $grid out at the end.
  - Results are kept in `.cache`: the same loads on the same shape answer at once. A changed
    shape, material, load, duration, print pose or grid is solved again.
  - `check --only NAME` solves one loads(), flow() or "lighten Part" and what it needs.
  - `--no-solve` skips new solves while you work on the shape. `--solve-limit 60` stops a
    solve after 60 s, waiting for another run included. `--big` allows more than 4 GB of memory.
  - Does the answer depend on the grid? Sweep it: check FILE -D '$grid=1.25:-0.25:0.75'
                                  1.25  1            0.75
      end sags less than 2.5 mm   -     1.48 ± 0.10  1.51 ± 0.11
      "Arm" under "shelf"         -     3.0 ± 0.4    2.4 ± 0.9
    1.25 was too coarse; at 0.75 the worst place moved, so the band is wide: unknown.

Editing while it solves
  No copy of the file is needed, and a copy hides everything from the person (`guide start`).
  - A command reads the file once, when it starts. Save as often as you like: it goes on with the
    version it read, and the page shows the saved one at once. While a saved file does not build,
    the page keeps the last shape that did, with the error.
  - Its result is kept for the shape, loads and settings it was solved with. If your edit changed
    none of these for that setup, the result counts for the new file too; if it did, that setup is
    solved again at the next `check`.
  - Different setups can be solved by several commands on the same file at once. Two that ask for
    the very same solve do not do it twice: the second waits and takes the result.
  - To cancel, stop the command. Setups that were done are kept. A loads() or flow() cut short
    starts from the beginning; a lighten() goes on from where it was.
  - Large edits: --no-solve until the shape is right, then `--only NAME` for one setup.

Sharp inner corners
  The stress in an inner corner without a radius has no limit: safety keeps falling with
  every finer grid, and "too close to call" cannot be settled. Round loaded inner corners
  (`corner(p, r=4)`, `offset`). The report says so: "in a sharp inner corner".

Unknown, and what to do
  too close to call           the design is at its limit: see below
  has no material             part(..., material=material(...)) or $material
  has no infill= / walls=     add them to material()
  is not held                 a direction is free: add a fix, a screw, or a rest facing it
  lift the part off its rest  a rest only pushes: hold the part with a screw or fix too
  too coarse, too small       use the $grid it names; a gap needs a $grid below its width
  strength not judged         all of the part is within 2 cubes of supports: smaller $grid
  not converged, not settled  other $grid; look for thin links and loose bits in the shape
  resting surface is tilted   rest() needs a flat face along the part's main faces: use fix
  outside the valid range     it moves or stretches too much for this method: stiffen it
  no fatigue strength         cyclic load on a metal without a number: give fatigue=
  is split                    solve the whole part: remove the split for the strength run
  names two states            a check measures parts in one state: one check for each
  solve stopped               raise --solve-limit, or a larger $grid
  not solved                  run `reopenscad check` without --no-solve
  not run, manual=true        run the command it names (`guide airflow`)

Too close to call: the limit lies inside the band. Cheapest first:
  1. More margin at the place it names: "what helps" says how. The band stays, the value leaves it.
  2. A very wide band (2.3 -0.7/+1.7) is one tight corner or a screw without into=: a larger
     radius, a washer, into=. That narrows it; a finer grid does not.
  3. A finer `$grid`, when the band is even: half the edge is about 10 times the time.
  Do not remove the check, and do not fix a coarse grid to be spared the answer: if it stays
  open, leave it in as unknown and tell the person the value with its band.

What the numbers are good for
  - Comparing two shapes, print poses or materials: good.
  - "Holds with factor 2 or more": reasonable, when loads and print settings are right.
  - The exact load at which it breaks: no. The print model is not validated against real
    prints, and layer bonding varies between printers. Tell the person so when a failure
    could hurt someone or break something, and suggest a test with the real load.
  - Not looked at: buckling, two parts bending against each other, slow sagging over months
    beyond the duration factor, heat softening, holes narrower than a quarter of $grid.
