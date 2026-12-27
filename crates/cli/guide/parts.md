Parts, joints, states

Parts
  part("Lid", print=[180, 0, 0]) lid();
  part("Sensor", ref=true) sensor();      // checked against, never exported
  - Names are unique; in a loop use str("Clip ", i).
  - A part may sit in modules, loops and transforms, not inside a boolean or another part.
  - Once a file uses part(), geometry outside any part is an error. A file with no
    part() is one part, named after the file.
  - `print=` rotates the part for printing; export then drops it onto the bed (z = 0).
    It also sets which way the layers run, so it decides how strong the part is.
  - `material=material("PETG", infill=40, walls=3)` says what it is made of, for `loads()`
    and `mass()` (`guide materials`). `$material = ...` sets it for every part without one.

  - Too large for the printer: `split("Lid", at=frame(...))` cuts it into pieces that plug
    together (`guide split`).
  - Many holes in one body: put them all in one difference() (or one union() of the
    cutters). A long chain of booleans, each working on the result of the one before, is
    slower: every step handles the whole body again.

Assemblies: parts in groups
  assembly("Gear train") {
      part("Sun") sun();
      assembly("Carrier set") { part("Carrier") carrier(); part("Pins", ref=true) pins(); }
  }
  state("open") move("Gear train", [0, 0, 40]);     // all its parts, as one rigid body
  check(mass("Gear train") <= 80, "light enough");  // the sum; hidden alternatives left out
  - Group what a person would name as one thing: a sub-mechanism, a bought set, parts that
    move together. From about eight parts on, the list is hard to read without groups.
  - The name stands for all its parts in move() and hide(), show= of a state, hide= of a shot,
    mass(), and --part of check, info, render and export (export skips its ref parts).
  - Everything else takes one part: gap(), travel(), loads(), joints, print poses.
  - Nothing else changes: same parts, same checks. A part is in one assembly or in none, and
    no part and assembly share a name.

Joints: one statement for everything a connection does
  joint("Lid screws", at=corners) {
      add("Case") cylinder(h=12, d=8);
      cut("Case") translate([0, 0, 2]) cylinder(h=10, d=2.6);
      cut("Lid")  translate([0, 0, 12]) cylinder(h=5, d=3.4);
  }
  - Finished part = its own geometry + everything joints add - everything joints cut.
    The order of joints does not matter.
  - Joint shapes are written around the origin and repeated at every frame of `at=`,
    in assembly coordinates, before any state moves a part.
  - Naming a missing part or a `ref` part is an error.
  - Move `corners` and the boss, thread and hole move together.

States: other arrangements of the same parts
  state("open")  move("Lid", around=h.axis, angle=110);
  state("apart") { move("Lid", [0, 0, 40]); hide("Sensor"); }
  check(gap("Lid", "Case") >= 0.2, "opens freely", state="open");
  - Without a state, parts are in `assembled`. A check uses it unless it names another.
  - move() turns about the Z axis of `around=` first, then shifts.
  - check(overlaps() == 0, "nothing overlaps") tests every state; hidden parts are left out.
  - An alternative in the same place (before and after, two sizes): keep it out of every state
    but its own. It is not exported or laid on plates unless `--part` names it.
      part("Arm, old", hidden=true) old_arm();
      state("before", show=["Arm, old"]) hide("Arm");
  - What only one study needs (a table, a wall, the room round it) is made the same way, with
    ref=true too, and the loads() or flow() names that state. Same file, no second design:
      part("Counter", ref=true, hidden=true) counter();
      state("in the room", show=["Counter"]);
  - Assembly order: hide the parts not fitted yet, then test travel().

Addresses on the command line
  case.reopenscad#Lid       one part
  case.reopenscad@HEAD~1    the file as of a git revision

Animated views
  An animation is a view the viewer lists next to the states, with a play mark, and plays
  in a loop: the camera flies, parts travel between states, parts fade out and in.
    animation("showcase") {
      shot(state="assembled", view=[35, 25]);               // where it starts
      shot(3, state="open");                                // the mechanism moves, camera still
      shot(2, zoom=1.8, at=[0, 0, 20]);                     // move in on the part that matters
      shot(2, hide=["Lid"]);                                // the lid fades out: see inside
      shot(3, state="exploded", view=[55, 30], zoom=1);     // a small turn, parts travel apart
      shot(3, state="assembled", view=[35, 25], hide=[]);   // back to the start
    }
  shot(seconds, state=, view=[around, up], zoom=, at=[x, y, z], hide=[names],
       sim=, show=, exaggerate=)
  - `seconds`: time to get here from the shot before. The first shot has none.
  - What a shot leaves out stays as in the shot before.
  - `view=[around, up]` in degrees: around Z (0 front, 90 right, 180 back), and above the
    horizon (90 is from the top). Angles may pass 360 to keep turning the same way.
  - `zoom`: 1 shows the whole model, 2 is twice as close. `at`: the point looked at
    (default: the middle of the model). `hide`: parts that fade out; `hide=[]` shows all.
  - `sim="shelf"`: the stored result of that loads() setup on the parts, which bend under it;
    `sim=""` takes it away. `show="strength"` (default), "movement", "stress" or "off" picks
    the map. `exaggerate=10` (default) draws the movement ten times larger than it is, 0 not
    at all; it grows and shrinks between shots. A shot never starts a solve: run `check` first.
  - `sim=` also takes a flow() setup: `show="streamlines"` (default), "speed", "pressure",
    "temperature" or "off" (`guide airflow`), and a lightening: `sim="lighten Arm"` with "after"
    (default), "before", "growing" (from the original to the lighter shape during the shot).
  - It must loop: the last shot has to be the same picture as the first (same state, zoom,
    at, hide, sim, show and exaggerate; view equal or a whole turn apart). Otherwise it is
    an error, because the picture would jump when it repeats.
  - Every design gets exactly one animation named "showcase" unless the person asks for
    others or for none: it visits the interesting states and comes back, 10 to 20 s in all.
    Keep it calm: no shot shorter than 1.5 s, no zoom above 3.
  - The showcase shows how the thing works, not the camera. Spend the shots on states:
    the mechanism moving through its travel, parts coming apart, a cover fading out to
    show what is inside. Keep the camera almost still: turn it by 30 degrees or less
    between shots and at most about 90 in all, and only to bring the moving part into
    view. No full turns: a spinning model hides the motion the person wants to see.
    If the design has no states worth showing, add one (open, pressed, turned) first.
  - A design with loads() setups shows its main load in the showcase: the strength map, from
    exaggerate=0 to 10 so the bending is seen as motion, the camera almost still:
      shot(view=[20, 20], sim="shelf", exaggerate=0);     // under load, drawn straight
      shot(3, exaggerate=10);                             // it bends, ten times enlarged
      shot(2);                                            // hold
      shot(3, exaggerate=0);                              // and back
  - An animation is never what the viewer opens with: it opens on "assembled", still, and
    plays only when the person clicks it. Checks, measurements and export ignore animations.
