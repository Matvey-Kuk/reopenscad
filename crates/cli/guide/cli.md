Commands

  check FILE              build, validate, find collisions, run checks
  info FILE               parts, joints, states, checks, parameters, definitions, with lines
  measure FILE [EXPR...]  evaluate expressions, or run FILE's measurement file
  members FILE            a lightened or suggested shape (or --part NAME) as nodes and members with
                          sizes; --code as strut()s, --cut x=N a section (`guide drawover`)
  export FILE -o OUT      .stl, .3mf, .glb or .step; each part, or piece of a split part, in print pose
  render FILE... -o PNG   views, sections, height and difference maps (`render --help`);
                          --diff prints the numbers `compare` prints; --range N fixes its colours
                          --field strength|movement|stress --setup NAME uses stored check results
                          --exaggerate N draws the movement N times larger (default 10, 0: unbent)
                          --flow NAME draws a stored airflow: --show streamlines (default), or a
                          slice of speed|pressure|temperature at --cut x|y|z=N
                          --over PART draws the shape lighten() suggests as a ghost over the part;
                          with --diff coloured by the distance to it
  scan FILE.stl           what a scan or mesh file holds: size, pose, planes, cylinders (`scan --help`)
  compare A B             how far two designs, parts or mesh files differ, worst places first
  open [FILE]             the viewer in the browser; rebuilds and updates on every save
  comments FILE           comments pinned to the model: list, --add "text", --reply ID "text",
                          --resolve ID ["text"] (`guide comments`)
  guide [TOPIC]           this reference; `guide reference` lists every built-in, `guide NAME` one

