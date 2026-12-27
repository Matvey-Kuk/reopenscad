# ReOpenSCAD

![Describe a part. Your agent builds it with the reopenscad commands. You watch it in your browser, on the ReOpenSCAD server on your computer. Screenshots from the viewer: a hand-cranked fan with a 5:1 gearbox, the strength simulation and the lightened shape of its crank arm, and the air drawn through its duct.](docs/hero-b.png)

A local CAD tool for people who design with an AI agent.

You describe a part. The agent writes it as code, builds it and checks it from the command line. You watch the model in a browser and pin comments to it.

It is for printable, mechanical parts: cases, lids, brackets, threads, and parts rebuilt from a 3D scan.


## How to install

Copy this prompt and give it to your agent:

```
Install ReOpenSCAD on this machine. This needs a coding agent that runs commands on my own
computer. If you run code in a virtual machine, a cloud session or a sandbox (as chat and
Cowork in the Claude app do), stop and tell me so instead of installing.

1. Make sure git and Rust (cargo) are installed. If cargo is missing, install Rust from https://rustup.rs.
2. Clone the repo: git clone https://github.com/Matvey-Kuk/reopenscad ~/.reopenscad
   If ~/.reopenscad already exists, run git pull in it instead.
3. Build and install the binary: cargo install --path ~/.reopenscad/crates/cli --locked
4. Check that `reopenscad` runs from any folder. If it is not found, add ~/.cargo/bin to PATH
   in my shell profile.
5. Run `reopenscad guide` and read it. From now on, use reopenscad for every CAD task I give you.
```


## Principles

- **The file is the design.** Plain text on your disk, versioned with git. No accounts, no uploads, no database.
- **The CLI is the agent's interface.** It works without the server, and its output is short enough to read.
- **Checked, not assumed.** Clearances, walls and scan accuracy are measured on the finished mesh. A nominal 0.35 mm gap can be half that once curves become facets.
- **No outside tools.** An agent never needs Python or a geometry library to design, measure or check a part. If something can't be computed, the agent says so, and that is a gap to fix here.

## Example

```reopenscad
// Requirements: plug-in lid for the sensor case, PETG, 0.4 mm nozzle.
// Decisions: 0.3 mm gap, because 0.2 mm was too tight in the first print.

wall = 2;
fit  = 0.3;
size = [80, 50, 30];

module case() difference() {
    cube(size);
    translate([wall, wall, wall]) cube([size.x - 2*wall, size.y - 2*wall, size.z]);
}

module lid() {
    translate([0, 0, size.z]) cube([size.x, size.y, wall]);
    translate([wall + fit, wall + fit, size.z - 4])
        cube([size.x - 2*(wall + fit), size.y - 2*(wall + fit), 4]);
}

part("Case") case();
part("Lid", print=[180, 0, 0]) lid();

check(travel("Lid", [0, 0, 20]) >= 20, "lid lifts off");
check(thickness("Case") >= 1.6, "walls are printable");
```

```
$ reopenscad check case.reopenscad
PASS  2 parts, 2 of 2 checks passed, 0.1 s
```

## Files

| File | Holds |
|---|---|
| `name.reopenscad` | The design |
| `name.measure.reopenscad` | Repeatable measurements of it |
| `name.comments.json` | Comments pinned in the viewer |

`include`, `use` and `import` read normal relative paths. `import` supports STL, 3MF, OBJ, SVG and DXF. A design starts with a comment giving its requirements and decisions, so a new agent can continue from the file alone.

## Language

The syntax follows OpenSCAD, which agents and many people already know. It is not compatible with `.scad` files. Units are millimetres and degrees, and Z points up.

### Basics

| | |
|---|---|
| Values | numbers, strings, `true`/`false`, lists, ranges `[start:step:end]`, records (`fit.rms`), functions, outlines, frames, `undef` |
| Definitions | `name = value;`, `function f(x, k=2) = ...;`, `module m(x) { ... }`, `component c(x) { ... }`, `children()` |
| Control | `if`/`else`, `for`, `let`, `a ? b : c`, list comprehensions, recursion |
| Files | `include <file>` brings in everything; `use <file>` only modules, functions and components |
| Output | `echo(...)`, `assert(condition, "message")` |

