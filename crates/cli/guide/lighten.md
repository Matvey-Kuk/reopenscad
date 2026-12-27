Lighten: take away the plastic that carries nothing
UNVALIDATED against physical tests. Known limits are at the end.

Two ways to use it:
  - The solver's shape is the part: this page. Quick, exact, looks grown.
  - You draw a clean part after the solver's shape: `guide drawover`. For parts that are seen.

Write the part solid, say what loads it, and let the solver remove the rest. The design keeps
the original; the lighter shape takes its place everywhere: checks, print pose, export, viewer.

  loads("shelf", lasting="sustained") { fix("Arm", in=...); force("Arm", [0, 0, -20], in=...); }
  lighten("Arm", setup="shelf", to=0.5, min=3) {
      keep() translate([40, 0, 0]) cylinder(h=10, d=14);     // stays solid: a boss, a thread
      clear() translate([20, -5, 0]) cube([10, 10, 20]);     // stays empty: room for a cable
  }

  It belongs in the file the person has open, not in a second design that includes it: they follow
  one link (`guide start`, One design).

  setup=      one loads(), or a list: every load the part must carry. Forget one, and the
              plastic that carried it is gone.
  to=         share of the volume to keep. 0.5 is a good start; 0.3 only for thick blocks.
  min=        thinnest member to aim for, mm. Default: two wall stacks, 2 x walls x line width.
              60 to 80 % of it is met everywhere: ask for 1.7 times what you need. A part wider
              than three min comes out as two thin webs side by side, not as single bars.
  max=        thickest member, mm: round struts that branch instead of plates and shells, for the
              look of a tree or a coral. See "Branching shapes" below before you use it.
  symmetry=   frame: mirrored about its XY plane. A list of frames for several planes.
              Left as right, about the plane y = 0: symmetry=frame([0, 0, 0], [90, 0, 0])
  overhang=45 fewer overhangs in the print pose, not none. State print= first,
              and add check(overhang("Arm") <= 50, "few supports"). Round bosses in keep()
              that lie on their side hang by themselves: give them a flat foot.
  worst=true  stiffest under the worst setup, instead of under all of them together.
  grid=       cell in mm ($grid is not used here). At least three must fit in `min`.
  - `to` counts the whole part, keep() included: the solve says how much of it keep() takes. If
    that is most of `to`, the rest starves: larger `to`, or keep less. Up to 5 % more may stay, to make walls `min`.
  suggest=true   the part stays as written; the lighter shape is only shown.
  - What supports and loads touch is kept solid by itself. keep() what other parts touch:
    bores, threads, snap fits, faces that seal. keep() and clear() are in assembly coordinates.
  - The edge of a keep() inside the part comes out in steps of the grid: let it reach past the
    outline of the part, so that the outside there stays the smooth one of your design.
  - Round the corners of the solid part where it meets a boss or a plate, from the start: in a
    sharp inner corner the strength cannot be told, and the check stays unknown. In an outline
    the inner corner itself is the one to round: outline([..., corner([4, 20], r=6), ...]).
  - What lies in keep() is never thickened: a back plate between a screw and the root of the
    arm bends too. Make it about a tenth of the arm's reach deep, and check.
  - "A gap narrower than one cell" at a place where a round boss just touches a block is a wedge
    that no grid resolves: let the two overlap by a few mm, or fill the wedge.
  - A screw() needs its head face free: cut the head room out of the part, and clear() it too.
  - The part needs a material with walls and infill, and a print pose: they decide the result.
  - Loads that mirror each other across the symmetry plane: name one, the other costs time only.

