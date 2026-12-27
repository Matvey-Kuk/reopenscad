//! `use <std>`: the standard library, written in the language itself (`std.reopenscad`).
//!
//! Signatures shown in help come from the source text, so they cannot drift from what the
//! evaluator accepts; the descriptions are written here, and tests keep both in step.

pub const STD_SOURCE: &str = include_str!("std.reopenscad");

/// Everything in std on one screen (`help("std")`). A test keeps this list and the source
/// in step: every public definition is listed, and every listed name exists.
pub const STD_REFERENCE: &str = r#"  Each name has its own page: `reopenscad guide screw`, `guide hinge`, `guide bolt` (or `guide screw.bolt`), ...
  Holes are cutters: they enter at z = 0 and go down into -Z; place them with a frame whose Z points out of the surface.
  `fit` is a clearance per side: mm, or "press" (0), "close" (0.1), "normal" (0.2), "loose" (0.35).
  fit_gap(fit="normal")
      Clearance per side in mm for a fit name.
  hole(d, h, fit="normal")
      Round hole for a pin or shaft of diameter d, h deep.
  nut_pocket(flats, h, fit="normal")
      Hexagonal pocket for a nut measured across flats.
  s = screw(size)
      Metric screw M2, M2.5, M3, M4, M5, M6, M8: screw(3) or screw("M3"). Fields: d, pitch, close_d, normal_d, loose_d, tap_d, insert_d, insert_l, head_d, head_h, csk_d, nut_flats, nut_h; clearance_d(fit).
      Cutters: s.clearance(h, fit="normal") with fit "close"/"normal"/"loose" (ISO 273); s.tap(h) core hole; s.threaded(h, fit=) modelled thread; s.insert(depth=) heat-set insert; s.counterbore(h, fit=, sink=) socket head flush; s.countersink(h, fit=) 90 degree cone; s.nut_trap(h=, fit=).
      Solids for checks: s.bolt(length, head="socket"|"countersunk"|"none", threaded=false, fit=, lift=0) with its origin under the head (head at z = 0..head_h, shank down to -length); s.nut(). In a threaded() hole use bolt(threaded=true): a smooth shank overlaps the thread.
  l = lip(outline, h=2, w=1.6, fit="normal", inset=1.2, lead=0.3)
      Tongue and matching groove along a rim, from one definition: l.tongue() is a ring standing on z = 0 (add it to one half), l.groove() the cutter for the other half, wider by `fit` on both sides and deeper by `fit`. Fields: h, w, inset, gap, depth.
  h = hinge(width, d=6, knuckles=5, fit=0.3, leaf=12, t=2, captive=true, pin_size=0, grip=0.05)
      Barrel hinge along X that prints flat: in place (captive pin) or with a separate pin. h.leaf_a() toward -Y, h.leaf_b() toward +Y, or only h.knuckles_a() / h.knuckles_b() for your own parts; h.pin(). Fields: axis (frame; a positive angle about it folds leaf B over leaf A), pin_d, gap, segment, reach, span.
  gear_outline(m, teeth, pressure_angle=20, backlash=0, clearance=0.25)
      Points of an involute spur gear profile; pitch diameter = m * teeth, a tooth on +X.
  g = spur_gear(m, teeth, h, pressure_angle=20, backlash=0.1, bore=0, clearance=0.25)
      Involute spur gear: g.shape() 2D, g.solid() 3D. Fields: pitch_d, outer_d, root_d, base_d, profile.
  p = gear_pair(m, teeth1, teeth2, h, pressure_angle=20, backlash=0.1, bore1=0, bore2=0)
      Two gears in mesh, the second at p.distance = m * (teeth1 + teeth2) / 2 along +X: p.first(turn=0), p.second(turn=0). Fields: distance, ratio, a, b, axis_a, axis_b.
  knurl(d, h, pitch=2, depth=0.6, angle=30, pattern="diamond")
      Knurled cylinder for grips; pattern "diamond", "helical" or "straight".
  honeycomb(outline, cell=8, wall=1.2, border=1.6)
      2D: the outline's area with hexagonal holes `cell` across flats, `wall` between them, a solid `border` along the edge.
  honeycomb_panel(outline, h, cell=8, wall=1.2, border=1.6)
      The honeycomb extruded `h` thick.
"#;