- A name is assigned once per scope.
- Unknown names, wrong arguments, mismatched types and out-of-range indexes are errors.
- If a design defines a module or function with a built-in name, the design's version wins.

### Shapes

Sizes that take `r=` or `chamfer=` round or bevel their edges, so simple parts need no extra work.

| 2D | |
|---|---|
| `square(size, r=, chamfer=)` | Rectangle, with one value or one per corner |
| `circle`, `ellipse`, `sector(d, angle)` | |
| `ngon(n, d=)` or `ngon(n, flats=)` | Regular polygon, such as a nut pocket |
| `slot(from, to, d)` | Rounded slot |
| `band(outline, a, b)` | Ring between two offsets of an outline, for grooves, lips and gaskets |
| `polygon`, `text`, `offset`, `projection` | |

| 3D | |
|---|---|
| `cube(size, r=, chamfer=)`, `sphere`, `torus` | |
| `cylinder(h, d, r=, chamfer=)` | Also cones, or `cylinder(from=, to=, d=)` between two points |
| `tube(h, d, wall)`, `capsule(from, to, d)`, `wedge(size)` | |
| `thread(d, pitch, h, fit=)` | Screw thread; `internal=true` for the hole |
| `pipe(points, d, wall=, bend=)` | Round bar or tube with bent corners |
| `strut(points, d, wide=, across=)` | Organic bar or rib along a smooth curve, thickness per point |
| `patch(grid, thickness)` | Smooth freeform surface through a grid of points |
| `half(frame)` | Everything below a plane. Only for cutting or intersecting. |
| `polyhedron` | Last resort |

| From 2D to 3D | |
|---|---|
| `linear_extrude(h, chamfer=[bottom, top])`, or `fillet=` | Treats the rims, including inside corners |
| `rotate_extrude(angle)` | |
| `loft([[z, outline], ...], smooth=)` | Joins outlines at different heights. A frame instead of `z` tilts a section. |
| `sweep(path) profile();` | Keeps the profile perpendicular to the path, without twist. `helix(d, pitch, turns)` is a ready-made path. |
| `wrap(d)` | Bends flat geometry around a cylinder, for labels and grips |

| Combine and move | |
|---|---|
| `union`, `difference`, `intersection`, `hull`, `minkowski` | |
| `translate`, `rotate`, `scale`, `multmatrix`, `mirror(v, copy=)` | |
| `blend(r)` | A union with every inner corner between its children rounded |
| `shell(wall, open="top")` | Hollows an extrusion or a loft. Any other shape is an error, because hollowing it isn't reliable. |
| `color` | |

- `$fe` is the largest allowed curve error in mm (default 0.02). `$fn` sets an exact segment count instead.
- 2D and 3D shapes can't be mixed in one operation. A sweep or pipe that crosses itself is an error.
- `text` uses system fonts and any script. `textmetrics` returns its size.

There is no general `fillet(edge)`. Mesh edges have no stable identity after a boolean, so a fillet could jump to another edge after a small change.

`use <std>` adds modules written in the language itself: holes with fit presets, matching lips and grooves for lids, gears, knurls and honeycombs.

### Outlines

```scad
side = outline([
    [0, 0],
    corner([80, 0], r=6),
    corner([80, 30], chamfer=2),
    arc(through=[40, 42], to=[0, 30])
]);
linear_extrude(4) polygon(side);
```

- An outline is a value. It works in `polygon`, `band`, `loft` and, with `closed=false`, as a path for `sweep`.
- `loft` matches outlines corner to corner. Plain point lists must have equal counts and are joined in order.
- `tangent(circle, circle)` and `intersect(line, line)` return the points that would otherwise need trigonometry. `spline(points)` gives a smooth curve.

### Frames

A frame is a position and an orientation. Anything that needs a location takes one, or a list of them.

```scad
corners = grid([2, 2], [70, 40]);        // four frames, centred
place(corners) cylinder(h=6, d=5);       // four copies
```

