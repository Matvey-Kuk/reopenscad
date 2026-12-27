What this build can do

Commands that work: check, info, measure, members, render, scan, compare, export (STL,
3MF, GLB, STEP), open, comments, guide.
measure FILE --with @REV shows the same table for a git revision, with the change.
check FILE --printer NAME tests every part, or every piece of a split part, against the bed
of a printer profile of an installed slicer (Bambu Studio, OrcaSlicer, PrusaSlicer);
--slice confirms by running the slicer. `check --printer list` shows the names with their
sizes. A bed can be given by its size instead (`--printer 256x256x256`); an unknown name,
or a name without an installed slicer, is an error: no bed size is ever guessed.

Shapes that build
  2D: square, circle, ellipse, sector, ngon, slot, band, polygon, offset, text, projection
  3D: cube, sphere, torus, cylinder, tube, capsule, wedge, polyhedron, half, thread,
  pipe, strut, patch, loft
  linear_extrude, rotate_extrude, sweep, wrap, shell, union, difference, intersection,
  hull, blend, minkowski, translate, rotate, scale, mirror, multmatrix, place, attach, color
  import: STL, OBJ, 3MF, SVG, DXF
  parts, joints, states, print pose
  `reopenscad guide reference` lists every name with its arguments.

  shell(wall, open=) hollows one linear_extrude or one loft (transforms in between are
  fine). Anything else is an error: hollowing it isn't reliable.
  A twisted linear_extrude or an imported mesh whose surface passes through itself fails
  the build with the place.

  split(part, at=, pins=, fit=, print=) cuts a part into pieces `NAME 1`, `NAME 2` with
  pins and holes. Checks see the whole part; export, info and --printer see the pieces.
  If the cut face has no room for the pins, the build fails.

Measurements that work: bounds, volume, area, overlap, overlaps, gap, travel, thickness, overhang,
edges, textmetrics.
  gap(a, b, rotate=, about=) turns `a` about `about` (a point or a frame); without it,
  about the centre of its bounding box.
  travel(part, path, turn=, about=) screws about the line along the path through `about`;
  without it, through the centre of the part's bounding box. Every other shown solid
  part can block the move.
  overhang(part, angle=) is measured in print pose; the limit is $overhang, or 45.
  Bridges up to $bridge (10 mm), round holes up to $hole (5 mm) and specks do not count.
  edges(part) gives a list of records: position, length, angle, convex, closed.
Strength and bending: material(), loads() with fix, rest, screw, force, pressure,
torque, gravity; safety, deflection, displacement, bend, stress, reaction, mass (`guide solvers`).
  One part of one material at a time, small movements. The print model has not been tested
  against real prints.
Lightening: lighten() with keep, clear; saved, thinnest, density; the lighter shape in checks,
export, render and viewer (`guide lighten`). With within() the shape is only suggested and you
draw over it: members, covers, excess, render --over (`guide drawover`). Unvalidated against physical tests.
Airflow: flow() with fan, inlet, outlet, wind, gate, probe, heat, ignore, gravity; flow_rate,
fan_pressure, pressure_drop, speed, velocity, direction, max_speed, min_speed, temperature,
max_temperature, drag, lift, air_force; render --flow (`guide airflow`).
  Estimates with wide bands, unvalidated against physical tests. Forces on rounded bodies are
  unknown. No radiation, no fan swirl, no gap between touching parts.
Scans: scan(), show(), section, points, ray, heights, fit_line, fit_plane, fit_circle,
fit_cylinder, fit_rrect, fit_corner, fit_poly, fit_patch and deviation all work, in a design's checks,
in a measurement file and on the command line.
  A scan is an open surface, not a solid. On a part made with show(scan(...)):
  gap() works, and other parts can travel() against it; volume, overlap and thickness
  answer unknown ("a scan is not a solid"), and a scan cannot be the part that travels.
  Also: features(of, in=, kind=) lists holes, posts, planes and rounds as records;
  profile(of, from, to, step=) samples the surface along a line; deviation(..., beyond=)
  adds the share of the scan further off than a threshold; bodies(part), overhangs(part).
  fit_corner(of, z=, in=) fits one rounded corner inside a box.

Viewer: `open` serves the 3D page, with a deviation heatmap of a shown scan against the parts.
render --print lays out parts, and the pieces of a split part, exactly as export places them.
check -D name=a:step:b runs the values in parallel on one cache; its table lists one row
per value, then only the checks that fail or change. --timings names the slowest checks.
check --all lists every check with its measured value; check --also adds statements to
the design for one run. measure EXPR prints where the value was measured.
A part made of several separate bodies gets a note in check and info.
A failing overhang check says how the part lies and lists its largest regions with place, size,
angle and height; --all lists up to 32. Nothing changes a part to make it printable.
