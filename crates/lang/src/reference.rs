//! The language reference, generated from the same tables the evaluator checks arguments
//! against. Signatures (names, order, defaults) come from the tables; only the one-line
//! descriptions are written here, and a test fails when one is missing.

use crate::funcs;
use crate::host::{Avail, HOST_FUNCTIONS};
use crate::table::{Builtin, Class, Def, Kids, Out, P, BUILTINS};
use crate::value::fmt_num;

/// One line about a builtin module, a value function, a measuring function or a language
/// construct: what it does, units and defaults that the signature does not show.
///
/// Names of the standard library answer too (`screw`, `hinge`, `screw.bolt`, or `bolt` alone),
/// with several lines: fields, members and an example. `std` lists the whole library.
pub fn help(name: &str) -> Option<&'static str> {
    if shared(name) {
        return crate::stdlib::std_help(name);
    }
    builtin_help(name).or_else(|| crate::stdlib::std_help(name))
}

/// A name that is both a statement of a setup and in the standard library: `screw`.
/// [`help`] and [`signature`] answer for the library, [`setup_statement`] for the statement.
fn shared(name: &str) -> bool {
    crate::table::is_setup_statement(name) && crate::stdlib::std_kind(name).is_some()
}

/// Signature and help of the setup statement that shares its name with the standard library.
pub fn setup_statement(name: &str) -> Option<(String, &'static str)> {
    if !shared(name) {
        return None;
    }
    Some((builtin_signature(name)?, builtin_help(name)?))
}