/// Help for every public name of std: `name` for functions, modules and components,
/// `component.member` for what a component defines. The first line says what it is; the
/// following lines are indented by two spaces. Entries of top-level names end with an
/// `Example:` of three lines that works after `use <std>`.
pub static STD_HELP: &[(&str, &str)] = &[
    (
        "fit_gap",
        r#"std function: the clearance per side in mm that a fit name stands for: "press" 0, "close" (or "snug") 0.1, "normal" 0.2, "loose" 0.35. A number is returned as it is. Every `fit=` in std goes through it. The names suit FDM printing.
  Example (after `use <std>`):
    play = fit_gap("loose");                      // 0.35
    part("Block") difference() { cube(10); translate([5, 5, -1]) cylinder(h = 12, d = 4 + 2 * play); }
    part("Rod") translate([5, 5, -2]) cylinder(h = 14, d = 4);"#,
    ),
    (
        "hole",
        r#"std module, a cutter: round hole for a pin or shaft of diameter `d`, `h` deep, `fit` wider per side. It enters at z = 0 and cuts down into -Z (0.01 proud of the surface, so the cut is clean): move it to the surface it enters, or place it with a frame whose Z points out of that surface.
  Example (after `use <std>`):
    part("Block") difference() { cube([20, 20, 8]); translate([10, 10, 8]) hole(d = 5, h = 6, fit = "close"); }
    part("Pin") translate([10, 10, 3]) cylinder(h = 10, d = 5);
    check(gap("Pin", "Block") >= 0.08, "the pin goes in with 0.1 per side");"#,
    ),
    (
        "nut_pocket",
        r#"std module, a cutter: hexagonal pocket for a nut that measures `flats` across flats, `h` deep, `fit` wider per side. Enters at z = 0 and cuts down into -Z; two flats are parallel to Y. For a metric nut use screw(size).nut_trap().
  Example (after `use <std>`):
    part("Block") difference() { cube([20, 20, 6]); translate([10, 10, 6]) nut_pocket(flats = 7, h = 3.4); }
    part("Nut") translate([10, 10, 2.8]) linear_extrude(3.2) ngon(6, flats = 7);
    check(gap("Nut", "Block") >= 0.15, "the nut drops in");"#,
    ),
    (
        "screw",
        r#"std component: a metric screw by nominal size, M2 M2.5 M3 M4 M5 M6 M8: screw(3) or screw("M3"). It carries the dimensions as fields, the holes as cutters, and the bolt and nut as solids for checks.
  Fields: d, pitch, close_d / normal_d / loose_d (clearance hole diameters, ISO 273), tap_d (core hole, d - pitch), insert_d and insert_l (hole and length of a heat-set insert), head_d and head_h (socket head, ISO 4762), csk_d (countersunk head), nut_flats and nut_h (ISO 4032), name. Function clearance_d(fit="normal").
  Cutters, for difference() or cut(): each enters the surface at z = 0 and cuts down into -Z, so move it to the surface the screw enters, or place it with a frame whose Z points out of that surface.
    clearance(h, fit="normal")    through hole the screw slides in; fit "close", "normal" or "loose"
    tap(h)                        core hole for a tap or a self-forming screw
    threaded(h, fit=)             modelled internal thread (printable from about M5); pairs with bolt(threaded=true)
    insert(depth=)                hole for a brass heat-set insert, 1 mm deeper than the insert
    counterbore(h, fit=, sink=)   clearance hole and a pocket that sinks a socket head `sink` deep (default: flush, 0.2 under)
    countersink(h, fit=)          clearance hole and a 90 degree cone, head flush
    nut_trap(h=, fit=)            hexagonal pocket for the nut
  Solids, for checks and pictures:
    bolt(length, head="socket", threaded=false, fit=, lift=0)
                                  origin under the head: the head is at z = 0..head_h, the shank runs down to z = -length. A "countersunk" head lies below z = 0, flush. The shank is smooth unless threaded=true; see `screw.bolt`.
    nut()                         the nut, standing on z = 0
  Example (after `use <std>`):
    s = screw("M3");
    difference() { cube([20, 20, 6]); translate([10, 10, 6]) s.counterbore(7); }
    translate([10, 10, 6 - s.head_h - 0.2]) s.bolt(8);"#,
    ),
    ("screw.clearance_d", "Function of std screw(size): diameter in mm of the clearance hole for fit \"close\", \"normal\" or \"loose\" (ISO 273 fine, medium, coarse); M3: 3.2, 3.4, 3.6. See `screw`."),
    ("screw.clearance", "Cutter of std screw(size): through hole the screw slides in, `h` deep, entering at z = 0 and cutting down into -Z. `fit` is \"close\", \"normal\" or \"loose\" (ISO 273); the diameter is clearance_d(fit). See `screw`."),
    ("screw.tap", "Cutter of std screw(size): core hole of diameter d - pitch (field tap_d), `h` deep, entering at z = 0 and cutting down into -Z. For cutting a thread with a tap, or for a screw that forms its own thread in plastic. See `screw`."),
    (
        "screw.threaded",
        "Cutter of std screw(size): a modelled internal thread `h` deep, entering at z = 0 and cutting down into -Z; printable from about M5. `fit` is the radial clearance of the thread; left out, thread()'s default applies (it depends on the pitch). Only a threaded bolt fits it: bolt(length, threaded=true) with the same `fit` meshes without overlap, cannot be pulled straight out, and screws out freely (travel(..., turn=360 / pitch)). A smooth bolt() overlaps the thread. See `screw`.",
    ),
    ("screw.insert", "Cutter of std screw(size): hole of diameter insert_d for a brass heat-set insert, `depth` deep (default insert_l + 1), entering at z = 0 and cutting down into -Z. See `screw`."),
    (
        "screw.counterbore",
        "Cutter of std screw(size): clearance hole `h` deep with a pocket for the socket head, entering at z = 0 and cutting down into -Z. `sink` is the depth of the pocket (default head_h + 0.2: the head ends 0.2 under the surface); `fit` as for clearance(). The matching bolt sits at z = -sink: translate([0, 0, -sink]) s.bolt(length). See `screw`.",
    ),
    ("screw.countersink", "Cutter of std screw(size): clearance hole `h` deep with a 90 degree cone for a countersunk head, entering at z = 0 and cutting down into -Z. The matching bolt is s.bolt(length, head=\"countersunk\") at the same place, flush with the surface. See `screw`."),
    ("screw.nut_trap", "Cutter of std screw(size): hexagonal pocket for the nut, `h` deep (default nut_h + 0.2), `fit` wider per side, entering at z = 0 and cutting down into -Z. Two flats are parallel to Y. See `screw`."),
    (
        "screw.bolt",
        r#"Solid of std screw(size), for checks and pictures: the screw itself. Its origin is under the head: a "socket" head occupies z = 0..head_h and the shank runs down to z = -length; a "countersunk" head lies below z = 0, flush; "none" is a plain stud. Put the origin where the head seats.
  The shank is smooth by default: right for clearance holes, fast to check. In a threaded() hole a smooth shank overlaps the thread; there use threaded=true, which models the thread with thread(). With the same `fit` on both (or none: the default) the pair has no overlap, a straight pull is blocked within a fraction of the pitch, and travel(part, [0, 0, 10], turn=360 / s.pitch) is free.
  `lift` keeps the two threads in phase: it is how far the bolt's origin is above the entry plane of the threaded() hole, that is, the thickness clamped under the head (0 when the head seats on the threaded part itself).
  Example (after `use <std>`):
    s = screw("M5");
    part("Base") difference() { translate([-8, -8, -6]) cube([16, 16, 6]); s.threaded(7); }
    part("Bolt") translate([0, 0, 3]) s.bolt(8, threaded = true, lift = 3);"#,
    ),
    ("screw.nut", "Solid of std screw(size), for checks and pictures: the hexagonal nut, standing on z = 0 (nut_h tall, nut_flats across flats, two flats parallel to Y), with a plain bore of diameter d. See `screw`."),
    (
        "lip",
        r#"std component: a tongue around the rim of one half and the matching groove in the other, from one definition, so a lid locates on a case. `outline` is the outer outline of the rim (points or an outline). The tongue is `w` wide and `h` tall, its outer face `inset` inside the outline, its top edge chamfered by `lead`. The groove is `fit` wider on both sides and `fit` deeper.
  tongue()   solid ring standing on z = 0: add it to the half that carries it
  groove()   cutter rising from z = 0: cut it from the half that sits on top
  Both use the same coordinates: place them with the same transform, at the height where the halves meet.
  Fields: h, w, inset, gap (the clearance in mm), depth (of the groove, h + gap).
  Example (after `use <std>`):
    l = lip([[0, 0], [40, 0], [40, 30], [0, 30]], h = 2, fit = "close");
    part("Case") { cube([40, 30, 10]); translate([0, 0, 10]) l.tongue(); }
    part("Lid") difference() { translate([0, 0, 10]) cube([40, 30, 4]); translate([0, 0, 10]) l.groove(); }"#,
    ),
    ("lip.tongue", "Solid of std lip(...): the ring `w` wide and `h` tall standing on z = 0, its top edge chamfered. Add it to the half that carries the lip, at the height where the halves meet. See `lip`."),
    ("lip.groove", "Cutter of std lip(...): the slot for the tongue, rising from z = 0, `fit` wider on both sides and `fit` deeper than the tongue. Cut it from the half that sits on top, with the same transform as tongue(). See `lip`."),
    (
        "hinge",
        r#"std component: a barrel hinge that prints flat, in place or with a separate pin. The barrel lies along X, centred on the origin; both leaves lie flat on z = 0, which is also the print pose: leaf A toward -Y, leaf B toward +Y.
  `width` length of the barrel; `d` its diameter; `knuckles` an odd number, 3 or more (the outer ones belong to leaf A); `leaf` and `t` length along Y and thickness of each plate.
  `fit` clearance per side wherever the two sides face each other: around the pin, between knuckles, between a knuckle and the other plate. 0.3 prints in place on most FDM printers.
  `captive=true`: print in place, the pin is part of leaf A and turns in leaf B. `captive=false`: both sides are bored and pin() is a separate part (or a nail, or a piece of filament: pin_size=1.75); it sits with `grip` clearance in leaf A and turns with `fit` in leaf B. `pin_size` is the pin diameter; 0 means d / 2.
  Fields: axis (the pin axis as a frame through [0, 0, d / 2], its Z along +X: a positive angle about it lifts leaf B and folds it over leaf A, 180 degrees and a little more), pin_d, gap (the clearance in mm), segment (length of one knuckle), reach (radius the knuckles sweep about the axis; keep other geometry of the opposite side further away than reach + gap), span (overall size along Y).
  leaf_a(), leaf_b()           a whole side: plate and knuckles (and the captive pin on A)
  knuckles_a(), knuckles_b()   only the knuckles, to add to your own parts; their webs reach to y = -(d / 2 + gap) and y = d / 2 + gap at z = 0..t
  pin()                        the pin, in place
  Moved somewhere else, the frame moves with it only if you move it too: for a hinge that is only shifted along X, `axis` still holds.
  Example (after `use <std>`):
    h = hinge(40);
    part("Base") h.leaf_a();  part("Flap") h.leaf_b();
    check(travel("Flap", around = h.axis, angle = 200) >= 180, "the flap folds right over");"#,
    ),
    ("hinge.leaf_a", "Solid of std hinge(...): the whole side toward -Y, lying on z = 0: plate, outer and every second knuckle, and the pin when captive=true. See `hinge`."),
    ("hinge.leaf_b", "Solid of std hinge(...): the whole side toward +Y, lying on z = 0: plate and the knuckles between those of leaf A, bored for the pin with `fit` clearance. It turns about the frame `axis`. See `hinge`."),
    ("hinge.knuckles_a", "Solid of std hinge(...): only the knuckles of side A (and the pin when captive=true), to add to your own part; each has a web down to z = 0..t that ends at y = -(d / 2 + gap), where your part must begin. See `hinge`."),
    ("hinge.knuckles_b", "Solid of std hinge(...): only the knuckles of side B, bored for the pin, to add to your own part; each has a web down to z = 0..t that ends at y = d / 2 + gap, where your part must begin. See `hinge`."),
    ("hinge.pin", "Solid of std hinge(...): the pin, a cylinder of diameter pin_d along the whole barrel, in place on the axis. With captive=true it is already part of leaf A; with captive=false make it its own part. See `hinge`."),
    (
        "gear_outline",
        r#"std function: the outline of an involute spur gear as a list of [x, y] points, counter-clockwise, a tooth centred on +X. `m` is the module: pitch diameter = m * teeth, tip diameter = m * (teeth + 2). `backlash` thins every tooth by half of it along the pitch circle; `clearance` is the root clearance as a fraction of m. Flanks follow $fe. No undercut is modelled: keep 12 teeth or more at a pressure angle of 20.
  Example (after `use <std>`):
    pts = gear_outline(m = 2, teeth = 16);
    echo(len(pts), "points; tip diameter", 2 * (16 + 2));
    linear_extrude(6) difference() { polygon(pts); circle(d = 5); }"#,
    ),
    (
        "spur_gear",
        r#"std component: an involute spur gear `h` thick, centred on Z and standing on z = 0, a tooth on +X. `m` is the module (pitch diameter = m * teeth); `bore` the diameter of the centre hole; `backlash` thins the teeth.
  shape()   the 2D profile, with the bore
  solid()   the gear
  Fields: pitch_d, outer_d, root_d, base_d, profile (the points), and the parameters. Two gears mesh at a centre distance of (pitch_d1 + pitch_d2) / 2; gear_pair() places them.
  Example (after `use <std>`):
    g = spur_gear(m = 1.5, teeth = 20, h = 6, bore = 5);
    g.solid();
    echo(g.pitch_d, g.outer_d);"#,
    ),
    ("spur_gear.shape", "2D shape of std spur_gear(...): the tooth profile with the bore cut out, centred on the origin, a tooth on +X. See `spur_gear`."),
    ("spur_gear.solid", "Solid of std spur_gear(...): the gear, `h` thick, standing on z = 0 and centred on Z. See `spur_gear`."),
    (
        "gear_pair",
        r#"std component: two spur gears in mesh, the first on the origin, the second at `distance` = m * (teeth1 + teeth2) / 2 along +X. `backlash` is the play between the teeth along the pitch circle, shared by both gears. Tooth counts that would interfere are an error that says what to change.
  first(turn=0)    the first gear, turned by `turn` degrees
  second(turn=0)   the second gear in place, turned so that it stays in mesh with the first
  Fields: distance, ratio (teeth2 / teeth1), a and b (the two spur_gear components), axis_a and axis_b (frames of the two shafts).
  Example (after `use <std>`):
    p = gear_pair(m = 2, teeth1 = 18, teeth2 = 36, h = 6, bore1 = 5, bore2 = 5);
    part("Pinion") p.first();  part("Wheel") p.second();
    check(overlap("Pinion", "Wheel") == 0, "the teeth do not collide");"#,
    ),
    ("gear_pair.first", "Solid of std gear_pair(...): the first gear, on the origin, turned by `turn` degrees. See `gear_pair`."),
    ("gear_pair.second", "Solid of std gear_pair(...): the second gear at [distance, 0, 0], turned by -turn / ratio so that it stays in mesh with first(turn). See `gear_pair`."),
    (
        "knurl",
        r#"std module: a knurled cylinder of diameter `d` and height `h`, standing on z = 0 and centred on Z, for grips. `pitch` is the distance between ridges around the rim, `depth` how deep the grooves are, `angle` the slope of the ridges; `pattern` is "diamond", "helical" or "straight".
  Example (after `use <std>`):
    part("Knob") difference() { knurl(d = 20, h = 12, pitch = 2.5); translate([0, 0, 12]) hole(d = 6, h = 13); }
    part("Shaft") translate([0, 0, -1]) cylinder(h = 14, d = 6);
    check(gap("Knob", "Shaft") >= 0.15, "the knob slides onto its shaft");"#,
    ),
    (
        "honeycomb",
        r#"std module, 2D: the area of `outline` (points or an outline) with hexagonal holes `cell` across flats and `wall` between them, and a solid `border` along the edge. Extrude it, or use honeycomb_panel().
  Example (after `use <std>`):
    part("Vent") linear_extrude(2) honeycomb([[0, 0], [60, 0], [60, 40], [0, 40]], cell = 8, wall = 1.2);
    check(volume("Vent") < 0.6 * 60 * 40 * 2, "mostly holes");
    check(thickness("Vent") >= 1, "the walls stay printable");"#,
    ),
    (
        "honeycomb_panel",
        r#"std module: honeycomb() extruded `h` thick, standing on z = 0: a light, stiff panel or a vent. `outline` is points or an outline; `cell` across flats, `wall` between cells, solid `border` along the edge.
  Example (after `use <std>`):
    edge = outline([corner([0, 0], r = 5), corner([60, 0], r = 5), corner([60, 40], r = 5), corner([0, 40], r = 5)]);
    part("Panel") honeycomb_panel(edge, h = 2, cell = 6);
    check(thickness("Panel") >= 1, "the walls stay printable");"#,
    ),
];