- `frame(origin, rotate)` makes one. `grid`, `around(n, d)` and `along(path, n)` return lists.
- `place(f)` puts geometry there. `apply(f, point)` converts a point.
- `attach(a, to=b)` moves geometry so that its frame `a` lands on frame `b`.

### Components

A component bundles dimensions, frames and shapes. Everything it defines can be read from outside:

```scad
component hinge(width, d=5) {
    axis = frame([0, 0, d], [0, 90, 0]);
    pin_d = d - 0.4;
    module leaf() { ... }
    module pin()  { ... }
}

h = hinge(40);
place(rim) h.leaf();
echo(h.pin_d);
```

Other parts attach to `h.axis`, not to a copied number. Frames come from parameters, never from built geometry, so nothing becomes circular.

### Parts

```scad
part("Lid", print=[180, 0, 0]) lid();
part("Sensor", ref=true) sensor();      // checked against, never exported
```

- Names are unique; in a loop, use `str("Clip ", i)`. Parts can sit in modules, loops and transforms, but not inside a boolean or another part.
- Geometry outside any part is an error once a file uses `part`. A file with no parts is one part.
- `print` rotates the part for printing, then drops it onto the bed.

### Joints

One joint describes everything a connection does to the parts it touches:

```scad
joint("Lid screws", at=corners) {
    add("Case") cylinder(h=12, d=8);
    cut("Case") thread(d=3, pitch=0.5, h=10, internal=true);
    cut("Lid")  translate([0, 0, 12]) cylinder(h=5, d=3.4);
}
```

Move `corners` and the boss, thread and hole move together.

- A finished part is its own geometry, plus everything joints add, minus everything they cut. The order of joints doesn't matter.
- Joints use assembly coordinates and apply before any state moves a part.
- Naming a missing part or a `ref` part is an error.

### States

A state is another arrangement of the same parts:

```scad
state("open")  move("Lid", around=h.axis, angle=110);
state("apart") { move("Lid", [0, 0, 40]); hide("Sensor"); }

check(gap("Lid", "Case") >= 0.2, "opens freely", state="open");
```

- Without a state, parts are in the `assembled` one. Checks use it unless they name another.
- `check(overlaps() == 0, "nothing overlaps")` tests every pair of parts in every state.
- Assembly order is checked the same way: hide the parts that aren't fitted yet, then test `travel`.

### Splitting

```scad
split("Body", at=frame([0, 0, 0], [0, 90, 0]), pins=2, fit=0.2,
      print=[[0, 90, 0], [0, -90, 0]]);
```

This cuts a part along a frame's XY plane, or several, and adds alignment pins and holes. Pieces are named `Body 1` and `Body 2`. They are exported and tested against the printer separately, while assembly checks still see the whole body. If the cut face has no room for the pins, the build fails.

### Checks

`check(condition, "message", state=)` saves its expression and the variables in scope, then evaluates it once the whole assembly is built. These functions work only in checks, in measurement files and on the command line:

| Function | Result |
|---|---|
| `gap(a, b, move=, rotate=)` | Smallest distance in mm; 0 if they touch or overlap. Optionally shifts `a` first, to test play. |
| `overlap(a, b)` | Shared volume in mm³ |
| `overlaps(parts=, except=)` | How many pairs of parts share volume, over every state |
| `travel(part, path, turn=)` | Distance the part moves along the path before it hits another part. Touching is not a hit. `turn` adds rotation in degrees per mm, for threads. |
| `travel(part, around=, angle=)` | The same for a hinge, in degrees |
| `thickness(part)` | Thinnest wall in mm, sampled at a stated spacing. Sharp edges are not walls. For a 2D shape, the thinnest stroke. |
| `overhang(part)` | Unsupported area in print pose, in mm² |
| `edges(part, angle=60)` | Edges sharper than the angle, with position and length |
| `deviation(parts, scan, p=95, in=box)` | Distance from scan to model in mm, at percentile `p`. Model areas the scan doesn't cover are listed separately. |
| `bounds`, `volume`, `area` | Of a part |