Branching shapes: max=
  part("Stand") translate([-30, -30, 0]) cube([60, 60, 50]);
  loads("plate", lasting="short") {
      fix("Stand", in=[[-8, -8, 0], [8, 8, 0]]);
      for (x = [-22, 22], y = [-22, 22]) force("Stand", [0, 0, -10], at=[x, y, 50], d=8);
  }
  lighten("Stand", setup="plate", to=0.14, min=6, max=12, grid=2) {}      // about a minute
  - Left alone, the solver likes plates and skins: they are stiffer for their weight. max= forbids
    them, so the plastic goes into many struts. Use it for the look, not for strength: at the
    same mass the shape is more flexible.
  - It needs room: a thick solid part, and loads spread over many places.
  - max is at least twice min. The struts come out round, up to about that size; flat bands up to
    about 1.5 times as wide still pass.
  - `to` must be small: at most 0.15 with max = 2 x min, 0.06 with 3 x min. Above that the rule
    wins, the part comes out lighter than asked, and a warning names the largest `to` that works.
  - It is slow: the search takes smaller steps and often ends at 100 rounds without having
    settled, with a warning. Half an hour and more for 80k cells and four loads(). Get the shape
    you want without max= first, on a coarse grid=.
  - The note after a solve tells the thickest member measured. Check one piece, thinnest() and every
    safety() as always: thin feathered edges and loose twigs do happen. UNVALIDATED like the rest.

Checks
  saved("Arm") >= 0.25           share of the mass that is gone
  thinnest("Arm") >= 2.5         thinnest wall, mm, measured on the shape. Walls wholly inside
                                 keep() do not count; one that touches its edge can
  density("Arm", in=[[0, 0, 0], [10, 10, 10]])   how much is left in a box, 0 to 1
  mass("Arm")  safety("Arm", setup="shelf")  deflection(...)   of the lighter shape
  - `check` solves every loads() on the finished shape. The solid part is not solved: to know
    what it held, check it with suggest=true, or before you write the lighten().
  - Write these after every lighten(); nothing tests them for you:
      check(thinnest("Arm") >= 2.5, "no member too thin");    // 2 stacks of 3 lines; min is 4.3
      check(len(bodies("Arm")) == 1, "one piece");
      check(safety("Arm", setup="shelf") >= 2, "the lighter arm holds");
    `reopenscad members FILE` lists what came out: members, thickness, openings.
    Safety too low: a larger `to` first, then a larger solid part or min. It names the place;
    a sharp inner corner there needs a fillet, written both in the part and in keep():
    a fillet that is not kept is taken away like any other plastic, or left as a thin lip.
    If the corner is round already, its root is too thin: keep() a thicker one. A picture
    tells: `render FILE --field strength --setup shelf`.
    Too thin: a larger `to`, a thicker solid part, or a keep() at the place it names.

Time and storage
  - How long it takes is said after the first rounds are timed: "at most 6 min more at this
    pace". Twice the setups, twice the time; --jobs 3 on a busy machine, a few times longer.
  - While you try settings, solve only this: check FILE --only "lighten Arm". The safety of the
    new shape comes with a plain `check`, faster with -D '$grid=1' while you explore.
  - A larger grid= (at most min / 3) is much faster too.
  - Minutes, up to half an hour for a large part. The result is stored next to the design in
    .cache and used until the part, its loads, the settings or the engine change.
  - It ends after 30 minutes per setup; --solve-limit SECONDS gives the time for all setups
    together instead. At 90 % of the limit, or after one Ctrl-C, the design so far becomes the
    shape, with the warning "stopped early at round N". Use it to look at; the next `check` goes on from there until it has settled.
  - Not run yet (--no-solve, a fresh copy): the solid part is shown, and every check that
    measures it is unknown, "not lightened yet". After an update of the solver the older shape is
    shown, marked "out of date"; its checks are unknown until `check` has solved it again.
  - To freeze a shape: `export --part`, then import() the file in place of the part.

Show it: shot(sim="lighten Arm", show="before"), then "growing", then "after" (`guide parts`).

Known limits
  - "The design had not settled after 100 iterations": a few members still moved. The shape is
    sound if the checks pass; to calm it, name fewer setups, a larger `to` or a larger `min`.
  - `min` is what it aims for, not a promise: thinnest() measures what came out, and a wall between
    a hole and the outside is often thinner. Without a check on it you will not know. It reads at
    most twice `min`. The two sides of a symmetry plane may differ by a cell.
  - It looks for stiffness, not strength: sharp inner corners stay sharp. The safety()
    checks afterwards tell whether it holds.
  - Slender members are not tested for buckling. Overhangs get fewer, not zero: check
    overhang(). Thin plates become plates with holes, not bones: give it a deep, solid block.