/// One definition of std, read from its source.
struct Def {
    /// `screw`, or `screw.bolt` for a member of a component.
    name: String,
    kind: &'static str,
    /// The parameter list as the evaluator accepts it: `length, head="socket", fit=`.
    params: String,
}

/// `a = 1, b = undef` as written in the source becomes `a=1, b=`.
fn tidy_params(src: &str) -> String {
    let mut parts = Vec::new();
    let (mut depth, mut start, mut in_str) = (0i32, 0usize, false);
    let bytes = src.as_bytes();
    for (i, c) in bytes.iter().enumerate() {
        match c {
            b'"' => in_str = !in_str,
            b'(' | b'[' if !in_str => depth += 1,
            b')' | b']' if !in_str => depth -= 1,
            b',' if !in_str && depth == 0 => {
                parts.push(&src[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&src[start..]);
    parts
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((n, d)) if d.trim() == "undef" => format!("{}=", n.trim()),
            Some((n, d)) => format!("{}={}", n.trim(), d.trim()),
            None => p.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn defs() -> &'static [Def] {
    static DEFS: std::sync::OnceLock<Vec<Def>> = std::sync::OnceLock::new();
    DEFS.get_or_init(|| {
        let mut out = Vec::new();
        let mut owner: Option<String> = None;
        for line in STD_SOURCE.lines() {
            if line == "}" {
                owner = None;
                continue;
            }
            let (text, member) = match line.strip_prefix("    ") {
                Some(t) if owner.is_some() && !t.starts_with(' ') => (t, true),
                _ => (line, false),
            };
            if line.starts_with(' ') && !member {
                continue;
            }
            let Some((kind, rest)) = ["function", "module", "component"].iter().find_map(|k| text.strip_prefix(k).and_then(|r| r.strip_prefix(' ')).map(|r| (*k, r))) else {
                continue;
            };
            let Some(open) = rest.find('(') else { continue };
            let name = rest[..open].trim();
            if name.starts_with('_') || name.is_empty() {
                continue;
            }
            // the matching `)`
            let (mut depth, mut close, mut in_str) = (0i32, None, false);
            for (i, c) in rest.bytes().enumerate().skip(open) {
                match c {
                    b'"' => in_str = !in_str,
                    b'(' if !in_str => depth += 1,
                    b')' if !in_str => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(close) = close else { continue };
            let params = tidy_params(&rest[open + 1..close]);
            let full = match (&owner, member) {
                (Some(o), true) => format!("{o}.{name}"),
                _ => name.to_string(),
            };
            if kind == "component" && !member {
                owner = Some(name.to_string());
            }
            out.push(Def { name: full, kind, params });
        }
        out
    })
}

/// A bare member name (`bolt`) stands for `screw.bolt` when only one component has it and
/// nothing built in has that name.
fn resolve(name: &str) -> Option<&'static Def> {
    if let Some(d) = defs().iter().find(|d| d.name == name) {
        return Some(d);
    }
    if name.contains('.') {
        return None;
    }
    let mut found = defs().iter().filter(|d| d.name.split_once('.').is_some_and(|(_, m)| m == name));
    match (found.next(), found.next()) {
        (Some(d), None) => Some(d),
        _ => None,
    }
}

/// Every public name of std, in source order: `screw`, then its members as `screw.bolt`.
pub fn std_names() -> Vec<&'static str> {
    defs().iter().map(|d| d.name.as_str()).collect()
}

/// Help for a std name: `screw`, `screw.bolt`, or a member name alone when it is unique
/// (`bolt`). `std` gives the overview of the whole library.
pub fn std_help(name: &str) -> Option<&'static str> {
    if name == "std" {
        return Some(STD_REFERENCE);
    }
    let d = resolve(name)?;
    STD_HELP.iter().find(|(n, _)| *n == d.name).map(|(_, h)| *h)
}

/// `screw(size)`, or `screw(size).bolt(length, head="socket", threaded=false, fit=, lift=0)`
/// for a member, with the parameters read from the library's source.
pub fn std_signature(name: &str) -> Option<String> {
    if name == "std" {
        return Some("use <std>".to_string());
    }
    let d = resolve(name)?;
    Some(match d.name.split_once('.') {
        None => format!("{}({})", d.name, d.params),
        Some((owner, member)) => {
            let o = defs().iter().find(|x| x.name == owner)?;
            // the component's required parameters; the optional ones are on its own page
            let all: Vec<&str> = o.params.split(", ").collect();
            let required: Vec<&str> = all.iter().copied().filter(|p| !p.contains('=')).collect();
            let short = if required.len() < all.len() { format!("{}, ...", required.join(", ")) } else { required.join(", ") };
            format!("{owner}({short}).{member}({})", d.params)
        }
    })
}

/// What a std name is: "function", "module" or "component".
pub fn std_kind(name: &str) -> Option<&'static str> {
    resolve(name).map(|d| d.kind)
}