- A result is **pass**, **fail** or **unknown**. Unknown means the measurement couldn't be made, for example because the scan file is missing. It never counts as a pass.
- Only the checks written in the file are run; none is added. `overlaps(except=["Gasket", "Lid"]) == 0` leaves out a pair that is meant to be squeezed.
- Built geometry can't feed back into dimensions, because that would be circular. To find a good value, try a range from the command line.

### Scans

A scan doesn't change during a build, so a design can measure it:

```scad
raw  = scan("vat.stl", rotate=[0.4, 0, 91.2], move=[-12.1, 3, 0]);  // rotate, then move
post = fit_circle(raw, z=40, in=[[105, 80], [135, 110]]);

post_d = 23.4;                                    // the design intent
check(abs(post_d - post.d) <= 0.1, "post diameter");

part("Scan", ref=true) show(raw);
```

The dimension stays a readable number, and the check ties it to the evidence.

| | |
|---|---|
| Raw data | `section` (outlines), `points`, `ray` (every hit, with surface direction), `heights` (a grid) |
| Fits | `fit_line`, `fit_plane`, `fit_circle`, `fit_cylinder`, `fit_rrect` (size, corner radius, centre), `fit_poly`, `fit_patch` (a grid for `patch`) |

- Fits take a scan or a list of points, ignore outliers, and return a record that includes `.rms` and `.coverage`.
- `in=` limits a query to a box.
- In checks and measurement files, queries also accept a part name, so one feature can be measured the same way on the scan and on the model.
- If a fit fails or the scan is missing, checks that use the value are unknown. Geometry that uses it fails to build.
- A scan is never a solid. It can be shown and measured, but not used in a boolean.

### Maths

- **Numbers and vectors:** `abs`, `min`, `max`, `round`, `floor`, `ceil`, `sqrt`, `pow`, `exp`, `ln`, trigonometry, `norm`, `cross`, matrix products.
- **Lists and text:** `len`, `concat`, `sort`, `sum`, `lookup`, `search`, `str`.
- **Statistics:** `median`, `mean`, `percentile`, `stddev`, `histogram`.
- **Solving:** `solve` for linear equations and least squares, `minimize(function, start)` for the rest.

### Measurement files

A measurement file uses the same language, but prints a table instead of building geometry. It sees the design's variables and can query both scans and finished parts.

```scad
// vat.measure.reopenscad
function width(t, z) = median([for (y = [-80:10:80])
    let (h = ray(t, [-200, y, z], [1, 0, 0])) if (len(h) > 1) h[len(h)-1].x - h[0].x]);

for (z = [5, 15, 28])
    row(str("body width at z=", z), scan=width(raw, z), model=width("Vat", z));
```

`reopenscad measure vat.reopenscad` runs it and adds a difference column. It can be rerun after every change.

## CLI

No command edits the design. The agent does that with its own tools.

| Command | Purpose |
|---|---|
| `check FILE` | Build, validate, find collisions, run checks. The main loop. |
| `info FILE` | Parts, joints, states, parameters, and modules with line numbers |
| `measure FILE [EXPR...]` | Run the design's measurement file, or evaluate the given expressions |
| `render FILE...` | PNG. By default one sheet: isometric, top, front and right, with axes and scale. Also sections, height maps, difference maps, and several models overlaid. |
| `scan FILE.stl` | Report size, holes and coverage; propose a pose, or level it on surfaces you choose; list planes, cylinders and axes as ready-to-paste code |
| `compare A B` | Signed deviation, worst places first |
| `export FILE -o OUT` | STL, 3MF, GLB or STEP, in print pose. STEP has true flat faces, but curves stay faceted. |
| `open [FILE]` | Start the viewer |
| `comments FILE` | List, answer and resolve pinned comments |
| `guide [TOPIC]` | Short language reference and workflows, written for agents |