Options
  -D name=value        replace a top-level variable (check, info, measure, export)
                       also in files the design uses, when they include the same parameter file
  -D name=a:step:b     check only: try a range; one row per value, then the checks that fail or change
  --expr 'lid();'      check only: build these statements in place of the file's own; its
                       variables and modules stay, its parts and checks are not run
  --also 'check(...);' check only: add statements after the file's last line; they see its parts
  --all                check only: list every check, passing too, with its measured value and limit
  --part NAME          limit what is shown or exported (also FILE#NAME); a piece of a split
                       part is named like a part: --part "Body 1"
  --state NAME         the arrangement shown or measured in
  --with @REV          measure only: the same measurements on a git revision, and the change
  --json               the complete result as one JSON object on stdout; stable field names
  --timeout SECONDS    stop and exit 2
  --printer NAME       check: every part or piece must fit this printer in print pose.
                       export to .3mf: lay the parts out on plates that fit it.
  --slice              with check --printer: confirm by running the slicer
  --force              export even though a check fails or is unknown
  --no-cache           do not use the .cache directory next to the design
  --timings            where the time went and the slowest checks, on stderr
  --jobs N             number of threads
  --only NAME          check: solve only this loads(), flow() or "lighten Part" (repeatable);
                       the only way to run a flow() with manual=true
                       (export itself solves lighten() only; strength is solved by check)
  --no-solve           check, measure, export: do not start a strength, airflow or lighten
                       solve; stored results still count, the rest is unknown
  --solve-limit SECONDS  stop one solve after this long (default 600); its checks are unknown,
                       the rest of the report stays. For lighten() it is the time of all its
                       setups together (default 1800 for each); see `guide lighten`
  --big                allow a solve that needs more than 4 GB of memory

Output
  - The first line is the answer: PASS / FAIL / ERROR, counts, time. When a simulation
    could not run, the last line says so again, with the exit code.
  - Then one line per problem: what, by how much, a point in mm, file:line.
  - Results go to stdout. Warnings, echo() output, progress and timings go to stderr,
    each line once per run.
  - Repeated warnings are merged (×N). A shortened list says how much was left out.
  - Checks always see the whole assembly; --part and --state only limit what is listed.

Printers
  reopenscad check --printer list            every profile of the installed slicers (Bambu
                                             Studio, OrcaSlicer, PrusaSlicer) with the size an
                                             object may have on it; no design file needed
  reopenscad check FILE --printer "H2D 0.4"  a profile by name: any words that single it out
  reopenscad check FILE --printer 256x256x256   a bed given by its size, X x Y x height in mm;
                                             needs no slicer
  - In the list, profiles that differ only in the nozzle and have the same size share a line.
  - No bed is ever guessed: an unknown name is an error that shows the nearest names.
  - --slice needs a slicer's profile, not a bare size.

Exit codes
  0  pass (a file without checks passes if it builds: it proves nothing more)
  1  a check failed or is unknown
  2  the design did not build
  3  bad usage

Export
  - Refuses to write when a check fails or is unknown, unless --force.
  - Never writes an invalid mesh: a shape whose surface passes through itself, or a part
    with a speck of no volume beside it, stops the build before anything is written.
    `ref` parts are never exported.
  - STL: one file; with several parts, one file per part (OUT-Part.stl).
  - 3MF, GLB, STEP: one file, one object per part, side by side on the plate, with part colours.
  - 3MF with --printer NAME (or a size): plates that fit that printer, each part turned
    about Z only if it must be; OUT-plate1.3mf, OUT-plate2.3mf when one plate is not enough.
    Without --printer the one plate is as large as the parts need, and the WROTE line says so.
  - STEP has true flat faces; curves stay faceted.
  - The WROTE line says what was written.

Sharing a design
  - When the person wants to share a design with others, the best way is a pull request to
    https://github.com/Matvey-Kuk/reopenscad that adds it under `designs/`, one folder per
    design: the .reopenscad files it needs, its measurement file, and a picture from
    `render`. Leave out `.cache` and the comments file. Ask before opening the pull request.
  - The viewer's "Designs" link opens that folder.

Viewer and comments
  - While the person has the viewer open, it shows them what you run on the design: a
    banner while a command works, its result, and the places `check` and `measure EXPR`
    measured, pulsing on the model. Nothing to do for it; `--no-cache` runs are not shown.
  - Simulations (`loads()`, `flow()`) have their own list there, with what came out. Checks that
    rely on one name it. A click shows the result, bending 10 times enlarged. While `check`
    solves, the page shows how far it is, and opens the result when it is done. The page
    never solves by itself.
  - After an edit the page says "not simulated" and "ask the agent to run check", not FAIL:
    run `check` before you hand over. On the command line it is unknown, exit code 1.
  - `open` shows the design in the one viewer for all designs, on 127.0.0.1 only; the address
    names the file, and without a file it is the list of opened designs. It starts the viewer
    when none runs, and keeps running either way: leave it in the background. Only files given
    to `open` are shown. `--port N` is a separate viewer.
  - `open FILE --link` only answers: SHOWN with the link (exit 0), or NOT SHOWN with the command
    that opens it (exit 1). While a viewer runs, `check` says the same at its end; in --json it is
    `viewer`: running, open, link, command. Never write a link yourself (`guide start`).
  - The viewer watches the design, the files it includes or imports, its measurement file and
    its comments. Results solved by another version of reopenscad show as out of date.
  - A save that does not build keeps the last good model on screen, marked out of date,
    with the error.
  - Comments are pinned to a point in the page and live in NAME.comments.json next to
    the design. `check` says when some are open. Answer with
    `comments FILE --reply ID "text"`, close with `--resolve ID ["text"]`, ask the person
    something with `--add "text" --at x,y,z` (`guide comments`).
  - The page's contract with the server is served at /API.md.

Import
  import("file") reads STL, OBJ, 3MF (a solid; it must be closed and must not pass
  through itself, else the build fails naming the place) and SVG, DXF (a 2D shape;
  mm; SVG px are 1/96 inch; an open DXF outline is an error naming the gap).
  Paths are relative to the file that calls import().

Cache
  `.cache/` next to the design holds finished geometry and solver results. It is always safe
  to delete; deleted solver results take their time again.