fn builtin_help(name: &str) -> Option<&'static str> {
    Some(match name {
        // ---- 2D shapes ----
        "square" => "Rectangle from the origin into +X +Y; a number makes a square. `r`/`chamfer` treat the corners: one value, or four counter-clockwise from the origin corner. mm.",
        "circle" => "Circle centred on the origin. Give `d` (diameter) or `r` (radius), mm; without either r = 1.",
        "ellipse" => "Ellipse centred on the origin; `d=[dx, dy]` diameters or `r=[rx, ry]` radii, mm.",
        "sector" => "Pie slice of a circle of diameter `d` (or radius `r`), `angle` degrees counter-clockwise from `start` degrees.",
        "ngon" => "Regular polygon with `n` corners, first corner on +X. Size by `d` (across corners) or `flats` (across flats, the wrench size of a nut). `r` rounds the corners.",
        "slot" => "Rounded slot (stadium) of width `d` between two centre points, mm.",
        "band" => "Draws the ring between two offsets `a` and `b` of a closed outline (negative is inside), for grooves, lips and gaskets; mm. The outline is points or an outline() value. It is a shape of its own, written as a statement like square(): `linear_extrude(2) band(rim, -1, -3);`. It returns nothing, so it does not go inside polygon().",
        "polygon" => "Area inside a list of [x, y] points or an outline. `paths` selects point indexes per loop; extra loops are holes.",
        "text" => "Lettering from system fonts, any script. `size` is the height of a capital in mm; `halign` left/center/right, `valign` top/center/baseline/bottom; `spacing` is a factor. Curves follow $fe.",
        "offset" => "Grows (positive) or shrinks (negative) a 2D shape by mm. `r=` rounds the corners, `delta=` keeps them sharp, `delta=` with `chamfer=true` cuts them.",
        "projection" => "Shadow of a solid on the XY plane; `cut=true` takes the slice at z = 0 instead.",
        // ---- 3D shapes ----
        "cube" => "Box from the origin into +X +Y +Z; a number makes a cube. `r` rounds and `chamfer` cuts all edges. mm.",
        "sphere" => "Ball centred on the origin. Give `d` or `r`, mm; without either r = 1.",
        "torus" => "Ring around Z: `d` is the diameter of the ring's centre line, `tube` the diameter of the tube. mm.",
        "cylinder" => "Cylinder standing on the XY plane: `h` and `d`. Cones take `d1` (bottom) and `d2` (top). With `d`, `r` rounds and `chamfer` cuts both rims; `r` alone is the radius, as in OpenSCAD. `from=`/`to=` place it between two points instead of `h`. mm.",
        "tube" => "Hollow cylinder: outer diameter `d`, wall thickness `wall`, height `h`. mm.",
        "capsule" => "Cylinder of diameter `d` with ball ends centred on `from` and `to`. mm.",
        "wedge" => "Ramp: full height `size.z` at x = 0 falling to nothing at x = `size.x`, `size.y` deep. mm.",
        "thread" => "Screw thread standing on the XY plane: major diameter `d`, `pitch` and length `h` in mm. `fit` is the radial clearance (default 0.2; left out means that default). `internal=true` makes the cutter for a threaded hole. `starts` helices, `left=true` for left-hand, `lead_in` = 45 degree entry chamfer as one length or [bottom, top].",
        "pipe" => "Round bar of diameter `d` along a list of points, with corners bent at radius `bend`; `wall` makes it a tube. A pipe that crosses itself is an error. mm.",
        "patch" => "Smooth freeform surface of the given `thickness` through a grid of [x, y, z] points (rows of equal length, at least 2 by 2).",
        "half" => "Everything below the XY plane of a frame (default: below z = 0). Only for cutting in difference() or intersecting.",
        "polyhedron" => "Solid from [x, y, z] points and faces listing point indexes, clockwise seen from outside. Last resort.",
        "import" => "Geometry from a file next to the design: .stl/.3mf/.obj are 3D, .svg/.dxf are 2D.",
        "show" => "Displays a scan as a reference. A scan is never a solid: it cannot be used in a boolean.",
        // ---- 2D to 3D ----
        "linear_extrude" => "Extrudes a 2D shape `h` mm along Z. `chamfer` or `fillet` treat the rims, inside corners included: one value or [bottom, top]. `twist` degrees over the height, `scale` at the top, `center=true` centres on z = 0.",
        "rotate_extrude" => "Spins a 2D shape (drawn at x >= 0; its Y becomes Z) around the Z axis through `angle` degrees.",
        "loft" => "Joins outlines at different heights: `[[z, outline], ...]`, a frame instead of z tilts a section. Outlines match corner to corner; plain point lists need equal counts. `smooth=true` curves through the sections.",
        "sweep" => "Moves a 2D profile along a path of points (or an open outline, or helix()), perpendicular to it and without twist. A sweep that crosses itself is an error.",
        "wrap" => "Bends flat geometry around a cylinder of diameter `d` on the Z axis. X becomes the way around: x = 0 lands at the front ([0, -d/2]), +X runs to the right seen from outside, d*PI is a full turn. Y becomes the height (world Z). Z becomes the distance from the surface, + outward. `wrap(d=40) translate([-3, 5, -0.5]) linear_extrude(1.5) text(\"A\", size=8);` See `guide language`.",
        // ---- combine and move ----
        "union" => "Joins its children into one shape. A block in braces, a for loop and a module body already do this.",
        "difference" => "The first child minus all the others.",
        "intersection" => "What all children share.",
        "strut" => "Organic bar along a smooth curve through `points`, with round ends. `d` is its thickness, one number or one per point. `wide` makes it a rib: that wide along `across`, `d` thick, with edges rounded by `edge` (left out: fully round). For joints, put several in a blend(). mm.",
        "blend" => "All children as one solid, with every inner corner between two of them rounded by a ball of radius `r`. Every solid that a module or a loop inside it puts out counts as a child of its own; wrap them in union() to keep the corners between those sharp. Everything else stays as it is. mm.",
        "hull" => "Convex hull around all children.",
        "minkowski" => "Sweeps the second child around the first: grows a shape by another.",
        "translate" => "Moves by [x, y, z] mm ([x, y] for 2D).",
        "rotate" => "Turns by degrees: one angle about Z (or about the axis `v`), or [x, y, z] angles applied about X, then Y, then Z.",
        "scale" => "Scales by one factor or [x, y, z] factors, about the origin.",
        "multmatrix" => "Applies a 4x4 (or 3x4) matrix.",
        "mirror" => "Mirrors across the plane through the origin with normal `v`. `copy=true` keeps the original too.",
        "shell" => "Hollows one linear_extrude() or loft() (transforms around it are fine), leaving walls `wall` mm thick. `open` is \"top\", \"bottom\", \"both\" or \"none\". Any other shape is an error.",
        "color" => "Colours its children: a CSS name, \"#rrggbb\" or [r, g, b] with parts from 0 to 1; `alpha` from 0 to 1.",
        "place" => "Puts its children at a frame, or one copy at every frame of a list.",
        "attach" => "Moves its children so that their frame `a` lands on frame `to`.",
        // ---- scene ----
        "part" => "Names its children as one part of the assembly. Names are unique. `print=[x, y, z]` is the rotation, in degrees, that lays it on the print bed; `ref=true` marks a part that is checked against but never exported. `material` is what it is made of, for loads(). `hidden=true`: an alternative, only there in states with it in `show=[...]`.",
        "assembly" => "A named group of the parts written in it; assemblies nest. Nothing about the parts changes. move(), hide(), show= of a state, hide= of a shot, mass() and --part take its name for all its parts. Names are unique across parts and assemblies.",
        "joint" => "A connection between parts, at one frame or at every frame of `at` (default: the origin). Holds add() and cut(). Applies in assembly coordinates, before any state moves a part.",
        "add" => "Inside a joint: adds its children to the named part.",
        "cut" => "Inside a joint: cuts its children out of the named part.",
        "state" => "Another arrangement of the same parts, built from move() and hide(); `show` lists parts with hidden=true that are there in it. Without one, parts are in the state \"assembled\". An empty state, `state(\"closed\") { }`, is the assembled arrangement under another name.",
        "move" => "Inside a state: moves a part `by` [x, y, z] mm, or turns it `angle` degrees about the Z axis of the frame `around`.",
        "hide" => "Inside a state: leaves a part out, for example one that is not fitted yet.",
        "lighten" => "Takes away the plastic of `part` that the loads() named in `setup` (one name or a list) do not need: the part becomes the lighter shape, everywhere. `to=0.5` keeps half the volume, `min` is the thinnest member in mm, `max` the thickest (branching struts instead of plates; slow, and only for a small `to`), `symmetry` mirrors about a frame's XY plane, `suggest=true` only shows the shape. See `guide lighten`.",
        "within" => "Inside lighten(): the solid the solver may use. The part is then yours to draw: it is never changed, and the solver's shape is the hidden part \"NAME, suggested\" with its own copy of the loads. See `guide drawover`.",
        "keep" => "Inside lighten(): its children stay solid. What supports and loads touch is kept anyway.",
        "clear" => "Inside lighten(): its children stay empty.",
        "split" => "Cuts a part along the XY plane of each frame in `at`; `pins` alignment pins per connected area of each cut face (0: just cut), holes `fit` mm larger on the radius; `pin_d`, `pin_len` size the pins. Pieces are \"Name 1\", \"Name 2\", ...: the side below a frame's plane (its -Z) first. `print`: one [x, y, z] rotation per piece, else the pose with the least overhang. See `guide split`.",
        "check" => "Records a condition that is evaluated once the whole assembly is built, in the named `state` (default \"assembled\"). The result is pass, fail or unknown.",
        "loads" => "How one part is held and loaded, for safety() and deflection(): fix, rest and screw hold it; force, pressure, torque and gravity load it. `lasting` is required: \"short\", \"sustained\" or \"cyclic\". `state` names the arrangement (default \"assembled\"), `grid` the cell in mm instead of $grid. The part needs a material. Nothing is tested unless a check asks: write safety(...) >= 2 for it. See `guide loads`.",
        "fix" => "Inside loads(): holds a surface so that it cannot move at all, as if glued. The surface: `in` a box, `on` another part (where they touch), or within `d`/2 of `at` (a point or frame).",
        "rest" => "Inside loads(): the surface leans on something rigid that can push but not pull; no friction. The surface: `on` another part, `in` a box, or within `d`/2 of `at`.",
        "screw" => "Inside loads(): holds the ring under each screw head, between hole `d` and `head` diameter. `at`: frames on the face under the head, +Z out of the part. `into` names the part it is screwed to: `part` then also rests on it.",
        "force" => "Inside loads(): newtons in total, [x, y, z], spread evenly over a surface: `in` a box, `on` another part, or within `d`/2 of `at`. weight_of(kg=2) gives newtons.",
        "pressure" => "Inside loads(): MPa pushing on a surface, square to it everywhere; negative pulls. 1 bar is 0.1 MPa. The surface: `in` a box, `on` another part, or within `d`/2 of `at`.",
        "torque" => "Inside loads(): a moment [x, y, z] in N mm that twists a surface about that direction (right-hand rule) with no net force. 1 N m is 1000 N mm. The surface: `in` a box, `on` another part, or within `d`/2 of `at`.",
        "gravity" => "Inside loads(): the loaded part's own weight, along -Z. Inside flow(): warm air rises, along +Z.",
        "flow" => "A box of air for flow_rate(), speed(), temperature(), drag() and the like. fan, inlet or wind move the air; heat with gravity lets warm air rise. Every solid part shown in `state` is a wall. `in` is the box, by default the parts with room around them; its sides are open to still air at `ambient` degrees C. `grid` is the cell size in mm, else $grid. `manual=true`: a plain `check` does not start it, only `check --only NAME` does; a stored result counts as always. See `guide airflow`.",
        "wind" => "Inside flow(): the whole box stands in a stream `v` = [x, y, z] in m/s; for drag() and lift(). 36 km/h is 10 m/s.",
        "fan" => "Inside flow(): blows along +Z of the frame `at`, through a circle `d` (closed `hub` in the middle) or `size=[w, h]`. What it can do, one of: `curve` [[m3/h, Pa], ...] from its data sheet, its ends `free` (m3/h) and `pressure` (Pa), a typical `type=\"40x10\"`, or a fixed `rate` in m3/h.",
        "inlet" => "Inside flow(): air is fed in here along +Z of the frame `at`, `rate` in m3/h or `speed` in m/s, through a circle `d` or `size=[w, h]`.",
        "outlet" => "Inside flow(): air can leave (or enter) here to still air outside; a circle `d` or `size=[w, h]` at the frame `at`, +Z out. Needed only where the box has a wall; its sides are open anyway.",
        "gate" => "Inside flow(): a surface that only measures: flow_rate() through it, positive along +Z of the frame `at`, and pressure_drop() to or from it. A circle `d` or `size=[w, h]`.",
        "probe" => "Inside flow(): a named point where speed(), direction() and temperature() are measured. `at`: a point or a frame, in air, a cell or more away from walls.",
        "heat" => "Inside flow(): `watts` of heat released in `part`, spread through it. The part needs a material with `.k`, and so does everything the heat should pass through.",
        "ignore" => "Inside flow(): `part` is not there for the air, for example one that a simpler part stands in for.",
        "animation" => "An animated view, listed in the viewer next to the states and played in a loop: animation(\"showcase\") { shot(view=[35, 25]); shot(4, state=\"exploded\", view=[155, 30]); shot(4, state=\"assembled\", view=[395, 25]); }. The last shot must show the same picture as the first (a whole turn counts as the same). See `reopenscad guide parts`.",
        "shot" => "One moment of an animation; what it leaves out stays. `seconds` to get there (none in the first), `state`, `view=[around, up]`, `zoom` (1: whole model), `at` the point looked at, `hide` parts. `sim`: a loads() or flow() setup whose stored result is drawn; `show`: strength, movement, stress; for a flow() streamlines, speed, pressure, temperature; or \"off\". `exaggerate`: movement times this (default 10).",
        "display" => "Measurement files only: one headline number for the person, shown at the top of the viewer's right panel: display(\"Reduction\", ratio, unit=\":1\"). Keep to the few things the person cares about, eight at most: overall size, a ratio or capacity, the key fit. Everything else belongs in row(). A list of numbers shows as 130 x 130 x 100.",
        "row" => "Measurement files only: prints one line of the table, a label and named values: row(\"width\", scan=a, model=b). A value that cannot be measured prints as unknown and the other cells and rows still print; that includes an index past the end of a list a measuring function returned, such as ray(...)[0] when the ray misses.",
        // ---- language constructs ----
        "children" => "Inside a module: the shapes the caller wrote after the call. children() is all of them, children(i) one, children([i, j]) several; $children is the count.",
        "echo" => "Prints its arguments; named arguments print as name = value. A component prints as one short line, `screw(M3) {name: \"M3\", d: 3, pitch: 0.5, ... +11 fields, 1 function, 9 modules}`; echo(s, full=true) prints every field. Also works in an expression: echo(x) x.",
        "assert" => "Stops the build with the message when the condition is false. Also works in an expression: assert(x > 0, \"x must be positive\") x.",
        // ---- measuring (host) functions ----
        "gap" => "Smallest distance between two parts in mm; 0 if they touch or overlap. `move=[x, y, z]` and `rotate=[x, y, z]` (degrees) shift part `a` first, to test play; the rotation is about `about` (a point or a frame's origin), by default the centre of the part's bounding box.",
        "overlap" => "Volume the two parts share, in mm3.",
        "overlaps" => "How many pairs of parts share volume, over every state; a check with state= looks at that one. `parts` limits it to pairs of these (names or an assembly). `except=[\"Gasket\", \"Lid\"]`, or a list of such pairs, leaves out what is meant to be squeezed. Hidden parts and two ref parts are left out.",
        "travel" => "How far a part moves before it hits another part. Touching is not a hit. With a `path` ([x, y, z] or a list of points): mm along it; `turn` adds degrees of rotation per mm (threads; one straight move only) about the axis through `about` (a point, or a frame for its Z axis), by default along the path through the centre of the part's bounding box. With `around=frame, angle=`: degrees about the frame's Z axis.",
        "thickness" => "Thinnest wall of a part in mm, sampled every `spacing` mm. Sharp edges are not walls. For a 2D shape, the thinnest stroke.",
        "overhang" => "Unsupported area of a part in its print pose, in mm2: surfaces that lean more than `angle` degrees from vertical (default `$overhang`, or 45). Bridges up to `$bridge` mm, round holes up to `$hole` mm and specks do not count; the report names them. Check overhang(\"Lid\") == 0; a failure lists the largest regions. overhangs() gives them as values.",
        "overhangs" => "The overhanging regions of a part in its print pose, worst (largest) first: a list of records with `.area` in mm2, `.angle` (the steepest slope in the region, degrees from vertical; 90 is a flat ceiling) and `.position` and `.size` [x, y, z] in assembly coordinates, `.height` above the bed. Empty when nothing overhangs. `angle` as for overhang(): check(len(overhangs(\"Lid\")) == 0, \"prints without support\").",
        "bodies" => "The separate solid pieces a part consists of, largest first: a list of records with `.volume` in mm3, `.bounds` [[x0, y0, z0], [x1, y1, z1]] and `.triangles`. A part that should be one piece: check(len(bodies(\"Lid\")) == 1, \"lid is one piece\").",
        "edges" => "Edges of a part sharper than `angle` degrees, each with position and length.",
        "deviation" => "Distance from a scan to the model in mm, at percentile `p`. `parts` is one part name or a list of names. `in=` limits it to a box. With `beyond=` (mm, one threshold or a list) the answer is a record instead: `.value` (the percentile) and `.share` (the fraction of the scan further from the model than each threshold).",
        "bounds" => "Bounding box of a part: [[x0, y0, z0], [x1, y1, z1]] in mm.",
        "volume" => "Volume of a part in mm3.",
        "area" => "Surface area of a part in mm2.",
        "safety" => "Strength divided by stress at the worst place of `part` under the loads() named `setup`, for that load's duration: 2 means it could carry twice as much. An estimate with a band. Places next to supports and forces are not judged.",
        "deflection" => "Largest movement of `part` under the loads() named `setup`, mm; only inside the box `in` if given. `along=[0, 0, -1]` gives the largest movement in that direction, negative if it goes the other way.",
        "displacement" => "How the point `at` of `part` moves under the loads() named `setup`: [dx, dy, dz] in mm.",
        "bend" => "Angle in degrees by which the surface of `part` inside the box `in` turns under the loads() named `setup`: against where it was, or against the surface inside the box `from`.",
        "stress" => "Largest stress on the surface of `part` under the loads() named `setup`, MPa (von Mises, as if the plastic there were solid); only inside the box `in`, or at the point `at`, if given. An estimate with a band. Places next to supports and forces are not judged. safety() is the better test: it knows the layers, the infill and the load's duration.",
        "reaction" => "Force of the supports on `part` under the loads() named `setup`: [fx, fy, fz] in N, all of them together, or only the support nearest to `at`. Each screw is its own support.",
        "flow_rate" => "Air through the named `opening` (fan, inlet, outlet or gate) of the flow() named `setup`, m3/h, positive along its +Z. An estimate with a band: 30 % where the flow is turbulent, as in most real fans and ducts.",
        "fan_pressure" => "Pressure the `fan` gives where it settles on its curve, Pa; with flow_rate() of the same name that is its working point.",
        "pressure_drop" => "Pressure at the opening `from` minus that at the opening `to`, Pa. Both are named in the flow() called `setup`.",
        "speed" => "Air speed in m/s `at` a probe (its name) or a point [x, y, z], in the flow() named `setup`. A probe is better: its mean and its swing are followed during the run. A point works only when the whole run has settled.",
        "velocity" => "Mean air velocity [vx, vy, vz] in m/s `at` a probe (its name) or a point, in the flow() named `setup`.",
        "direction" => "Where the air goes `at` a probe (its name) or a point: a unit vector; unknown in still air. Compare it with a dot product: check(direction(\"exit\", setup=\"cooling\") * [0, 0, 1] >= 0.9, \"leaves straight\").",
        "max_speed" => "Fastest mean air speed in the flow() named `setup`, m/s; only inside the box `in` if given.",
        "min_speed" => "Slowest mean air speed inside the box `in` of the flow() named `setup`, m/s, to find dead corners. Air next to a wall always stands still, so the cells that touch one are left out.",
        "temperature" => "Hottest place of a part, or the air at a probe: `of` is the name of either. Degrees C, in the flow() named `setup`, which needs heat(). An estimate: 30 to 40 % of the rise above the air. Parts that touch are taken as perfectly joined, which reads low; radiation is not counted, which reads high.",
        "max_temperature" => "Hottest place of all parts in the flow() named `setup`, degrees C. It needs heat().",
        "drag" => "Force of the wind on `part` along the wind, N, in the flow() named `setup`, which needs wind(). A rough estimate for shapes with sharp edges; unknown for rounded and streamlined ones, which need a finer look at the surface than this solver has.",
        "lift" => "Force of the wind on `part` along `up` (default [0, 0, 1]), N. As rough as drag().",
        "air_force" => "Force of the air on `part`, [x, y, z] in N. As rough as drag(). It needs wind().",
        "mass" => "Mass of a part in g from its material: solid walls and skins, infill inside. Needs no loads().",
        "saved" => "Share of the mass of `part` that lighten() took away: 0.3 is 30 % lighter.",
        "thinnest" => "Thinnest wall of a lightened `part` outside its keep() regions, mm, measured on the finished shape and never more than twice the min= of its lighten(). The min= is a goal, so check it.",
        "covers" => "For a `part` drawn over a lighten() with within(): the share of the suggested plastic, 0 to 1, that the part also has, give or take half the thinnest member. The marks are at the largest places it lacks.",
        "excess" => "For a `part` drawn over a lighten() with within(): the share of its own plastic, 0 to 1, that is further than half the thinnest member from the suggested shape. The marks are at the largest such places.",
        "density" => "How much plastic lighten() leaves of `part`, 0 to 1; only inside the box `in` if given. Works with suggest=true too.",
        "section" => "Outlines of a scan (or, in checks, a part) cut at height `z` or by the XY plane of the frame `at`.",
        "points" => "Points of a scan, at most `n`, optionally only those inside the box `in`.",
        "ray" => "Every hit of a ray from a point along a direction, nearest first; each hit is a point with `.x .y .z`. A ray that misses returns an empty list: in a check, a row() cell or a measurement file, `ray(...)[0]` is then unknown (so is any index past the end of a list a measuring function returned); in the design it is an error.",
        "heights" => "Grid (rows of numbers) of the top height of a scan, one sample every `step` mm. Cells the scan does not cover are unknown: statistics over the grid are then unknown too, unless they are given skip_unknown=true.",
        "fit_line" => "Straight line through [x, y] points or a scan section at `z`. Fits ignore outliers and return a record that includes `.rms` and `.coverage`.",
        "fit_plane" => "Plane through [x, y, z] points or a scan; returns a record with a frame, `.rms` and `.coverage`.",
        "fit_circle" => "Circle through [x, y] points or a scan section at `z`: `.d`, `.center`, `.rms`, `.coverage`.",
        "fit_cylinder" => "Cylinder through [x, y, z] points or a scan: `.d`, an axis frame, `.rms`, `.coverage`. `cone=true` fits a cone instead and adds its half angle (the draft) in degrees.",
        "fit_rrect" => "Rounded rectangle through [x, y] points or a scan section at `z`: `.size`, `.r` (corner radius), `.center`, `.rms`, `.coverage`. `side` picks the \"outer\" or \"inner\" wall of a hollow body, or \"all\" points. For a damaged outline, `sides` lists the straight sides to trust (\"+x\", \"-x\", \"+y\", \"-y\") and `corners` the corners (\"+x+y\", \"-x+y\", \"-x-y\", \"+x-y\").",
        "fit_corner" => "One rounded corner through [x, y] points or a scan section at `z`, usually limited by a box `in`: `.r` (the radius), `.center` (of the arc), `.rms`, `.coverage`.",
        "profile" => "The surface of a scan (or, in checks, a part) sampled along the straight line `from` -> `to`, one point every `step` mm: a list of [x, y, z] points, for comparing a run of heights or a wall's shape. Both ends are [x, y] (the top surface is followed) or both [x, y, z].",
        "features" => "What a scan (or, in checks, a part) is made of, as a list of records, optionally only inside the box `in` and only of one `kind`: \"hole\", \"post\", \"plane\" or \"round\". Each record has `.kind`, `.center` and the sizes that fit it (`.d`, `.size`, `.r`).",
        "fit_poly" => "Polynomial of the given `degree` through [x, y] points or a scan section at `z`: `.coefficients`, `.rms`, `.coverage`.",
        "fit_patch" => "Smooth surface through [x, y, z] points or a scan, as a grid of points ready for patch(); `n` is the number of grid points per side, or [nx, ny].",
        "textmetrics" => "Size of a text as text() would draw it: a record with `.size` [width, height], `.position`, `.advance`, `.ascent`, `.descent`. Same parameters as text().",
        // ---- numbers and vectors ----
        "abs" => "Absolute value.",
        "sign" => "-1, 0 or 1.",
        "min" => "Smallest of its arguments, or of one list. An unknown value makes the result unknown; skip_unknown=true leaves such values out and reads a grid (heights()) as one flat sample.",
        "max" => "Largest of its arguments, or of one list. Unknown values: as for min, see skip_unknown.",
        "round" => "Nearest whole number; halves go away from zero.",
        "floor" => "Next whole number down.",
        "ceil" => "Next whole number up.",
        "sqrt" => "Square root; a negative number is an error.",
        "pow" => "x to the power y (also written x ^ y).",
        "exp" => "e to the power x.",
        "ln" => "Natural logarithm.",
        "log" => "Logarithm to base 10, or to the given base.",
        "sin" => "Sine of an angle in degrees.",
        "cos" => "Cosine of an angle in degrees.",
        "tan" => "Tangent of an angle in degrees.",
        "asin" => "Angle in degrees whose sine is x.",
        "acos" => "Angle in degrees whose cosine is x.",
        "atan" => "Angle in degrees whose tangent is x.",
        "atan2" => "Angle in degrees of the direction (x, y); note the order atan2(y, x).",
        "norm" => "Length of a vector.",
        "cross" => "Cross product of two 3D vectors (a number for 2D).",
        "dot" => "Dot product of two vectors.",
        "transpose" => "Rows and columns of a matrix swapped.",
        // ---- lists and text ----
        "len" => "Number of elements of a list, characters of a string, points of an outline.",
        "concat" => "Joins lists end to end.",
        "sort" => "Sorted copy of a list of numbers, strings or lists (compared element by element).",
        "reverse" => "A list back to front.",
        "sum" => "Sum of a list of numbers or of vectors.",
        "lookup" => "Linear interpolation in a table of [key, value] rows sorted by key; outside the table the end value.",
        "search" => "Indexes of the elements equal to `value`; with `col`, of the rows whose column `col` equals it. For a string: positions of the character.",
        "str" => "Joins its arguments into one string; numbers print with up to 12 significant digits.",
        "chr" => "Characters for the given code points.",
        "ord" => "Code point of the first character.",
        "is_undef" => "True for undef.",
        "is_num" => "True for a number.",
        "is_bool" => "True for true or false.",
        "is_string" => "True for a string.",
        "is_list" => "True for a list.",
        "is_function" => "True for a function value.",
        "is_unknown" => "True for a measurement that could not be made (missing scan, failed fit).",
        // ---- statistics ----
        "median" => "Middle value of a list of numbers. An unknown value in the list makes the result unknown; skip_unknown=true leaves such values out and reads a grid as one flat sample.",
        "mean" => "Average of a list of numbers or of vectors. Unknown values: as for median, see skip_unknown.",
        "percentile" => "Value below which `p` percent (0 to 100) of the list lies, interpolated. Unknown values: as for median, see skip_unknown.",
        "stddev" => "Sample standard deviation (n - 1). Unknown values: as for median, see skip_unknown.",
        "histogram" => "Counts in `bins` equal ranges (default 10): rows of [from, to, count].",
        // ---- solving ----
        "solve" => "Solves a * x = b. More equations than unknowns gives the least-squares answer; `b` may hold several right-hand sides as columns of rows.",
        "minimize" => "Finds x (a number or a list) where f(x) is smallest, from `start`. Returns a record: `.x`, `.value`, `.iterations`, `.converged`. In checks, measurement files and CLI expressions f may measure: minimize(function(a) deviation(\"Vat\", scan(\"vat.stl\", rotate=[a, 0, 0])), 0, step=1, tol=0.001). Each evaluation costs one measurement: give `step` and a loose `tol`. An unknown measurement makes the result unknown.",
        // ---- outlines ----
        "outline" => "A closed 2D outline from points, corner() and arc() items, resolved at $fe. `closed=false` makes a path for sweep(). Works in polygon, band and loft; reads like its list of points.",
        "corner" => "Outline item: a corner at a point, rounded with radius `r` or cut by `chamfer` mm.",
        "arc" => "Outline item: an arc from the previous point to `to`, passing `through` a point, or around `center` (`cw=true` for clockwise).",
        "tangent" => "The two tangent lines of two circles, each given as [[x, y], r]: outer ones, or the crossing ones with `inner=true`. Each line is [point on a, point on b].",
        "intersect" => "The point where two lines meet; each line is two points. Parallel lines are an error.",
        "spline" => "Smooth curve through points, resolved at $fe: an open outline for 2D points, a point list for 3D. `closed=true` joins the ends.",
        // ---- frames ----
        "frame" => "A position and an orientation: `origin` [x, y, z] and `rotate` [x, y, z] degrees, applied about X, then Y, then Z, exactly as rotate([x, y, z]) does (one number turns about Z). Fields: .origin .x .y .z.",
        "grid" => "List of frames in a `count` = [columns, rows] grid centred on the origin, spread over the overall `size` [x, y], or `spacing=[x, y]` apart.",
        "around" => "List of `n` frames on a circle of diameter `d` about Z, X pointing outward; from `start` degrees over `angle` degrees (default the full turn).",
        "along" => "List of `n` frames spread evenly over a path, X following it, Z upright.",
        "apply" => "A point, or a list of points, converted from a frame's coordinates to the world's.",
        "helix" => "Path of a helix about Z of diameter `d`, `pitch` mm per turn, `turns` turns; it starts at [d/2, 0, 0] and winds counter-clockwise seen from above; negative `turns` wind clockwise, negative `pitch` descends. A ready-made path for sweep(), which then keeps the X of the profile pointing away from the axis. It reads like a list of [x, y, z] points.",
        // ---- materials ----
        "material" => "What a part is made of, for loads() and mass(): material(\"PETG\", infill=40, walls=3). Printed ones need `infill` (percent) and `walls` (lines). Any table number can be replaced: `E`, `S` (MPa along the layers), `E_z`, `S_z` (across). A new name needs E, nu, S, density. Fields: .E .S .E_z .S_z .density. Table: `guide materials`.",
        "weight_of" => "Newtons that a mass of `kg` weighs: weight_of(kg=2) is 19.6.",
        "scan" => "A scanned mesh file as a value: first rotated by `rotate` = [x, y, z] degrees about the origin (X, then Y, then Z, as rotate() does), then moved by `move` mm. It can be shown and measured, never used as a solid.",
        _ => return None,
    })
}

