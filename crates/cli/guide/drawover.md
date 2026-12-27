Draw over: a clean, good-looking part drawn after the solver's shape
UNVALIDATED against physical tests, like every simulation here.

lighten() leaves an exact but rough shape. When the part should look designed, let the solver
find where the plastic goes, read that as nodes and members, and draw those with strut() and
blend(). The solver's shape stays beside your part to compare with; it is never exported.

Step 0  Say how it is printed, before anything is drawn: print=[90, 0, 0] lies on its side with
  the bed at -Y. Layers should run along the members. Then write the check, first of all:
    check(overhang("Arm") == 0, "prints without supports");
  Nothing makes a part printable for you: the check says where it hangs, you draw it again.

Step 1  Say what the solver may use. within() is that solid; your part is not changed.
  module boss() translate([80, 0, 25]) rotate([90, 0, 0]) cylinder(h=16, d=14, center=true);
  module plate() translate([0, -8, 0]) cube([5, 16, 50]);  // as deep as the arm
  // leave these two as they are: any change in within() or keep() solves the shape again.
  // Give the drawn part its own, prettier ones.
  $material = material("PETG");
  part("Arm", print=[90, 0, 0]) { plate(); boss(); }      // drawn later: start with what is given
  loads("tip", lasting="sustained") { fix("Arm", in=[[0, -8, 0], [0, 8, 50]]);
    force("Arm", [0, 0, -40], at=[80, 0, 32], d=8); }
  lighten("Arm", setup="tip", to=0.3, min=4, overhang=45) {
      within() { plate(); boss(); translate([0, -8, 0]) cube([80, 16, 50]); }
      keep() { plate(); boss(); }                         // stays: what other parts touch
      // clear() ...                                      // stays empty: room for screw heads
  }
  - within() must contain what the loads touch, with the loaded face on its outside: a box drawn
    over the top of a peg buries that face, and force() finds no surface. Give it the
    room the part may have, no more:
    a deep solid gives members, a thin one a plate with holes. A width of more than three
    min gives two thin webs side by side: for single bars narrow within() or raise min.
  - clear() is taken out of within(): screw heads, tools, cables. Leave min of room beside it or
    let within() end there: a strip in between comes out as a skin too thin to print or solve.
  - `to` counts keep() too: with 15 % in keep(), to=0.25 leaves one thin arm. The run warns, and
    names a `to` that leaves something to design.
  - overhang=45 follows the print pose of the part and makes overhangs fewer, not none. What
    within() and keep() hold stays as you draw it: a round boss or plate end that lies on its
    side needs a flat foot with 45 degree flanks (Step 5).

Step 2  `reopenscad check FILE --only "lighten Arm"` solves only that, not the strength of the
  drawn part. The result is the hidden part "Arm, suggested". Each loads() named in setup= has a
  copy for it, "tip, suggested"; the others have none.

Step 3  `reopenscad members FILE --code` says what it is made of, in mm:
  node 2   [40, 0, 40]  3 members meet, a ball of 9 mm fits
  member 2 to 5: rib 4 to 6 mm thick, 16 mm wide along [0, 1, 0], 41 mm long
  removed   [25, 0, 24]  a ball of 21 mm fits, open through along Y
  and code to start from: the side view with its windows if the shape is flat, and a blend() of
  strut()s. --cut x=40 adds what a section there looks like.
  It also tells the print pose and where this shape would hang in the air.
  Short members are joined until about 12 are left; --fine lists all. keep() is left out.

