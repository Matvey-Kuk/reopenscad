Split: cut a part that is too large into pieces that plug together

  part("Body") body();
  split("Body", at=frame([150, 0, 0], [0, 90, 0]));              // one cut, across X at x = 150
  split("Body", at=[frame([100, 0, 0], [0, 90, 0]), frame([200, 0, 0], [0, 90, 0])], pins=3);

  split(part, at, pins=2, fit=0.2, pin_d=, pin_len=, print=)

The cut
  - Each frame in `at` cuts along its own XY plane. `frame(origin, [0, 90, 0])` is a plane
    across X; `[90, 0, 0]` across Y; no rotation, a horizontal plane.
  - A part is split once; several cuts go in one split as a list of frames.
  - A plane that cuts nothing is an error.

Which piece is which
  - Pieces are named "Body 1", "Body 2", ... After a cut, what lies below the plane (the
    frame's -Z side) comes first, then what lies above. For `frame([150, 0, 0], [0, 90, 0])`
    the frame's Z points along +X, so "Body 1" is the x < 150 side.
  - A later cut replaces each piece it cuts by its parts, in the same order, in place.
  - A cut that leaves more than two bodies (across both legs of a U) gives one piece per
    body; a note says so. `info FILE` lists the pieces with their sizes.

Pins
  - `pins=` is per connected area of each cut face, not per cut: a cut through a hollow box
    has one ring-shaped area and gets `pins` pins; a cut through two separate legs has two
    areas and gets `pins` in each. `pins=0` only cuts.
  - The piece below the plane carries the pegs; the piece above has the holes.
  - `fit=` is the clearance on the radius between peg and hole (the hole is larger).
  - `pin_d=`: pin diameter. Left out: half the radius of the largest circle that fits in
    the cut face, at least 2 and at most 8 mm, less if a hole would come nearer than 1.2 mm
    to a wall; under 1.5 mm the split is refused, and the error says what would fit.
  - `pin_len=`: how far the peg stands out. Left out: equal to the diameter (shorter when
    the other piece is too thin for the hole).

Print pose
  - Left to itself, each piece gets the pose with the least unsupported area out of: its
    cut face down (pegs up for a piece with pegs), and each of its six sides down. Poses
    within 50 mm² of the least count as equal, and the lowest of them wins.
  - `print=` overrides it: one [x, y, z] rotation per piece, in piece order, the same as
    `print=` of a part: `split("Body", at=..., print=[[0, 0, 0], [180, 0, 0]])`.
  - `info FILE` shows which pieces have a written pose. `check` notes a piece with more
    than 50 mm² of overhang; `overhang("Body 2")` gives the number, `render --print` the picture.

Using the pieces
  - Checks, overlaps() too, see the whole part, where it sits in the assembly.
  - A piece's name works wherever a part's does: `thickness("Body 1")`, `bodies("Body 2")`,
    `--part "Body 1"`, `FILE#Body 1`, `export --part "Body 2"`.
  - `overhang("Body")` and `overhangs("Body")` of a split part are those of its pieces,
    each in its own print pose (the sum, and the patches with the piece they are on).
  - `export`, `check --printer` and `render --print` work on the pieces.