fn def_text(d: Def) -> Option<String> {
    Some(match d {
        Def::Req | Def::Opt => return None,
        Def::N(n) => fmt_num(n),
        Def::B(b) => b.to_string(),
        Def::S(s) => format!("\"{s}\""),
    })
}

fn params_text(params: &[P]) -> String {
    params
        .iter()
        .map(|p| match (p.def, def_text(p.def)) {
            (Def::Req, _) => p.name.to_string(),
            (_, Some(d)) => format!("{}={d}", p.name),
            _ => format!("{}=", p.name),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `name(required, optional=default, optional=)` as the evaluator accepts it.
pub fn signature(name: &str) -> Option<String> {
    if shared(name) {
        return crate::stdlib::std_signature(name);
    }
    builtin_signature(name).or_else(|| crate::stdlib::std_signature(name))
}

fn builtin_signature(name: &str) -> Option<String> {
    if let Some(b) = crate::table::builtin(name) {
        let kids = if b.kids == Kids::Yes { " { ... }" } else { "" };
        return Some(format!("{}({}){kids}", b.name, params_text(b.params)));
    }
    if let Some(h) = crate::host::host_fn(name) {
        return Some(format!("{}({})", h.name, params_text(h.params)));
    }
    if let Some(f) = funcs::builtin_fn(crate::sym::Sym::new(name)) {
        let ps: Vec<String> = f
            .params
            .iter()
            .map(|p| match p.strip_suffix('?') {
                Some(opt) => format!("{opt}="),
                None if *p == "*" && matches!(f.name, "min" | "max") => "..., skip_unknown=".to_string(),
                None if *p == "*" => "...".to_string(),
                None => p.to_string(),
            })
            .collect();
        return Some(format!("{}({})", f.name, ps.join(", ")));
    }
    match name {
        "children" => Some("children(index=)".into()),
        "echo" => Some("echo(..., full=)".into()),
        "assert" => Some("assert(condition, message=)".into()),
        _ => None,
    }
}

/// Every name the reference covers, in the order it is printed.
pub fn reference_names() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = BUILTINS.iter().map(|b| b.name).collect();
    v.extend(crate::table::SPECIAL_MODULES);
    v.extend(HOST_FUNCTIONS.iter().map(|h| h.name));
    v.extend(funcs::builtin_names());
    v
}

fn entry(out: &mut String, name: &str) {
    let sig = builtin_signature(name).unwrap_or_else(|| name.to_string());
    out.push_str("  ");
    out.push_str(&sig);
    out.push('\n');
    if let Some(h) = builtin_help(name) {
        out.push_str("      ");
        out.push_str(h);
        out.push('\n');
    }
}

/// The whole reference as compact plain text: every builtin module, scene construct,
/// measuring function and value function, with the signature the evaluator checks and one
/// line of help. `name=` is optional, `name=value` shows the default.
pub fn reference_text() -> String {
    let mut out = String::new();
    out.push_str("Signatures: `name` is required, `name=` may be left out, `name=value` shows the default.\n");
    out.push_str("Lengths are mm, angles degrees. `$fe` is the largest curve error in mm (default 0.02); `$fn` an exact segment count.\n`$grid` is the cube size of the solvers in mm, `$safety` (default 2) the strength factor loads() are tested against, `$overhang` (default 45) how far from vertical a face may lean and print without support, `$material` the material of parts without their own; top level only.\n`$bridge` (default 10) and `$hole` (default 5) are the longest bridge and the largest round hole in mm that overhang() does not count; 0 counts every one.\n");
    let section = |out: &mut String, title: &str, pick: &dyn Fn(&Builtin) -> bool| {
        out.push_str(&format!("\n{title}\n"));
        for b in BUILTINS.iter().filter(|b| pick(b)) {
            entry(out, b.name);
        }
    };
    section(&mut out, "2D shapes", &|b| b.out == Out::D2);
    section(&mut out, "3D shapes", &|b| b.class == Class::Shape && b.out == Out::D3 && b.name != "loft");
    section(&mut out, "From 2D to 3D", &|b| matches!(b.name, "linear_extrude" | "rotate_extrude" | "loft" | "sweep" | "wrap"));
    section(&mut out, "Combine and move", &|b| {
        (b.class == Class::Operation && b.out != Out::D2 && !matches!(b.name, "linear_extrude" | "rotate_extrude" | "sweep" | "wrap")) || b.class == Class::Transform
    });
    section(&mut out, "Parts, joints, states, loads, flows, checks", &|b| b.class == Class::Scene);
    out.push_str("\nIn modules and expressions\n");
    for n in crate::table::SPECIAL_MODULES {
        entry(&mut out, n);
    }
    out.push_str("\nMeasuring finished parts (only in check(...), measurement files and on the command line)\n");
    for h in HOST_FUNCTIONS.iter().filter(|h| h.avail == Avail::CheckOnly) {
        entry(&mut out, h.name);
    }
    out.push_str("\nScans and fits (anywhere; in checks they also take a part name; `in=` is a box [[x0, y0], [x1, y1]] or [[x0, y0, z0], [x1, y1, z1]])\n");
    for h in HOST_FUNCTIONS.iter().filter(|h| h.avail == Avail::Anywhere) {
        entry(&mut out, h.name);
    }
    out.push_str("\nFunctions\n");
    for n in funcs::builtin_names() {
        entry(&mut out, n);
    }
    out.push_str("\nStandard library (`use <std>`)\n");
    out.push_str(crate::stdlib::STD_REFERENCE);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_has_help_and_a_signature() {
        let names = reference_names();
        assert!(names.len() > 130, "{}", names.len());
        for n in &names {
            assert!(builtin_help(n).is_some(), "no help for `{n}`");
            assert!(builtin_signature(n).is_some(), "no signature for `{n}`");
        }
        let mut seen = std::collections::HashSet::new();
        for n in &names {
            assert!(seen.insert(*n), "`{n}` is listed twice");
        }
    }

    #[test]
    fn every_parameter_mentioned_in_help_exists() {
        // `name` in backticks inside a builtin's help must be one of its parameters, a `$`
        // variable, or a field (`.x`): the help cannot describe a parameter that is not there.
        for b in BUILTINS.iter() {
            let h = builtin_help(b.name).unwrap();
            for word in h.split('`').skip(1).step_by(2) {
                let w = word.trim_end_matches('=');
                if w.starts_with('.') || w.starts_with('$') || w.contains(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                    continue;
                }
                assert!(b.params.iter().any(|p| p.name == w), "{}: help mentions `{w}`, which is not a parameter", b.name);
            }
        }
        for hf in HOST_FUNCTIONS.iter() {
            let h = help(hf.name).unwrap();
            for word in h.split('`').skip(1).step_by(2) {
                let w = word.trim_end_matches('=');
                if w.starts_with('.') || w.contains(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                    continue;
                }
                assert!(hf.params.iter().any(|p| p.name == w), "{}: help mentions `{w}`, which is not a parameter", hf.name);
            }
        }
    }

    #[test]
    fn the_reference_text_shows_signatures_from_the_tables() {
        let t = reference_text();
        assert!(t.contains("  cube(size=1, center=false, r=, chamfer=)\n"), "{t}");
        assert!(t.contains("  thread(d, pitch, h, fit=, internal=false, starts=1, left=false, lead_in=)\n"));
        assert!(t.contains("  gap(a, b, move=, rotate=, about=)\n"));
        assert!(t.contains("  part(name, print=, ref=false, material=, hidden=false) { ... }\n"));
        assert!(t.contains("  percentile(list, p, skip_unknown=)\n"));
        assert!(t.contains("  fit_rrect(of, z=, in=, side=\"outer\", sides=, corners=)\n"));
        assert!(t.contains("  fit_corner(of, z=, in=)\n"));
        assert!(t.contains("  profile(of, from, to, step=)\n"));
        assert!(t.contains("  features(of, in=, kind=)\n"));
        assert!(t.contains("  deviation(parts, scan, p=95, in=, beyond=)\n"));
        assert!(t.contains("  bodies(part)\n") && t.contains("  overhangs(part, angle=)\n"));
        assert!(t.contains("  min(..., skip_unknown=)\n"));
        assert!(!t.contains(".centre"), "fit records are documented with `.center`");
        assert!(t.contains("  fit_cylinder(of, in=, cone=false)\n"));
        assert!(t.contains("  minimize(f, start, step=, tol=, max_iter=)\n"));
        assert!(t.contains("  screw(part, at, head, d, into=)\n") && t.contains("  loads(name, lasting, state=, grid=) { ... }\n"));
        assert!(t.contains("Standard library"));
        assert!(t.lines().all(|l| l.len() < 420), "one line each");
    }
}
