Language: OpenSCAD syntax, not compatible with .scad files. mm, degrees, Z up.

Values       numbers, strings, true/false, lists, ranges [a:step:b], records (r.field),
             functions, outlines, frames, undef
Definitions  name = value;   function f(x, k=2) = ...;   module m(x) { ... }
             component c(x) { ... }   children()
Control      if/else, for, let, a ? b : c, list comprehensions, recursion
Files        include <file> (everything), use <file> (modules, functions, components)
Output       echo(...), assert(condition, "message")

A name is assigned once per scope. Unknown names, wrong arguments, mismatched types and
out-of-range indexes are errors with a source line.

2D   square(size, r=, chamfer=)  circle(d=)  ellipse(d=[x, y])  sector(d, angle)
     ngon(n, d= | flats=)  slot(from, to, d)  band(outline, a, b)  polygon(points)
     text(...)  offset(r= | delta=)  projection()
3D   cube(size, r=, chamfer=)  sphere(d=)  torus(d, tube)
     cylinder(h, d, r=, chamfer=)  cylinder(h, d1=, d2=)  cylinder(from=, to=, d=)
     tube(h, d, wall)  capsule(from, to, d)  wedge(size)  polyhedron(points, faces)
     half(frame): everything below a plane; only inside difference() or intersection()
     strut(points, d, wide=, across=): bar or rib along a smooth curve (`guide drawover`)
2D to 3D     linear_extrude(h, chamfer=[bottom, top] | fillet=, twist=, scale=)
             rotate_extrude(angle)
Combine      union  difference  intersection  hull
             blend(r): a union with every corner between its children rounded
Move         translate  rotate  scale  mirror(v, copy=)  multmatrix  color

`cylinder(h, d=10, r=1)` rounds the rims by 1; `cylinder(h, r=5)` alone is a radius.
2D and 3D shapes cannot be mixed in one operation.
`$fe` = largest curve error in mm (default 0.02). `$fn` = exact segment count instead.
  - A circle of radius r gets n = ceil(PI / acos(1 - $fe / r)) segments, rounded up to a
    multiple of 4, at least 8. r = 5 at the default gives 36. Its corners lie on the true
    circle, so its area is n/2 * r^2 * sin(360/n) and a cylinder's volume is that times h:
    a little less than PI r^2 h, by a known amount.
  - `$fe` is in mm, not a share of the size: a design scaled to 1/100 needs `$fe` scaled
    too (`$fe = 0.0002;`), or its circles become octagons.
  - Spheres and other doubly curved surfaces use `$fe / 2` in each direction.

wrap(d): bend flat geometry around a cylinder of diameter d standing on the Z axis
  wrap(d=40) translate([-3, 5, -0.5]) linear_extrude(1.5) text("A", size=8);
  - X of the flat shape becomes the way around. x = 0 lands at the front, the -Y side, at
    [0, -d/2]. +X runs to the right as seen from outside (counter-clockwise from above);
    d * PI of X is one full turn.
  - Y becomes the height: world Z.
  - Z becomes the distance from the cylinder's surface, + outward: z = 0 lies on it.
  - A point (x, y, z) goes to ((r + z) sin a, -(r + z) cos a, y), r = d / 2, a = x / r radians.
  - The example puts the letter upright on the front of a 40 mm cylinder, 5 mm up, sunk
    0.5 mm and standing 1 mm proud. One full turn or more is an error: leave a gap.

Outlines
  side = outline([[0, 0], corner([80, 0], r=6), corner([80, 30], chamfer=2),
                  arc(through=[40, 42], to=[0, 30])]);
  linear_extrude(4) polygon(side);

Frames: a position and an orientation
  corners = grid([2, 2], [70, 40]);      // four frames, centred
  place(corners) cylinder(h=6, d=5);     // four copies
  frame(origin, rotate)   around(n, d)   along(path, n)   apply(f, point)   attach(a, to=b)

Components bundle dimensions, frames and shapes; everything inside is readable:
  component hinge(width, d=5) { axis = frame([0, 0, d], [0, 90, 0]); module leaf() { ... } }
  h = hinge(40);   place(rim) h.leaf();   echo(h.axis);

`reopenscad guide status` lists the shapes this build cannot make yet.
