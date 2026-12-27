Checks

  check(condition, "message", state=);

The condition is saved with the variables in scope and evaluated after the whole assembly
is built. Each result is pass, fail or unknown. Unknown means the measurement could not
be made; it never counts as a pass.

These work only in checks, in measurement files and on the command line:

  gap(a, b, move=, rotate=)        smallest distance in mm; 0 if they touch or overlap
  overlap(a, b)                    shared volume in mm³
  overlaps(parts=, except=)        pairs of parts that share volume, over every state
  travel(part, path, turn=)        distance moved along the path before hitting another part
  travel(part, around=, angle=)    the same for a hinge, in degrees
  thickness(part)                  thinnest wall in mm
  overhang(part)                   unsupported area in print pose, mm²; short bridges and
                                   small round holes do not count
  overhangs(part)                  each unsupported patch: area, position, angle, height
  bodies(part)                     the separate solids of the part; one that prints whole has 1
  edges(part, angle=60)            edges sharper than the angle
  bounds(part)                     [[x0, y0, z0], [x1, y1, z1]] in the check's state
  volume(part)   area(part)        mm³, mm²
  mass(part)                       g, from the part's material and print settings
  safety(part, setup)              strength / stress under a loads() setup (`guide loads`);
  deflection(part, setup)          also bend(), stress(), displacement(), reaction(): estimates
                                   with a band: 2.7 ± 0.3 (`guide solvers`)
  saved(part)                      share of the mass lighten() took away; also thinnest(),
                                   density() (`guide lighten`)
  covers(part), excess(part)       a part drawn over the solver's shape (`guide drawover`)
  flow_rate(opening, setup)        air under a flow() setup, m3/h; also speed(), direction(),
                                   pressure_drop(), temperature(), drag() (`guide airflow`)

Write the comparison directly, so a failure can show both sides:
  check(thickness("Case") >= 1.6, "walls are printable");
    fail  walls are printable: thickness 1.2 < 1.6 at [0.6, 25.0, 15.0]   case.reopenscad:23

A condition made of several comparisons shows the ones that decided it:
  check(gap("A", "B") >= 1 && thickness("A") >= 0.8, "fits and prints");
    fail  fits and prints: gap 0.4 < 1; thickness 0.6 < 0.8

Equal means equal to nine digits. In a check, two numbers closer than a billionth of the
larger one (near zero: closer than 1e-12) are the same number: `>=`, `<=` and `==` hold for
them, `>`, `<` and `!=` do not. So a 0.8 mm wall passes `thickness("A") >= 0.8` although
0.8 + 18.4 is not exactly 19.2, and `volume("A") == 6000` or `gap("A", "B") == 0` mean what
they say. A report never shows two different numbers alike: it adds digits until they
differ (`0.79996 < 0.8`), and writes small ones with three digits (`0.00123`, `3e-15`):
only zero reads as 0. `measure` prints numbers the same way.

The smallest feature. When shapes are combined, points closer together than 1e-9 of the
size of the shapes involved are one point: a step, gap or sliver that small does not
exist in the result. Anything larger is kept as written. For shapes 100 mm across that
is 1e-7 mm, far below anything a printer or a scan can show.

Checks worth writing
  `check` tests what the file asks for and nothing else: it adds no check of its own. A design
  with few checks proves little, and PASS then says little. So write, for every design:
  - Nothing overlaps, in any state. One line covers every pair of parts in every state:
      check(overlaps() == 0, "nothing overlaps");
        fail  nothing overlaps: overlaps 1 != 0   case.reopenscad:30
              "Lid" overlaps "Case": 12.5 mm³ shared at [40.0, 25.0, 29.0]
    What is meant to be squeezed is left out, and gets a check of its own:
      check(overlaps(except=["Gasket", "Lid"]) == 0, "nothing else overlaps");
      check(overlap("Gasket", "Lid") > 0 && overlap("Gasket", "Lid") < 40, "gasket squeeze");
    except= also takes a list of pairs, and assembly names. parts=["Lid", "Case"] tests only
    these. With state="open" the check looks at that state alone. Two `ref` parts are left out.
  - Clearances: gap() where parts must move, travel() where they must come apart.
  - It prints: thickness() of every printed part against its material and nozzle, len(bodies("Case")) == 1
    where a part must be one piece, and that it needs no supports in its print pose:
      check(overhang("Case") == 0, "prints without supports");
    A failure names the part, the side on the bed and the regions that hang, worst first: where,
    how large, how steep, how high. Draw those again; nothing does it for you. The limit is 45
    degrees from vertical, or `$overhang = 50;` at top level. What a printer manages does not
    count: a level ceiling held at both ends over up to 10 mm (`$bridge`), the roof of a round
    hole up to 5 mm across (`$hole`), a speck under one printed line. 0 counts every one. The
    report says what was not counted: "not counted: 3 bridges up to 8 mm".
  - Every loads(): its strength, and the bending that matters.
      check(safety("Arm", setup="shelf") >= 2, "the arm holds twice the load");
  - Every lighten(): thinnest() against the `min` you asked for, len(bodies(...)) == 1, and the
    safety of the lighter shape.
  - Every flow(): the flow rate or speed you need; with heat(), each warmed part against what
    its material stands: check(temperature("Case", setup="air") <= petg.max_temp, "...").
  - What the person asked for: every number in the Requirements comment that can be measured.
  Not checks, and never passed over: a broken solid, a wrong name, a simulation that cannot run.
  They stop the result with ERROR, whether or not a check reads them.

Built geometry cannot feed back into dimensions. To find a value, sweep it:
  reopenscad check case.reopenscad -D fit=0.1:0.05:0.5
    fit   result  lid lifts off  walls are printable
    0.1   pass    +0             +0.4
  Margins: how far each check is from flipping; + passes, - fails. `travel` that reached
  the end of the path it was given has no margin (it is free, not "free by 0").

One clean solid
  A part that turns out to be several separate bodies gets a note saying how near they
  come (`body 2 is 0 mm from body 1 at [..]`: they touch but share no face). To make it a
  rule, check it: check(len(bodies("Case")) == 1, "one solid");
  A shape whose surface passes through itself (an import, a polyhedron, a loft, a sweep)
  or a speck of no volume beside the solid stops the build with the place: such a part is
  never checked, exported or drawn.
  A piece of a split part is named like a part: bodies("Case 1"), thickness("Case 2").

Measuring without a check
  reopenscad measure case.reopenscad 'volume("Lid")' 'bounds("Case")' --state open
  reopenscad measure case.reopenscad        # runs case.measure.reopenscad: row("label", a=..., b=...)

`reopenscad guide status` lists the measurements this build cannot make yet.