Step 4  Draw. Keep the nodes, tidy the rest: round numbers, one line of symmetry, even curves,
  the same edges on both sides (`guide start`, Make it look intended).
  part("Arm", print=[90, 0, 0]) blend(r=4) {
      plate(); boss();
      strut([[4, 0, 44], [40, 0, 38], [78, 0, 28]], d=[7, 6, 6], wide=14, across=[0, 1, 0]);
      strut([[4, 0, 6], [40, 0, 12], [78, 0, 22]], d=[7, 6, 6], wide=14, across=[0, 1, 0]);
  }
  - A bar that is pushed or pulled should run straight from node to node: every curve in it is
    bent by the load. Curve it gently, near its ends. Make the roots at the wall the thickest
    place: a thin root bends first, and rounding its corner does not help.
  - strut(points, d) is a bar along a smooth curve; wide= makes it a rib across the drawing.
    End it inside what it joins. Few points make a calm curve: ends and one or two between.
  - blend(r) joins its children and rounds every corner between them; union() { ... } inside it
    keeps the corners in there sharp, and a second blend gives them another r. Holes come last:
    difference() { blend(r=4) { ... }  holes(); }
  - Round the rims of plates and bosses too (cylinder(r=), or an edge on the outline): a blend
    that ends on a hard edge leaves creases. A gap narrower than 2 r is bridged with a lumpy
    skin: keep it wider, or fill it with a strut. Keep blends off screw seats.
  - hull() of two thin slices is a good joint too, where a flat arm turns into a round peg: it is
    exact and has straight sides, so it prints where a blend would hang.
  - Where ribs, plate and bosses share their side faces, blend() pinches there: keep one of them a
    little lower, or draw the side view, exact, with its windows (Step 5). Not offset() and not
    projection(): their many tiny edges leave speckles on the rims.
  - Rounded joints carry more than they weigh: r of about the thickness of the members. "Too
    close to call" with a very wide band is usually one tight corner: in a trial r=8 to 14 where
    a rib meets the plate and blend r=1 to 3 at the screw boss took 2.3 -0.7/+1.7 to 3.3 ± 0.8
    at almost the same mass, where finer grids had only lowered the number.

Step 5  Make it print without supports: `check` lists each region that hangs, worst first, with
  its place in the design, size, steepness and height above the bed. Typical ones, and the cure:
  - Rounded or waisted rib that lies down: its lower side hangs all along. Straight sides and a
    45 degree cut on the bed rims, and the same cut on the upper rims: round above and cut below
    looks like a mistake. For a flat part draw the side view once and extrude it:
      module view() difference() { polygon(outline([..., corner(p, r=8)])); polygon(outline([...])); }
      translate([0, 8, 0]) rotate([90, 0, 0]) linear_extrude(16, chamfer=[2, 2]) view();
    Keep the r of outer corners above the cut, and every straight edge longer than it, or the
    rim comes out in steps (overhang in many tiny regions).
  - Round boss or plate end on its side: 45 degree flanks and a flat foot, and the same above
    (mirror it). Seen from the front, bed below: circle(d=d) with polygon([[-s, -s], [-f, -d/2], [f, -d/2], [s, -s]]),
    s = d/2 * sin(45), f = d/2 * (sqrt(2) - 1).
  - Hole on its side, over 5 mm (smaller ones print and do not count): a pointed roof, away from the bed:
      module drop(d) union() { circle(d=d); rotate(45) square(d/2); }   // the point is at +Y
      translate([-1, 0, 25]) rotate([0, 90, 0]) linear_extrude(20) drop(4.5);
  - What cannot go without hurting the part: another print=, a split, or a few mm² of support
    said openly in the check: overhang("Arm") <= 20.
  designs/solver-examples/drawn-bracket.reopenscad is drawn this way.

Step 6  Look at both: `reopenscad render FILE --over Arm` draws the suggestion as a ghost;
  with --diff the part is coloured by its distance to it and marked where it lacks material.
  `reopenscad members FILE` then also ends with DRAWN: mass, overhang, safety and movement of both, the
  places your part lacks and the ones it has too much.
  `render FILE --field strength --setup tip` shows at once where the drawn part is weak.

Step 7  Pin it with checks, then thicken or thin until they pass:
  check(safety("Arm", setup="tip") >= 2, "the arm holds");
  check(mass("Arm") <= 1.2 * mass("Arm, suggested"), "about as light as the solver's");
  check(covers("Arm") >= 0.85, "follows the solver's load paths");     // also excess("Arm")
  check(len(bodies("Arm")) == 1, "one piece");
  check(overhang("Arm") == 0, "prints without supports");   // in print pose; always check it
  check(thinnest("Arm") >= 2.5, "walls");      // not thickness(): that reads every crease of a blend
  - covers() and excess() are guides, not goals: a drawn part that holds and is light is good.
    Differences up to half the thinnest member do not count.
  - safety("Arm, suggested", setup="tip, suggested") is the solver's shape under the same load.
