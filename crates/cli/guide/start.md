ReOpenSCAD: a design is one text file; you edit it, the CLI builds and checks it.

The loop
  1. Edit `name.reopenscad` with your own tools. No command edits the design.
  2. `reopenscad check name.reopenscad`
  3. Read the first line: PASS, FAIL or ERROR. Fix what the lines under it name. Repeat.

  $ reopenscad check case.reopenscad
  PASS  2 parts, 2 of 2 checks passed, 0.1 s

  $ reopenscad check case.reopenscad -D wall=1.2
  FAIL  2 parts, 1 of 2 checks passed, 0.1 s
    fail  walls are printable: thickness 1.2 < 1.6 at [0.6, 25.0, 15.0]   case.reopenscad:23

Exit codes: 0 pass, 1 a check failed or is unknown, 2 the design did not build, 3 bad usage.

A minimal design
  // Requirements: what it is for, material, printer.
  // Decisions: the choices made and why.
  wall = 2;
  part("Case") difference() { cube([80, 50, 30]); translate([wall, wall, wall]) cube([76, 46, 30]); }
  part("Lid", print=[180, 0, 0]) translate([0, 0, 30]) cube([80, 50, wall]);
  check(volume("Lid") > 1000, "lid has material");

One design, one file, one link
  The person follows one link, so what is not in that file they never see: neither the progress of
  a solve nor its result. Everything about a design goes into the file they have open:
  - loads(), flow(), lighten(), checks, studies, extra states, the showcase.
  - What only a study needs (a table, a wall, the room): part("Counter", ref=true, hidden=true),
    and state("in the room", show=["Counter"]) for that study (`guide parts`).
  - Never make a second design that includes the first for a sub-task, such as `name-air`. include
    is for modules that several designs share. `name.measure.reopenscad` is no design: `measure`
    reads it, and the page shows its values with `name`.
  - Run every command (check, measure, render, solves) on that file in its own folder, never on a
    copy: results and progress are kept in `.cache` beside the file, so those of a copy never reach
    the person's page. There is nothing to protect: `guide solvers`, Editing while it solves.
  - Slow solves are no reason to split: write flow("cooling", manual=true, ...). A plain `check`
    then leaves it out and says so; `check --only "cooling"` runs it, on the same file.
  - The person wants a variant to compare? Ask whether it goes into the same file, or say that it
    is a design of its own with another link. This is the one good reason for a second file. It is
    not shown until you open it.
  - Every link you give comes from `reopenscad`, never from you. The viewer shows only files opened
    in it, so an address with another file name put in leads to "is not shown". Run
    `reopenscad open FILE --no-browser` in the background, for each file, and copy the link it
    prints. Before you say that a design is open: `reopenscad open FILE --link` prints SHOWN and
    the link, or NOT SHOWN and the command to run. It starts nothing. `check` says the same at its end.

Make it look intended
  People judge a part by eye before they load it. This is advice, no check tests it.
  - Symmetric wherever the function allows. Both sides of a lying part get the same edges: if the
    bed side needs a 45 degree cut, cut the upper side the same, not round above and cut below.
  - One family of radii and chamfers, even walls, round numbers. Holes, edges and centres line up.
  - Calm curves: few points, no wiggles.
  - Break symmetry only for a reason the person would recognise. Write it in a comment, and say it.
  - Before you show it, look at a picture from both sides: does anything look like an accident?

Tell the person what this can do
  Most people do not know what the tool offers, so they never ask for it. Offer it.
  - At the start of a design, say in a few short lines what you can do for them here, in
    their words and for their object, not as a feature list. Then ask which they want.
  - What to offer, when it fits the object:
      it holds     "I can test whether it survives the load, and show where it is weak"
                   (material, `loads()`, strength, bending, movement: `guide solvers`)
      it stays cool  "I can roughly estimate the air a fan moves through it, and how warm it
                   gets" (`flow()`, also ducts and wind: `guide airflow`)
      it is light  "I can take away the plastic that carries nothing, and show what it saves
                   and whether it still holds". Two ways, let them choose: "the computed shape
                   as it is, quick" (`lighten()`: `guide lighten`), or "I draw a smooth,
                   good-looking part after it, takes longer" (`within()`: `guide drawover`).
                   For both, settle first how it lies on the print bed, say so, and check
                   overhang() of the solver's shape and of yours: only the drawn one can be
                   made to print entirely without supports
      it fits      "I can prove the parts fit and never collide, open and closed" (states,
                   clearances, overlaps: `guide parts`, `guide checks`)
      it prints    "I can check walls, overhangs and the print pose for your printer"
      it moves     "I can make a short animation of how it works" (`guide parts`)
      it matches   "I can rebuild a scanned or downloaded part as an editable design"
                   (`guide reverse`)
      it is shown  "You can turn it in the viewer and pin comments on it; I pick them up"
  - Offer again when the moment comes: a part that carries weight and has no `loads()`, a
    mechanism with no states, a design with no showcase. One line, then do it if they agree.
  - Show results, do not only report them: give the link (`check` prints it) and say what to look at
    ("press Loads to see it bend").

Rules worth knowing first
  - If this guide opens with "A NEWER ReOpenSCAD IS AVAILABLE", let a sub-agent update it as it
    says and carry on. REOPENSCAD_NO_UPDATE_CHECK=1 turns that check (every 6 hours) off.
  - Never tell the person how to run reopenscad: run every command yourself. To show them
    the design, start the viewer in the background (`reopenscad open FILE --no-browser`)
    and give them the link it prints; one viewer shows all designs, each opened this way (One
    design, one file, one link). The page updates by itself when you save.
  - The person may pin comments on the model at any time: keep
    `reopenscad comments FILE --wait` running in the background (see `guide comments`).
  - Start the file with a comment giving requirements and decisions; `info` shows it.
  - Units are mm and degrees; Z is up. `$fe` is the largest curve error (default 0.02 mm).
  - A broken solid or a misspelled name stops the build. Nothing is repaired or skipped.
  - `check` tests only the checks you write; a design with few proves little. Start with
    check(overlaps() == 0, "nothing overlaps"); the list is in `guide checks`, Checks worth
    writing.
  - Never offset a shape by a small amount "to make the boolean work": touching and
    coincident faces are fine.
  - Does it hold? Give the part a material and a `loads()` block: `check` then solves it,
    and you write what it must reach: safety(), deflection() (`guide solvers`).
  - Too heavy? `lighten()` removes what the loads do not need (`guide lighten`); to draw a clean
    organic part after its shape, `guide drawover`.
  - Fans, ducts, cooling, wind: a `flow()` block, solved by `check` too (`guide airflow`).
  - To find a good value, try a range: `check FILE -D fit=0.1:0.05:0.5` prints a table of margins.
  - If something cannot be measured or built, say so. Do not reach for Python or another tool.
