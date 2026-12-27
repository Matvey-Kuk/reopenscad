Reverse engineering: from a scan to a design

A scan is evidence, not geometry. It is shown and measured, never cut or unioned.
Work in this order; each step is one command.

Before you start
  - Ask the person what precision they need: it decides how much to measure and when to stop.
  - Plan the features (main body, walls, ribs, holes, details), then do one at a time: model,
    compare, correct. Do not wait for approval between features.
  - Keep your context small: a few targeted measurements, never a dump of coordinates.
    `--in BOX` limits a command to one feature.

1. Read the file
  $ reopenscad scan vat.stl
  Size, holes, how much is open edge, a proposed pose, and the planes and round features it
  found, each as a line you can paste. The original file is not changed; a welded copy is
  kept in .cache/scans. Holes stay open: nothing is filled in.

2. Confirm the pose with the person before fitting anything
  Ask which side of the object was scanned and which face it stands on. If the proposed pose
  is unclear, have them pin three or more points that should be level, then:
  $ reopenscad scan vat.stl --level '[[x,y,z],[x,y,z],[x,y,z]]'
  The answer ends with the line to paste, and how to compare:
    use       part("Scan", ref=true) show(scan("vat.stl", rotate=[...], move=[...]));
  `scan(file, rotate=, move=)` turns about the origin (X, then Y, then Z) and then moves.

3. Put the scan in the design
  raw = scan("vat.stl", rotate=[0.4, 0, 91.2], move=[-12.1, 3, 0]);
  part("Scan", ref=true) show(raw);
  `ref=true`: never exported, never collides. Every later command now sees the posed scan as
  the part `Scan`. A bare `vat.stl` on a command line is the file in its own coordinates,
  before this pose.

4. Look before measuring
  $ reopenscad render vat.reopenscad --part Scan --cut z=0:5:80 -o sections.png
  $ reopenscad render vat.reopenscad --part Scan --height -o heights.png
  A sheet of sections and a height map show walls, steps, ribs and what the scan lacks.

5. Measure each dimension at several places, in the measurement file
  vat.measure.reopenscad (see `reopenscad guide measure`):
    for (z = [5, 15, 28]) row(str("width at z=", z), scan=fit_rrect(raw, z=z).size[0], model=fit_rrect("Vat", z=z).size[0]);
  $ reopenscad measure vat.reopenscad
  Round to the likely design intent (59.97 is 60) and write the value into the design as a
  variable. Keep the measurement as a check, so it is tested on every run:
    check(abs(fit_rrect(raw, z=15).size[0] - width) < 0.2, "width follows the scan");
  Fits: fit_line, fit_plane, fit_circle, fit_cylinder (cone=true gives the draft angle),
  fit_rrect (corner radius, inner or outer wall), fit_poly, fit_patch. Each returns `.rms`
  and `.coverage`: read them. A fit that scatters too much is unknown, never a guess.

6. Model one feature at a time, and compare inside a box around it
  $ reopenscad compare vat.reopenscad#Vat vat.reopenscad#Scan --in '[[0,0,0],[40,40,90]]'
  $ reopenscad render vat.reopenscad --cut y=20 -o y20.png            # model and scan in one section
  $ reopenscad render vat.reopenscad#Vat vat.reopenscad#Scan --diff --range 0.5 -o diff.png
  `--range` fixes the colour scale, so two pictures can be compared. `render --diff` and
  `compare` print the same numbers for the same pair.

7. Read the worst places, not only the percentile
  `compare` lists the worst regions with their place, area and size, and the model surface
  the scan does not cover. p95 can be small while a whole rib is missing: a missing rib is
  a region, or uncovered surface. In a check:
    check(deviation("Vat", raw) < 0.3, "model follows the scan");
    check(deviation("Vat", raw, p=100, in=[[0,0,0],[40,40,90]]) < 0.6, "this corner too");

8. Final quality pass, once the main shape is done
  Walk through every feature, even the ones that look simple. Section every corner and curve
  with the smallest `--in` box that holds it, and look for the small things: chamfers,
  fillets, draft, ornament, symmetry, round shapes. This is the one step to measure a lot;
  small boxes keep each answer short.
  $ reopenscad render vat.reopenscad --view 35,20 -o a.png           # and from other sides
  Look from several directions, so you do not tune the model for one view.
  If you can run sub-agents, give each a different region of the model to inspect alone.

9. Ask, and keep working
  Ask the person about gaps in the scan and shapes you cannot explain; go on with the rest
  meanwhile. If something looks off to them, have them pin a comment on the model in the
  viewer and read it with `reopenscad comments vat.reopenscad`.

10. Finish
  Keep the scan in the design as the `ref` part, so its checks run on every build; it is
  never exported. Render once more to confirm what the person will see.

Rules
  - A model that builds and passes as a solid says nothing about matching the object: only
    the comparison with the scan does.
  - Never invent surface across a hole in the scan. Ask the person what is there.
  - A scan is not a solid. On the part `Scan`: gap() works and other parts can travel()
    against it; volume, overlap and thickness answer unknown. Measure a wall as the distance
    between two fits (outer and inner fit_rrect, two fit_planes).
  - Unknown is an answer: say what could not be measured and why. Do not reach for Python.
  - Show the scan in light grey and the model in a strong colour (show() already does).