```sh
reopenscad check   case.reopenscad -D wall=2.4               # try a value
reopenscad check   case.reopenscad -D fit=0.1:0.05:0.5       # try a range, get a table of margins
reopenscad check   case.reopenscad --expr 'lid();'           # build only this; skip the file's checks
reopenscad measure case.reopenscad 'gap("Case", "Lid")' 'thickness("Lid")'
reopenscad measure vat.reopenscad --with @HEAD~1             # same table, before and after
reopenscad render  case.reopenscad --part Lid --view top --cut z=28 -o lid.png
reopenscad render  case.reopenscad --at "lid lifts off"      # frame a check
reopenscad render  vat.stl --cut z=0:5:80                    # sheet of sections
reopenscad render  vat.reopenscad vat.stl --cut y=20         # model and scan overlaid
reopenscad compare vat.reopenscad#Vat vat.stl --in '[[0,0,0],[40,40,90]]'
```

**Addresses.** `case.reopenscad#Lid` is one part. `case.reopenscad@HEAD~1` is a git revision.

**Output**

```
$ reopenscad check case.reopenscad -D wall=1.2
FAIL  2 parts, 1 of 2 checks passed, 0.1 s
  fail  walls are printable: thickness 1.2 < 1.6 at [0.6, 25.0, 15.0]   case.reopenscad:23
```

- The answer comes first. Repeated warnings are merged, and shortened lists say how much was left out.
- Errors give the source line and, where possible, a point in mm.
- `--json` is always complete and keeps stable field names. Results go to stdout, progress and diagnostics to stderr.
- `--part` limits what is shown or exported, and `--state open` picks the arrangement shown. Checks always see the whole assembly.
- `export` refuses to write if a check fails or is unknown, unless given `--force`. An invalid mesh is never written.
- Exit codes: 0 pass, 1 a check failed or is unknown, 2 the design did not build, 3 bad usage. A file without checks passes if it builds.

## Reverse engineering

1. Run `scan`. It welds duplicate vertices and drops broken triangles in a cached copy. The original file is not changed, and holes stay open.
2. **Confirm the pose and coverage with the person before fitting.** Ask which part of the object was scanned. If the pose is unclear, ask them to pin points that should be level.
3. Look at section sheets and height maps.
4. Measure each dimension at several places, in the measurement file. Round to the likely design intent, and keep the measurement in a check.
5. Model one feature at a time, comparing within a box around it.
6. Read the worst deviations, not only the percentile, which can hide a missing rib.

Never invent surface across a hole in the scan; ask about it. Show the scan in light grey and the model in a strong colour.

## Viewer

`reopenscad open` serves a page on `127.0.0.1`. It watches the files and redraws after each save, so what you see is always the design on disk, never an agent's experiment.

- Parts list, states, section cut, measuring, deviation heatmap.
- Check results, each linked to its place on the model.
- Comments pinned to a point on the model. The agent reads them with `comments`.
- If a save doesn't build, the last good model stays, clearly marked as out of date.
- No code editor and no parameter panel.

The server checks `Host` and `Origin`, and serves only files the open design uses.

## Printing

`check --printer NAME` tests that every part, or every piece of a split part, fits the bed in print pose. Profiles come from the installed slicer and use the area it really accepts, which can be smaller than advertised. `--slice` confirms by running the slicer.

## Engine

One Rust binary with the viewer built in. The geometry engine is our own: no Manifold, CGAL or OpenSCAD code. No database, no async runtime, no frontend build step.

**Solids** are indexed triangle meshes. Neighbouring triangles share vertices, so they can't drift apart. Every triangle remembers the source line it came from.

**Booleans**
- Whether a point is above, below or on a plane is decided exactly, using higher precision only when `f64` is too close to call. Rounding can move a new vertex slightly, but can't change how faces connect.
- Touching and coincident faces always resolve by the same rule, so a design never needs a small offset to work.
- Every result must be closed, consistently oriented and have a plausible volume. Otherwise the build fails, naming both operands, their source lines, and the joint if there is one.

**Imported meshes and `polyhedron`** must be closed. Otherwise the build fails and names the open edges.

**Measuring.** Lists of numbers are stored compactly, and queries, statistics and fits run in Rust, so measurements can handle millions of points.

## License

GNU General Public License, version 3 or later: see [`LICENSE`](LICENSE). The bundled fonts keep their own license: see [`crates/shapes/fonts`](crates/shapes/fonts/).
