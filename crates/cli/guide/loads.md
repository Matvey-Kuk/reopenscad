Loads: how a part is held and what pulls on it

  loads("shelf", lasting="sustained") {
      screw("Arm", at=seats, head=8, d=4.5, into="Wall");
      force("Arm", [0, 0, -weight_of(kg=2)], in=[[98, -8, 11], [108, 8, 12]]);
  }
  check(deflection("Arm", setup="shelf") <= 2.5, "end sags less than 2.5 mm");

  One setup loads one part, in assembly coordinates; the other parts are rigid and only say
  where it touches. Two parts that bend against each other are out of reach: load each in
  its own setup, or model them as one part. `state=` picks another arrangement; a part that
  is hidden there holds nothing. Write one setup per situation: full shelf, someone leaning
  on it, a drop while carrying.

  It belongs in the file the person has open, not in a second design that includes it: they follow
  one link (`guide start`, One design).

lasting= is required: plastic is weaker the longer it is loaded
             strength   stiffness   for
  short      1          1           pressing, lifting, one pull
  sustained  0.4        0.5         hours or more: a shelf, a hook, a clamp, a spring
  cyclic     0.2        1           thousands of times: a hinge, a lever, vibration
  Printed plastics. Aluminium: sustained 1; cyclic by its fatigue number.
  A shelf is sustained, however light the load.

Holding: at least one, and together they must stop every movement
  fix(part, ...)     cannot move at all, as if glued. Stiffer than most real mounts.
  rest(part, ...)    pushed against something: can push, cannot pull, no friction. Flat faces.
  screw(part, at=, head=, d=, into=)
                     holds the ring under each head. `at`: frames on the face under the head,
                     +Z out of the part. `into=` also rests the part on what it is screwed to.
  - Bolted to a wall: screw with `into=`. A fix over the whole back face looks stronger than
    the real thing.
  - screw without `into=` has no wall behind the part. Where the part presses on the wall (the
    lower screw of a hook) the screw head must hold it back instead: a hot spot that is not
    there, and a real one behind the plate that is missed. `check` warns when this happens.
    Use it to explore, 5 to 15 times faster (in one trial 17 to 60 s against 220 to 550 s), and
    read the verdict from a second loads() with into=.
  - Standing on a table: rest, plus something that stops it sliding.

Loading
  force(part, [x, y, z], ...)    newtons in total, spread over the surface.
                                 weight_of(kg=2) = 19.6
  pressure(part, 0.2, ...)       MPa on the surface, square to it, pushing into the part:
                                 water, air, a clamp. 1 bar is 0.1
  torque(part, [x, y, z], ...)   N mm about that direction, without pushing anywhere: a hand
                                 on a knob. 1 N m is 1000
  gravity()                      the part's own weight

Which surface: exactly one of
  in=[[x,y,z], [x,y,z]]     the surface inside a box; a flat box on a face is fine
  on="Wall"                 where the part is within 0.05 mm of the other part, on every side
  at=point or frame, d=8    the surface within d/2 of the point; a list: each one must hit
  No surface there is an error with the line. Spread a force over the area that really
  carries it: a load on a point makes a false peak.

The three usual questions, as in designs/solver-examples/sensor-arm.reopenscad: an arm with
a camera (0.3 kg) on its end
  seat = [[95, -8, 16], [120, 8, 16]];                       // where the camera stands
  check(bend("Arm", setup="camera", in=seat) <= 1, "camera tilts by less than 1 degree");
  check(stress("Arm", setup="camera") <= 0.4 * petg.S / 2, "stress is below half of what lasts");
  check(deflection("Arm", setup="camera") <= 2, "camera drops by less than 2 mm");
  check(safety("Arm", setup="camera") >= 2, "the arm holds twice the camera");
  $ reopenscad check sensor-arm.reopenscad --all
    pass  camera tilts by less than 1 degree: bend 0.37 ± 0.03 <= 1 (sustained, ...)
    pass  stress is below half of what lasts: stress 1.0 ± 0.3 <= 6.8 (estimated, ...)
    pass  camera drops by less than 2 mm: deflection 0.54 ± 0.04 <= 2 (sustained, ...)
    pass  the arm holds twice the camera: safety 13 ± 3 >= 2 (estimated, factor 2, ...), along layers
  Bending is an angle, in degrees. A stress limit is yours to choose; safety knows the layers
  and the duration, so prefer it. pressure-cap.reopenscad there has a pressure and a torque.

Show it: the showcase animation lets the part bend under its main load, ten times enlarged:
  `shot(sim="shelf", exaggerate=0); shot(3, exaggerate=10);` (`guide parts`, Animated views).
  As a picture: `render FILE --field strength --setup shelf` (also ten times; --exaggerate 0
  leaves the shape as drawn).

Functions: in checks, measurement files, `measure`
  safety(part, setup)                      strength / stress at the worst place
  deflection(part, setup, in=, along=)     largest movement, mm; in a box; in one direction
  displacement(part, at, setup)            how one point of the surface moves, [dx, dy, dz]
  bend(part, setup, in=, from=)            degrees the surface in box in= turns, against the
                                           surface in box from= (left out: against its start)
  stress(part, setup, at=, in=)            von Mises, MPa: the largest, in a box, or at a point
  reaction(part, setup, at=)               force of the supports on the part, N; at= takes the
                                           nearest one: the pull on one screw
  mass(part)                               g; needs no loads()
  $ reopenscad measure wall-arm.reopenscad 'reaction("Arm", setup="shelf", at=[8, 0, 22])'
  reaction("Arm", setup="shelf", at=[8, 0, 22]) = [-67 ± 5, 0 ± 5, 2 ± 5]
  Every number there has its own band, and a condition must hold for all of them together.
  A check that reads a setup runs in the setup's state: gap() in it measures the parts there.
  Worst of several setups:
    check(min([for (s = ["shelf", "lean"]) safety("Arm", setup=s)]) >= 2, "holds in all");

How it would fail, as named in the report
  between layers   pulled apart or sheared across the layers: turn it with print=
  along layers     the plastic itself tears: thicken, round the corner, more walls
  crushing         pressed together across the layers
  screw seat       the head pulls through: larger head, washer, thicker seat
  yield            a material without layers starts to bend for good
  A check that fails adds "what helps". At the surface next to a screw head a washer (larger
  head=) or more walls help more than a thicker plate: one trial went from 7 to 12 mm without
  effect, then a 9 mm washer and a fourth wall did it. If one change does nothing, change
  something else.
  Stress near supports, force and torque patches is not judged, because it is a product of
  how the load is drawn: within 2 cubes or 2 line widths, whichever is more (0.84 mm with 0.42
  lines). Pressure surfaces are judged. A note says what it would read there: that number falls with
  every finer grid, so it is no verdict. To be sure of the mount, divide by hand: force on the
  screw over the ring under its head (8 mm head, 4.5 mm hole: 34 mm2) against the strength of the
  plastic across the layers. If that is close, model the mount: washer, boss, radius.
  A coarse $grid makes that zone larger, and it can hide the foot of a screw boss, often the
  weakest place. Explore coarse, then confirm once with a $grid under a third of the thinnest
  wall there.
