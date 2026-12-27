Measuring

Two ways, the same functions.

On the command line: one or more expressions
  $ reopenscad measure case.reopenscad 'gap("Case", "Lid")' 'thickness("Lid")'
  gap("Case", "Lid") = 0 at [2.3, 2.3, 26.0] (Case against Lid)
  thickness("Lid") = 2 at [0.0, 0.0, 30.0]
  An expression sees the design's variables, functions and finished parts. When the value is
  a number that one measurement gave, the place it was measured follows, as in a check.
  --state NAME measures in that state. --json has `value`, `at` and `marks`.
  A mark with a `to` is a distance: it was measured from `at` to `to` (gap, thickness, thinnest,
  a blocked travel, deflection, displacement; deviation: its worst place).

A measurement file: a table you can rerun after every change, and the person's key numbers
  For `vat.reopenscad` the file is `vat.measure.reopenscad`, next to it. Same language; it
  builds no geometry and prints one row per row() call.

    function width(t, z) = fit_rrect(t, z=z).size[0];
    for (z = [5, 15, 28])
        row(str("body width at z=", z), scan=width(raw, z), model=width("Vat", z));
    row("floor", scan=fit_plane(raw, in=[[-10, -10, 1], [10, 10, 3]]).rms);

  $ reopenscad measure vat.reopenscad
                        scan  model  difference
  body width at z=5    59.98     60       +0.02
  ...

  row(label, name=value, ...)
    - The label, then any number of named cells. Each name becomes a column, in the order
      first seen; a row without that name shows `-` there.
    - `difference`: when a row has cells named `scan` and `model` and both are numbers, it is
      model minus scan. Other named cells on the row (rms=, coverage=, n=) are extra columns
      and do not change that. A row of exactly two cells under other names, both numbers,
      gives the second minus the first. Any other row shows `-`. The column appears when at
      least one row has a difference.
    - A cell can hold a number, a point, a string or a list; only numbers have differences.

  display(label, value, unit=): the few numbers the person sees
    The viewer shows only display() lines, as "Key numbers" above the checks. The row()
    table is yours: it prints on the command line and never appears in the viewer.

      display("Size", bounds("Case")[1] - bounds("Case")[0], unit="mm");   // 80 x 50 x 30 mm
      display("Reduction", ratio, unit=":1");                              // 5:1
      display("Lid fit", gap("Lid", "Case"), unit="mm");

    - Optional. A design without display() shows no "Key numbers" at all.
    - Show only what the person would ask about first: the overall size, the one ratio or
      capacity the design exists for, the fit or tolerance that decides whether it works.
    - Three to six lines is right. The viewer shows at most 8 and `measure` warns beyond
      that. No per-part volumes, triangle counts, intermediate dimensions or anything a
      check already says: those are rows.
    - Short labels in plain words ("Size", "Wall", "Tooth clearance"), a number or a list
      of numbers as the value, the unit in `unit=`. A list shows as 80 x 50 x 30.

  What it can use
    - The design's top-level variables and functions (so `raw`, `wall`, `width(...)`).
    - A scan value, or a part by name: `ray("Vat", ...)`, `fit_rrect("Vat", z=10)`.
    - Scans: section, points, ray, heights, the fits (fit_line, fit_plane, fit_circle,
      fit_cylinder, fit_rrect, fit_poly, fit_patch), deviation.
    - Parts: bounds, volume, area, gap, overlap, overlaps, travel, thickness, overhang, edges.
    - Solved values: safety, deflection, displacement, bend, stress, reaction, mass. They, and
      what is computed from them, print with their band (`1.48 ± 0.10`) and are kept, so a
      second question about the same loads is instant. In an expression the parts stand in
      the state of the setup it reads; a file is read in one state, so a setup of another
      state needs --state.
    - Airflow: flow_rate, speed, direction, pressure_drop, temperature, drag and the others of
      `guide airflow`, in the same way.
    - `reopenscad guide NAME` gives one function's arguments and what it returns.

  Fits return records: read `.rms` (how far the points scatter from the fit, mm) and
  `.coverage` (how much of the shape the points cover, 0 to 1) next to the value, e.g.
    c = fit_circle(raw, z=11, in=[[10, 10], [30, 30]]);
    row("boss", d=c.d, rms=c.rms, coverage=c.coverage);

Unknown
  - A value that cannot be measured is `unknown`, never a guess: a ray that misses and is
    indexed (`ray(...)[0]`), a fit whose points scatter too much, a wall of a scan (a scan is
    not a solid), a grid cell the scan does not cover.
  - The cell shows `unknown`; the other cells and rows still print. Each distinct reason is
    printed once under the table, with the rows and columns it applies to:
      unknown  fit_circle of scan "vat.stl": the points scatter by 3.1 mm ...
               in boss (d, rms)
  - Arithmetic with an unknown is unknown. Statistics over a list with unknowns are unknown
    unless given skip_unknown=true: median(list, skip_unknown=true).
  - `measure` exits 1 when any value is unknown, 0 otherwise.

Before and after
  $ reopenscad measure vat.reopenscad --with @HEAD~1
  The same table, with a column for the other git revision and the change, for the columns
  that differ. The measurement file is the one in the working tree.

In checks
  Keep the measurements that matter as checks in the design; `check` runs them every time:
    check(thickness("Case") >= 1.6, "walls are printable");
  `check FILE --all` lists every check with what it measured and its limit.
  `check FILE --also 'check(gap("Case", "Lid") >= 0.2, "try");'` runs an extra check against
  the real parts without editing the file.
