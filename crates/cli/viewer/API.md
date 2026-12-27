# Viewer server API

`reopenscad open [FILE]` shows a design on `http://127.0.0.1:PORT/?file=/abs/path`. One
viewer serves all designs: the first `open` is the server, a later one gives it its file.
Everything the page needs comes from the paths below, on the same origin.
Field names are stable. New fields may be added; ignore fields you do not know.

Start it for work on the page:

    reopenscad open case.reopenscad --no-browser --port 7373 --assets path/to/page

The first line on stdout is
`VIEWER  http://127.0.0.1:7373/?file=/abs/case.reopenscad  case.reopenscad  (Ctrl-C stops)`,
or `(in the viewer that runs already)` at the end when one took the file. That `open` keeps
running and takes the viewer's place, at the same address, when it stops.
A newer build takes the place of an older viewer, with its designs; an older build never takes
that of a newer one, also not after it stops. A viewer started with `--assets` stays, unless a
newer `open` names the same folder. `open` says so on stderr, with the command that stops it.
`--port N` is a separate viewer on that port, with its own list. `--port 0` picks any free
port, and no other `open` finds it. Without `--port` it takes 7373 or the next free one.

## Which design

- Every request below `/api/` takes `file=`, the design's absolute path as `/api/designs`
  gives it. Without it: the only design when there is one, else `400 no_file`. The examples
  below leave it out.
- Only designs given through `open` are served. Below `/api/` any other path is `403 not_opened`,
  with the `command` that opens it (or `null`); `404 no_such_file` when it ends in `.reopenscad`
  and is not there; `404 file_gone` when an opened one was moved or deleted.
- The page itself, `/?file=...`, is `404` in all these cases. It shows the reason. A request that
  does not accept `text/html`, such as one of `curl`, gets it as plain text, with the command.
  Never build such an address by hand: `reopenscad open` prints it.
- One exception, a study: a file in the same folder that includes an opened design, directly
  or through others (`include`, `use`), is taken in by itself once a command of the CLI has
  worked on it. Sharing a library is not enough.
- The list is kept in the person's cache folder, so addresses still work after a restart.
- Each design has its own revisions, comments, results and events. One that no page has asked
  about for 10 minutes is put down, and built again when asked for. `run` in the status is
  another one then: revisions count from the start again.

### `GET /api/designs`

The opened designs, the last opened first. `last` is `null` before the first build.

```json
{"program":{"id":"9af754e","built":1798395964},
 "designs":[{"path":"/abs/case.reopenscad","name":"case.reopenscad","folder":"/abs","opened":"2026-12-27T12:00:00Z","building":false,"of":null,
 "last":{"result":"pass","summary":{"parts":2,"simulations":1,"checks":2,"passed":2,"failed":0,"unknown":0,"not_simulated":0,"out_of_date":0}}}]}
```

`program` is the build that serves: the start of the hash in `reopenscad --version`, and when it
was built, in seconds. `GET /api/status` has it too; load the page anew when `built` changes.

`of` is the path of the nearest opened design that this one includes: it is a study of it. A
library without parts does not count.

`not_simulated` counts the checks that wait for a simulation, `out_of_date` those of them whose
simulation had a result before the design or the solver changed (not those that read a flow()
with manual=true: a plain `check` would not bring them up to date).

### `GET /api/running`

What is being simulated now, over all opened designs. For pages that nobody sees, which hold no
event stream: it wakes no design. The answer may be a second old.

```json
{"running":[{"path":"/abs/arm-air.reopenscad","about":["/abs/arm.reopenscad"],"runs":[]}]}
```

`about`: the opened designs that this one includes. `runs`: as in "Progress of a simulation", only
those that run.

### For `open` only: `GET /api/viewer`, `POST /api/open`, `POST /api/quit`

`GET /api/viewer` answers `{"viewer":"reopenscad"}`. The other two need the header
`X-Viewer-Token` with the secret from `viewer-PORT.json` in the cache folder (readable by its
owner only), and refuse every request that a browser sends, also from the viewer's own page.
`open` body: `{"path":"/abs/case.reopenscad","cache":true,"threads":null}`. `quit` ends the
server, so that a newer reopenscad takes its place.

## Rules for the page

- **Same origin only.** Use relative URLs (`/api/design`). The server sends no CORS headers.
- **No inline scripts.** HTML is served with
  `Content-Security-Policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; worker-src 'self' blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'`.
  Scripts must be files (`<script src="app.js">`, modules are fine). Inline `style` is allowed.
  No CDN, no web fonts from other hosts.
- **POST bodies are JSON** and must be sent with `Content-Type: application/json`
  (anything else is `415`). `DELETE` needs no body.
- The page cannot be put in a frame.

## Static files

| Request | Answer |
|---|---|
| `GET /`, `GET /?file=…` | `index.html`: the list of opened designs, or the named one |
| `GET /dir/file.ext` | that file of the page |

- Built in: every file under `crates/cli/viewer/static/` at compile time (files whose
  name starts with `.` are left out). Replace the placeholder files there.
- `--assets DIR`: the files are read from `DIR` on every request instead (no rebuild
  of the binary). The built-in files are then not served.
- Path segments may not be empty, start with `.`, or contain `\`, `:` or control
  characters. Anything else is `404`. Links that lead out of `DIR` are not followed.
- Content types by extension: `html`, `css`, `js`/`mjs` (`text/javascript`), `json`,
  `map`, `svg`, `png`, `jpg`/`jpeg`, `gif`, `webp`, `ico`, `wasm`, `woff`, `woff2`,
  `ttf`, `txt`/`md`; anything else is `application/octet-stream`.
- All answers carry `Cache-Control: no-store`, except meshes (see there).

## Revisions and state

- `revision`: counts build attempts, from 1. Every save of a watched file makes one.
- `model_revision`: the revision of the model now served (the last build that
  succeeded), or `null` before the first one.
- `out_of_date`: `true` when the last save did not build, so the model shown is older
  than the files. Show the error and mark the view.
- `comments_revision`: counts changes of the comments file.

Watched files: the design, every file it includes or imports, its measurement file
(`NAME.measure.reopenscad`), its comments file (`NAME.comments.json`). They are polled
every 200 ms.

### `GET /api/status`

```json
{"run":"6639c4b90c466","revision":3,"model_revision":3,"status":"ok","building":false,"build":null,"out_of_date":false,"error":null,"comments_revision":2}
```

- `status`: `"starting"` (first build still running), `"ok"`, `"error"`.
- `building`: `true` while a rebuild runs (`status` still describes the last finished one).
- `build`: the build that runs, or `null`: `{"why":"save","elapsed":0.4,"expected":3.2}`. `why` is
  `first` (the design was just taken up), `save` (a file changed) or `results` (a simulation
  ended). `expected`: seconds, the middle one of the last three builds of that kind at about this
  size, or `null` without any. Builds under 0.15 s are not counted.
  The times are kept in `.cache/pace/` next to the design.
- `error`: `null`, or

```json
{"message":"part() has no parameter `color`; its parameters are name, print, ref",
 "kind":"unknown-name",
 "file":"/abs/path/case.reopenscad","line":2,"column":14,
 "at":null,"part":null,"joint":null,"not_implemented":false,
 "notes":[{"message":"...","location":"case.reopenscad:12"}]}
```

`file`, `line`, `column` may be `null` (an error with no place). `at` is a point
`[x,y,z]` in mm or `null`. `notes` are further lines of the same error (may be empty).

### `GET /api/events` (Server-Sent Events)

Use `new EventSource("/api/events")`. On connect the server sends one `state` event and
one `comments` event at once, then one of each kind whenever it changes.
A comment line `: ping` is sent every 15 s. Each event has an `id:` (a counter).

| Event | `data` (one line of JSON) | Sent when |
|---|---|---|
| `state` | exactly the object of `GET /api/status` | a build starts (`building:true`), a build ends, comments change |
| `comments` | `{"comments_revision":2,"open":1}` | the comments file changes (by the page, the CLI or an editor) |
| `progress` | `{"runs":[...]}`, see "Progress of a simulation" | at once on connect, then while a command solves, and when it ends or dies |
| `related` | `{"files":[...]}`, see "Studies" | at once on connect, then when something on a related file changes (looked at once a second) |

### Studies

`related` tells a design's page about its studies, and about files it includes while a command
works on them:

```json
{"files":[{"path":"/abs/arm-air.reopenscad","name":"arm-air.reopenscad","study":true,"opened":true,
 "last":{"result":"pass","summary":{"simulations":2}},"command":{"command":"check","started":1798392513.6,"progress":"..."},"runs":[]}]}
```

`study` is false for a file that this design includes. `command` is the newest one that still
runs, or `null`; `runs` are as in "Progress of a simulation"; `last` as in `/api/designs`. Their
geometry and results are not merged into the design: link to the page of the file.

What to do:

- `state` with a new `model_revision`: fetch `/api/design`; fetch the meshes whose
  `etag` changed; fetch `/api/sources` again.
- `state` with `out_of_date:true`: keep the model, show `error`, mark the view.
- `comments`: fetch `/api/comments`.

## The design

### `GET /api/design`

The fields of `/api/status`, plus:

```json
{
  "file": "case.reopenscad",
  "path": "/abs/path/case.reopenscad",
  "comments_file": "/abs/path/case.comments.json",
  "open_comments": 0,
  "model": null
}
```

`model` is `null` until a build succeeds. After that it stays the last good model:

```json
{
  "revision": 3,
  "built": "2026-12-25T15:06:06Z",
  "seconds": 0.0265,
  "result": "fail",
  "summary": {"parts":3,"checks":2,"passed":1,"failed":1,"unknown":0},
  "parts": [ ... ],
  "states": [ ... ],
  "parameters": [ ... ],
  "checks": [ ... ],
  "assemblies": [ ... ],
  "warnings": ["text", "..."],
  "files": [{"path":"/abs/path/case.reopenscad","name":"case.reopenscad"}]
}
```

- `result`: `"pass"`, `"error"` (a simulation could not run and no check reads it: `errors`
  has its `simulation`, `message` and `location`), `"fail"` (a check failed), `"unknown"` (nothing
  failed, but a check could not be decided). Never treat `unknown`
  as a pass.
- `files`: the files this model uses (design, includes, imports, measurement file if
  present). Only these can be read through `/api/file`.

**Part**

```json
{"index":1,"name":"Lid","ref":false,"dimension":3,
 "color":null,
 "bounds":[[0,0,21],[40,30,23]],
 "triangles":12,"vertices":8,"volume":2400,"area":2680,
 "print":[180,0,0],
 "print_matrix":[1,0,0,0, 0,-1,0,0, 0,0,-1,23, 0,0,0,1],
 "file":"/abs/path/case.reopenscad","line":6,
 "mesh":{"url":"/api/parts/1/mesh","etag":"\"0e207de33fc4d13acc1fcebdc4bfc82f\"","bytes":332}}
```

- `index`: the part's number in this model; use it in mesh URLs. It can change between
  revisions; `name` is the stable identity.
- `ref`: a reference part (bought part, not printed).
- `dimension`: 3, or 2 for a flat part.
- `color`: `[r,g,b,a]`, each 0 to 1, or `null` (pick one by index).
- `bounds`: `[[minx,miny,minz],[maxx,maxy,maxz]]` in assembly coordinates, state
  `assembled`; `null` for an empty part.
- `volume` mm3, `area` mm2 (for a 2D part: `volume` 0, `area` its area).
- `print`: the rotation `[x,y,z]` in degrees written in `part(print=)`, or `null`.
- `print_matrix`: places the part on the print bed (rotated, lowest point at z = 0).
- `mesh.etag`: changes only when the part's geometry changes.

**Matrices** are 16 numbers, row by row: `[m00,m01,m02,m03, m10,...]`; the translation is
at positions 3, 7, 11. (For three.js: `new Matrix4().set(...m)`.) They apply to mesh
coordinates, which are assembly coordinates in mm, Z up.

**State**

```json
{"name":"open","parts":[
  {"part":"Case","index":0,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],"hidden":false},
  {"part":"Lid","index":1,"matrix":[1,0,0,0,0,1,0,0,0,0,1,30,0,0,0,1],"hidden":false},
  {"part":"Pin","index":2,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],"hidden":true}]}
```

The first state is always `assembled` (identity matrices). Every state lists every part.

**Parameter**

```json
{"name":"wall","value":2,"text":"2","file":"/abs/path/case.reopenscad","line":1}
```

`value` is JSON (number, string, boolean, array); `text` is the same as source text.
The server has no endpoint to change a parameter: the file is the truth.

**Check**

```json
{"index":1,"message":"walls are stiff","status":"fail",
 "detail":"thickness 2 < 2.5","margin":-0.5,
 "at":[1.0,5.94,11.98],"state":"assembled",
 "condition":"thickness(\"Case\") >= 2.5",
 "file":"/abs/path/case.reopenscad","line":10}
```

- `status`: `"pass"`, `"fail"`, `"unknown"`.
- `detail`: the measured value against the limit, as text; for `unknown`, the reason.
- `margin`: how far inside (positive) or outside (negative) the limit, or `null`.
- `at`: the point in mm where it was measured (assembly coordinates, in `state`), or `null`.
- Only one point is known per check today; the second point of a gap and the blocking
  part of a travel are not exposed yet.

### `GET /api/sources`

```json
{"revision":3,"sources":[
  {"id":1,"file":"/abs/path/case.reopenscad","line":2,"column":1},
  {"id":2,"file":"/abs/path/case.reopenscad","line":2,"column":14}]}
```

Source ids are the per-triangle numbers of the mesh format. `id` n is entry n - 1 of
the list. Ids belong to one model revision: fetch the list again after every new
`model_revision`. Id 0 means "no source" (does not occur in built parts).

### `GET /api/file?path=ABSOLUTE_PATH`

The text of one file of `model.files` (`text/plain; charset=utf-8`). The path must
equal a `path` of that list exactly (percent-encode it). Anything else is `404`.

## Meshes

### `GET /api/parts/{index}/mesh`

`application/octet-stream`, with `ETag`, `Cache-Control: no-cache` and
`X-Model-Revision`. Send `If-None-Match: <etag>` to get `304` with no body when the
part has not changed. Plain `fetch()` does this by itself; or compare `mesh.etag` of
`/api/design` with the one you hold and skip the request.

All values little-endian.

| Offset | Type | Meaning |
|---|---|---|
| 0 | 4 bytes | `RMSH` |
| 4 | u32 | version, 1 |
| 8 | u32 | V, number of vertices |
| 12 | u32 | T, number of triangles |
| 16 | u32 | flags; bit 0: the part is 2D (all z are 0) |
| 20 | f32 x 6 | bounds: min x, y, z, max x, y, z |
| 44 | f32 x 3V | positions: x, y, z per vertex, mm |
| 44 + 12V | u32 x 3T | indices: three vertex numbers per triangle, counter-clockwise seen from outside |
| 44 + 12V + 12T | u32 x T | source id per triangle (see `/api/sources`) |

Total length: `44 + 12 V + 16 T` bytes. The header is 44 bytes, so every array starts
on a multiple of 4 and can be viewed in place:

```js
const buf = await (await fetch(part.mesh.url)).arrayBuffer();
const h = new DataView(buf);
const V = h.getUint32(8, true), T = h.getUint32(12, true);
const positions = new Float32Array(buf, 44, 3 * V);
const indices   = new Uint32Array(buf, 44 + 12 * V, 3 * T);
const sources   = new Uint32Array(buf, 44 + 12 * V + 12 * T, T);
```

- Vertices are shared between triangles and there are no normals. For flat shading,
  un-index the triangles and compute one normal per triangle on the client.
- Positions are f32 (the server computes in f64); do not measure on them. Ask the
  server (`/api/gap`, `/api/section`) instead.
- A 2D part comes as triangles in the plane z = 0, counter-clockwise seen from +Z.
- An empty part has V = 0 and T = 0.

Errors: `404` no such part; `503` `no_model` before the first build.

## Measuring

All answers carry `revision`: the model revision they were measured on.
`state` is optional everywhere and defaults to `assembled`.

### `GET /api/gap?a=NAME&b=NAME&state=NAME`

```json
{"revision":3,"a":"Lid","b":"Case","state":"open","status":"ok",
 "distance":31,"relation":"apart",
 "point_a":[0,0,51],"point_b":[0,0,20],"reason":null}
```

- `relation`: `"apart"`, `"contact"` (distance 0), `"a_inside_b"`, `"b_inside_a"`.
- `distance`: the smallest distance between the surfaces in mm; 0 when they touch or cross.
- `point_a`, `point_b`: the closest points, on `a` and on `b`.
- `status":"unknown"`: could not be measured; `reason` says why, the other values are `null`.
- `400`: a name is missing, both names are the same, or a part is 2D. `404`: no such part or state.

### `GET /api/section?origin=x,y,z&normal=x,y,z&state=NAME&part=NAME&part=NAME`

The outlines where a plane cuts the parts. `part` may be repeated; without it, every
part shown in the state is cut.

```json
{"revision":3,"state":"assembled","origin":[0,0,10],"normal":[0,0,1],
 "parts":[{"part":"Case","index":0,"area":264,"open_chains":0,
   "loops":[[[20,0,10],[40,0,10],[40,30,10],[0,30,10],[0,0,10]],
            [[18,2,10],[2,2,10],[2,28,10],[38,28,10],[38,2,10]]]}]}
```

(Shortened: real loops also hold points along straight edges.)

- `normal` is returned with length 1. A zero normal is `400`.
- `loops`: closed outlines as lists of 3D points in assembly coordinates; the last
  point joins the first (it is not repeated). Outer outlines and holes are both listed;
  fill with the even-odd rule.
- `area`: material area in the plane, mm2. `open_chains`: outlines that did not close
  (0 for a valid solid).
- Parts the plane misses, hidden parts and 2D parts are left out.

### Animated views

`/api/model` carries `animations`: `[{name, line, shots: [{seconds, state, view: [around, up],
zoom, at: [x,y,z] | null, hide: [part names], sim: setup name | null, show: "strength" |
"movement" | "stress" | "off", exaggerate: number}]}]`. `sim` is drawn from stored results only
(never solved for a shot) unless `show` is "off"; `exaggerate` multiplies its movement and is
interpolated between shots. Every shot is complete, the first has
`seconds` 0 and the last shows the same picture as the first. The page lists them after the
states and plays one in a loop when clicked; it never starts one by itself.

### Event `activity`

Sent on `/api/events` at once and whenever a command of the CLI on this design starts or
ends (the CLI appends to `.cache/activity.jsonl` next to a design that has been opened).
The page shows a banner while a command runs, its result for 10 s after, and pulses the
places it measured on the model. Commands from before the page opened are never replayed.

```json
{"now":1798283298.6,"entries":[{"id":"19802-1798283298371","file":"/abs/case.reopenscad",
 "command":"check","args":"case.reopenscad -D wall=1.2","started":1798283298.37,
 "status":"done","result":"fail","finished":1798283298.59,
 "marks":[{"label":"walls are printable","at":[0.6,25,15],"kind":"fail","state":"assembled"}]}]}
```

`status` is `running` or `done`; `result` is `pass`, `fail`, `error` or `usage`; a mark's
`kind` is `pass`, `fail`, `unknown` or `measure`. At most 20 entries, oldest first.

### `GET /api/measurements`

The design's measurement file, evaluated on the served model. The page shows only
`displayed` (the file's `display(label, value, unit=)` lines, at most 8) as "Key numbers"
above the checks; `rows` is the agent's table and is not drawn.

```json
{"revision":3,"file":"/abs/path/case.measure.reopenscad","exists":true,
 "displayed":[{"label":"Size","value":[80,50,30],"unit":"mm","text":"80 x 50 x 30 mm","line":2}],
 "columns":["nominal","model"],
 "rows":[{"label":"case height","cells":{"nominal":20,"model":20},"difference":0,"line":1}],
 "error":null}
```

Without a measurement file: `exists:false`, empty `columns` and `rows`. If the file
does not evaluate: `error` is an object like the one of `/api/status`, `rows` is empty.
A cell that could not be measured is `{"unknown":"reason"}`. `difference` is model
minus the reference column, or `null`.

### `GET /api/deviation`

**Now built: see "Added" at the end, `GET /api/deviation`.** It no longer answers `501`. What stood here before:

Not built yet. Always `501`:

```json
{"error":{"code":"not_implemented","message":"the deviation heatmap is not implemented yet (it is waiting for scans)"}}
```

## Comments

Comments are pinned to a point of the model and stored in `NAME.comments.json` next to
the design. The CLI (`reopenscad comments FILE`) reads and writes the same file; the
server re-reads the file before every change, so neither side loses the other's edits.

**Comment**

```json
{"id":1,
 "part":"Lid",
 "point":[10,5,23],
 "normal":[0,0,1],
 "state":"assembled",
 "text":"too sharp",
 "author":"user",
 "created":"2026-12-25T15:05:52Z",
 "resolved":true,
 "resolved_at":"2026-12-25T15:05:52Z",
 "design":{"revision":3,"mtime":"2026-12-25T15:05:50Z"},
 "replies":[{"author":"agent","text":"rounded it","created":"2026-12-25T15:05:52Z"}]}
```

- `id`: a number, never reused, also after a delete.
- `part`: the part's name, or `null` (a point in space).
- `point`: assembly coordinates in mm, in `state` (so for a part moved by the state,
  it is where the user saw it). `normal`: the surface normal there, or `null`.
- `author`: `"user"` (the page) or `"agent"` (the CLI).
- `design`: the model revision of this server run and the design file's time when the
  comment was made. `revision` is `null` if nothing was built then. Revisions restart
  with every `open`; use `mtime` to compare across runs.
- Times are UTC, `YYYY-MM-DDTHH:MM:SSZ`.

| Request | Body | Answer |
|---|---|---|
| `GET /api/comments` | | `200` `{"comments_revision":2,"file":"/abs/path/case.comments.json","open":1,"comments":[Comment,...]}` in the order of the file (by id) |
| `POST /api/comments` | `{"point":[x,y,z],"text":"...","part":"Lid","normal":[x,y,z],"state":"open"}` | `201` `{"comment":Comment}` |
| `POST /api/comments/{id}/replies` | `{"text":"..."}` | `201` `{"comment":Comment}` |
| `POST /api/comments/{id}/resolve` | `{}` or `{"resolved":false}` or `{"text":"closing words"}` | `200` `{"comment":Comment}` |
| `DELETE /api/comments/{id}` | | `200` `{"deleted":1}` |

- New comment: `point` and `text` are required. `part` (must be a part of the model),
  `normal`, `state` (must be a state; default `assembled`) are optional.
- `author` may be given in any body as `"user"` or `"agent"`; the page leaves it out
  (default `"user"`).
- `resolve`: `resolved` defaults to `true`; `false` reopens. `text`, if given, is added
  as a reply first.
- Errors: `400` empty text, bad point, unknown part or state, bad author, body not
  JSON; `404` no comment with that id; `500` `comments_file` when the file on disk is
  damaged (it is never overwritten; the message names it).

After any change the server sends a `comments` event to every open page.

## Errors

Every error is JSON:

```json
{"error":{"code":"not_found","message":"the design has no part \"Nope\""}}
```

| Status | `code` | When |
|---|---|---|
| 400 | `bad_request` | a parameter or body is wrong, or the request is malformed; the message says which |
| 403 | `forbidden` | the request did not come from the viewer's own page (see Security) |
| 400 | `no_file` | several designs are open and the request does not say which |
| 403 | `not_opened` | the design was never opened here (see Which design); `command` opens it |
| 404 | `no_such_file` | there is no design file at this path |
| 404 | `file_gone` | the design was opened, and its file is not there any more |
| 404 | `not_found` | no such path, part, state, comment or file |
| 405 | `method_not_allowed` | not GET, HEAD, POST or DELETE, or the wrong one for the path |
| 409 | `locked` | another writer held the comments file for over 5 s; try again |
| 411 | `bad_request` | a chunked body; send `Content-Length` (fetch does) |
| 413 | `bad_request` | header over 16 KB or body over 1 MB |
| 415 | `unsupported_media_type` | POST without `Content-Type: application/json` |
| 500 | `comments_file` | the comments file is damaged or cannot be written |
| 500 | `internal` | a fault in the server; the message says so |
| 503 | `no_model` | nothing has been built yet; wait for a `state` event with a `model_revision` |
| 503 | `busy` | too many open connections |

`HEAD` works wherever `GET` does.

## Security (what the server enforces on every request)

- It listens on 127.0.0.1 only.
- `Host` must be exactly `127.0.0.1:PORT` or `localhost:PORT`, once. This blocks
  DNS rebinding.
- `Origin`, if present, must be `http://127.0.0.1:PORT` or `http://localhost:PORT`.
  `Sec-Fetch-Site`, if present, must be `same-origin` or `none`. This blocks other
  sites' pages. Anything else is `403`.
- It serves only the page's files and the files that designs given through `open` use. A page
  cannot add a design.
- Answers carry `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`,
  `Cross-Origin-Resource-Policy: same-origin`, `X-Frame-Options: DENY`.

## The comments file

For reference; the page should use the endpoints.

```json
{
  "version": 1,
  "next_id": 2,
  "comments": [ Comment, ... ]
}
```

Written whole to a temporary file and renamed into place. Writers take
`NAME.comments.json.lock` for the moment of the change. Fields a writer does not know
are kept.

## Added

Additions made after the first version of this document. Nothing above changed.

### `model.header` (in `GET /api/design`)

```json
"header": "Requirements: a case for the board\nDecisions: the lid lifts off"
```

The comment block the design file starts with (its requirements and decisions), without
the comment marks, lines joined by `\n`. `""` if the file does not start with a comment.

### `description` on every parameter (in `model.parameters`)

```json
{"name":"wall","value":2,"text":"2","description":"wall thickness, mm","file":"/abs/path/case.reopenscad","line":3}
```

The text of the comment after the parameter on its line, or `null`.

### `marks` on every check (in `model.checks`)

```json
{"index":0,"message":"lid clears the case","status":"fail","detail":"gap 1 < 2",
 "at":[0,0,21],
 "needs":[{"what":"gap","value":1,"op":">=","limit":2,"words":"at least 2","met":false}],
 "marks":[{"at":[0,0,21],"part":"Lid","label":"closest point","to":[0,0,20]},
          {"at":[0,0,20],"part":"Case","label":"closest point","to":null}],
 "state":"assembled", "...":"..."}
```

Every place the measurement refers to, in mm, in assembly coordinates of the check's
`state`. Passing checks carry them too. `marks` may be empty; otherwise the first mark
is `at`. `part` and `label` may be `null`.

| Measurement | Marks |
|---|---|
| `gap(a, b)` | two: the closest point on `a`, then on `b`; label `closest point` |
| `travel(part, ...)` | when blocked: the contact point twice, on the moving part (label `contact`) and on the part that stops it (label `blocks`), then where that point set off; none when the move is free |
| `overlap(a, b)` | when they overlap: a point inside the shared region (so inside both parts) twice, once per part; label `shared region` |
| `thickness(part)` | three on the same part: the middle of the thinnest wall (`thinnest wall`), then its two faces (`wall face`, `opposite wall face`) |
| others | none, or one without a part (`at` only) |

At most one mark has `to`. Then the last two marks are the two ends of what was measured: draw
the line between them. Without `to` draw a single marker.

`needs` is what the design asks for, clause by clause, held or not: say `words`, never turn the
sign in `detail` round. `[]` when it is too close to call. `helps` (or `null`) is what usually
helps where a `safety()` check fails or is undecided.

### `hangs` on every check (in `model.checks`)

What needs supports when an `overhang()` or `overhangs()` check fails; `[]` for every other check.
One entry per part, or per piece of a split part.

```json
"hangs":[{"part":"Bracket","pose":"with its -Y side on the bed","down":[0,-1,0],"angle":45,
          "area":1075.4,"count":6,
          "regions":[{"at":[50.1,-7.8,52.1],"size":[89.6,0.6,90.0],"area":379.3,"angle":85,"height":0}],
          "limits":{"angle":45,"bridge":10,"hole":5,"line":0.4},
          "excused":{"bridges":3,"bridge_area":96,"longest_bridge":8,"holes":1,"hole_area":28.1,"widest_hole":4,"specks":0,"speck_area":0}}]
```

`down` points to the bed and `at` (the middle of the region, which may lie beside the surface)
and `size` are in the part's own design coordinates, mm. `height` is above the bed. Regions come
largest first, at most 32; `count` and `area` are of all of them. The page finds the faces itself:
those that lean more than `angle` from vertical, looking down, and do not lie on the bed, without
the pieces that match no region when something was excused.

`excused` is what a printer manages without supports and what is therefore in neither `area`, `count`
nor `regions`: level ceilings held at both ends up to `limits.bridge` mm long, roofs of round holes up
to `limits.hole` mm across, and held patches no wider than one printed line (`limits.line`). A limit of
0 counts every one. The areas are mm², the longest and widest mm.

### `managed` on every check

The same items, for the parts of an `overhang()` or `overhangs()` check of which nothing hangs only
because something was excused: `area` 0, `regions` `[]`. A passing check can have them; `[]` where
nothing was excused. The page says it in one quiet line, "Not counted: 3 bridges up to 8 mm".

### Pieces of split parts: `model.pieces` and `GET /api/pieces/{index}/mesh`

A part cut by `split()` is still one entry of `model.parts` with its whole mesh (checks
and states see the whole part). Its pieces, which are what is printed and exported, are
listed separately; `[]` when nothing is split.

```json
"pieces": [
  {"index":0,"name":"Body 1","part":"Body","part_index":0,
   "bounds":[[0,0,0],[32.35,40,30]],
   "triangles":390,"vertices":197,"volume":24400.1,
   "pegs":2,"holes":0,
   "print":null,
   "print_matrix":[0,0,-1,30, 0,1,0,0, 1,0,0,0, 0,0,0,1],
   "file":"/abs/path/case.reopenscad","line":3,
   "mesh":{"url":"/api/pieces/0/mesh","etag":"\"7c1f...\"","bytes":7120}}
]
```

- `name` is the part's name and a number, from 1. `part_index` is the entry of `model.parts`.
- `bounds` and the mesh are in assembly coordinates: the piece where it sits in the whole
  part (state `assembled`). To show pieces in another state, apply the state's matrix of
  the part (`part_index`). For an exploded view, move pieces apart on the client.
- `pegs` and `holes`: alignment pins on this piece and holes for them.
- `print`: the rotation written in `split(print=)` for this piece, or `null` (then the
  pose was chosen by the split). `print_matrix` puts the piece on the bed either way.
- `GET /api/pieces/{index}/mesh` answers exactly like `/api/parts/{index}/mesh`: the same
  binary layout, `ETag`, `If-None-Match` and `304`. Source ids of the cut faces, pegs and
  holes are those of the part.

### `GET /api/deviation?scan=NAME&part=NAME&part=NAME&state=NAME&on=scan|part&p=95`

The heatmap of a shown scan against the modelled parts. It replaces the `501` stub.

- `scan`: the name of a part made with `show(scan(...))`. Such a part has `"scan": true` in
  `model.parts` (added with this endpoint; `false` on every other part). May be left out when
  the design shows exactly one scan.
- `part` (repeatable): the modelled parts to compare with. Left out: every solid part that is
  not a scan, not `ref` and not hidden in the state.
- `state`: as elsewhere; default the first state.
- `on=scan` (default): one value per vertex of the **scan's** mesh. `on=part`: one value per
  vertex of the one `part` given (exactly one), for colouring the model instead.
- `p`: the percentile reported as `value`, 0 to 100, default 95.

Answer: `200`, `application/octet-stream`, header `X-Model-Revision`. Little-endian:

| offset | type | what |
|---|---|---|
| 0 | 4 bytes | `RDEV` |
| 4 | u32 | version, `1` |
| 8 | u32 | `count`: number of values |
| 12 | u32 | `json_bytes`: length of the JSON text at the end |
| 16 | f32 × count | signed distance in mm for each vertex, in the order of the vertices of `/api/parts/{index}/mesh` for the `index` named in the JSON; `NaN` where there is no value |
| 16 + 4·count | UTF-8 × json_bytes | the JSON below |

Sign: **positive where the scan lies outside the model** (the model lacks material there),
negative where the scan lies inside it. The same sign is used for `on=part`.

With `on=part` each value is the distance from that vertex of the part to the nearest scan
surface: positive where the scan stands outside the model there, negative where the model
has material the scan lacks (the top of a rib the scan does not have is minus the rib's
height). It is `NaN` where the scan does not cover the vertex, by the rule of `uncovered`:
no scan within `cover_distance`, nor straight above or below a face meeting at the vertex
(facing the same way) within 10 mm.

```json
{"revision":3,"scan":"Scan","parts":["Model"],"state":"assembled","on":"scan","index":0,"count":674,"p":95,
 "status":"ok","reason":null,
 "value":1.0,"median":0.0,"rms":0.38,
 "min":{"value":0.0,"at":[0,0,0]},"max":{"value":1.0,"at":[30,3,2.5]},
 "samples":302779,"spacing":0.127,"scan_area":4852.0,
 "region_threshold":0.5,
 "regions":[{"at":[30,3,2.5],"bounds":[[30,-20,0],[30,20,20]],"signed_max":1.0,"mean":0.99,"area":800.0,"samples":49000}],
 "regions_left_out":0,
 "uncovered":[],"uncovered_left_out":0,"uncovered_area":0.2,"model_area":4911.3,"cover_distance":1.0}
```

- `index` is the part whose vertices the values belong to (the scan, or the part for `on=part`).
- `value`, `median`, `rms`, `min`, `max` are statistics over `samples` points spread evenly on
  the scan (not over the vertices), `spacing` mm apart. They are the numbers `deviation()` and
  `compare` report.
- `regions`: where the scan and the model disagree by more than `region_threshold`, worst
  first (`signed_max` with its sign, at `at`). `uncovered`: model surface that no scan lies
  near, largest first; same fields.
- `"status":"unknown"` with a `reason` when the statistics cannot be computed; the per-vertex
  values are still sent.
- Errors: `400 bad_request` (no scan shown, `scan=` names a part that is not a scan, `part=`
  names a scan, `on=part` without exactly one part, bad `p`), `404 not_found` (no such part or
  state), `503 no_model`.
- A suggested colour scale is ±`value` (the percentile), clamped.

### Assemblies (in `model.assemblies`)

The `assembly()` groups of the design, a group before the ones in it: `name`, `parent` (or
null), `path` (outermost first), `children` (groups), `parts` (direct ones), `all_parts`
(with those of the groups in it), `bounds` in the assembled state, `mass` in g (null when a
part has none) and `line`. Every part has `assembly`, the path of its groups, `[]` at top level.

### `parts` and `seconds` on every check (in `model.checks`)

- `parts`: the names of the parts the check's measurements named, in the order first named,
  e.g. `["Pin","Base"]` for `gap("Pin", "Base") >= 5`. Recorded from the measurement calls
  made while the check ran, not read from its text, so a part reached through a variable or a
  function is listed too. Empty for a check that measures no part (`1 < 2`).
- `seconds`: how long the check took.

### `moves` on every state (in `model.states`)

What the state does, in the order written, so a move can be played along its real path (a
hinge on its arc) instead of blending matrices:

```json
"moves":[
 {"part":"Lid","index":1,"kind":"move","translate":[0,0,0],"axis":{"origin":[0,30,10],"direction":[1,0,0]},"angle":110,"line":4},
 {"part":"Pin","index":2,"kind":"move","translate":[0,0,5],"axis":null,"angle":0,"line":4},
 {"part":"Base","index":0,"kind":"hide","line":4}
]
```

- `kind:"move"`: first turn the part by `angle` degrees about the line through `axis.origin`
  along `axis.direction` (right-handed; `axis` is `null` and `angle` 0 for a plain shift),
  then shift it by `translate`. Applying a fraction `t` of the angle and of the translation
  gives the pose part-way; `t = 1` gives the matrix in `states[].parts[].matrix`.
- Several moves of one part apply in order, each on top of the one before.
- `kind:"hide"`: the part is not shown in the state.
- `index` is `null` if the name is not a part. The first state (the assembly) has `"moves":[]`.

### `pose=print` on `GET /api/section`

`/api/section?origin=x,y,z&normal=x,y,z&pose=print[&part=NAME...]` cuts every printed unit
(each part, or each piece of a split part; never `ref` parts or scans) as it lies on the bed.
`origin` and `normal` are in each unit's own print coordinates, with the bed at z = 0, the
coordinates that `print_matrix` maps the assembly into. `state` is ignored. `part=` may name a
part or a piece (`Base 1`). The answer has `"pose":"print"`, `"state":null`, and each entry of
`parts` has, besides `part`, `index`, `area`, `open_chains` and `loops`:

- `name`: the unit's name (`Lid`, `Base 1`).
- `piece`: index into `model.pieces`, or `null` for a whole part.
- `print_matrix`: 16 numbers, the same as on the part or piece.

`pose=assembly` (or no `pose`) is the old behaviour. Any other value is `400`.

### `bodies` on every part (in `--json` of `check`, not in `/api/design`)

Not part of the viewer API; listed here only so the page's author knows it exists:
`check --json` gives each part `bodies` (the number of separate solids) and `body_volumes`.

### `GET /API.md`

This document, as `text/markdown`, so that the reference in the page's source and in the
`404` message for an unknown address leads somewhere.

### Print pose of pieces

A piece of a split part without a written `print=` now gets the pose with the least
unsupported area (see `reopenscad guide split`), not always its cut face down.
`pieces[].print_matrix` and `pose=print` sections follow; nothing changes in their shape.

### Stored load results

`GET /api/model` returns the model object from `GET /api/design` directly (503 before
the first successful build). Both expose `fields`, one entry per `loads()` setup, one per `flow()` and
one per `lighten()`, with
`setup`, `part`, `state`, `kinds` and `missing` (null or the reason no result is
available). A setup with no result has an empty list of kinds. Each entry also has:

- `solver`: `"structure"`, `"airflow"` or `"lighten"`. A page skips the details of a word it does not know.
- `status`: `solved`, `not_simulated` (nothing is wrong, the solve has not run for the
  design as it is) or `unknown` (the solver gave no answer; the reason is in `missing`).
- `expected`: seconds until a kind of the result is here, by kind, from earlier fetches (`{"strength":4.5}`); kinds that were quick or never fetched are left out.
- `why`, for `not_simulated`: `never`, `changed` (the design changed since), `version`
  (the solver changed since) or `shape` (its part is still to be lightened); `last_safety`: the safety found then, or null.
- `lasting`, `factor`, `calibrated`, and when solved `safety` and `deflection`
  ({value,low,high}), `mode`, `sharp`, `grid`, `cells`, `notes`, `warnings`.

An `airflow` entry has `part` null and the kinds `streamlines`, `speed`, `pressure` and,
with heat, `temperature`; `/api/flow` gives its pictures, never `/api/field`. Beside the
common fields: `wind` (m/s, or null), `box` (the air, [low, high] in mm), `openings` (`name`, `kind`, `at`, `axis`, `rate` in
m3/h along the axis and `pressure` in Pa, each {value,low,high} or null), `temperatures`
(`name`, `temperature`), `fastest` (m/s), `grid`, `cells`, `settled`, `turbulent`,
`typical_fan`, `manual` (written with manual=true: a plain `check` does not start it, so while it is
`not_simulated` it waits to be asked for), `distrust` (null, or why none of its numbers can be used), `notes`, `warnings`,
`ran_on` (`"gpu"`, `"processor"`, or null for a result from before this was told) and `fell_back`
(null, or why the graphics processor did not do all of it: a phrase without a full stop).

A `lighten` entry has what `check --json` gives under `lightened` (`mode`, `asked`, `mass`,
`safety` per load, `kept`, `thinnest`, `grid`, `cells`, `iterations`, `settled`, `warnings`),
the kinds `before` and `after`, `checked` (each load was solved on the new shape too) and
`snapshots`, the rounds whose shape was kept. `GET /api/lighten?setup=&kind=before|after`,
or `kind=step&at=ROUND`, gives a shape in the mesh format, in the coordinates of the part.
The part itself has the new shape once there is one, unless `mode` is `suggest`.

A check has `setups` (the simulations it reads) and `not_simulated` (true: unknown, and
one of them has not run), `kind` (`geometry`, `printing`, `strength`, `airflow` or `lightening`:
what its measurements need, the most expensive one if it mixes them) and `study` (the
simulation behind one of the last three, else null). `summary.not_simulated` counts them. `model.result` is
`not_simulated` when that is all that keeps the design from passing. The command line does
not make this difference: there it is unknown, exit code 1. A change in the
solve store for a design with loads also triggers the normal rebuild and SSE
`state` event. A failed edit retains the last good model and its fields.

`GET /api/field?setup=camera&part=Arm&kind=movement` reads only that revision's
stored field. Supply all three parameters. Kinds are `movement` (magnitude in mm),
`strength` (dimensionless stress use, unsafe above 1/factor for positive factors)
and `stress` (von Mises in MPa, if judged). A malformed query returns 400 and
an unknown setup/part pair or missing field returns 404. Neither route solves.

The response is application/octet-stream with X-Model-Revision. Discard it if
the model has moved on. It starts with the complete RMSH v1 mesh described
above (44 + 12V + 16T bytes), followed by V little-endian float32 values
(NaN means unjudged, draw grey), then V float32 xyz movement triples in mm,
then V float32 `edge` and V float32 `filled`, then a UTF-8 JSON object to EOF. `edge` is
the smoothed distance in mm to the edge of the zones that are not judged, negative inside
them: draw the edge at 0, per pixel, never by whole triangles. `filled` is the values,
carried on into those zones, so that colours interpolate up to the edge: for drawing only. Use this mesh, whose vertex order matches
the samples. Add scaled movement before applying the part pose in `state`.

Metadata includes `revision`, `state`, `lasting`, `factor`, `unit`, `range`
([min,max]), `band` ({value,low,high}), `note` and `marks` ([{at,part,label}]
in part coordinates). Non-finite JSON numbers are null. Supports
(`supports`, [{name,at}]) and applied forces (`forces`, [{at,force}] in N)
are at patch centres in the original assembly coordinates of the setup.
`loads` lists everything that pulls: [{kind,at,vector,pressure}], kind `force` (vector in
N), `torque` (N mm), `gravity` (N) or `pressure` (vector is the direction it pushes in, a
unit vector, zero when there is none; pressure in MPa). `zones` is true if any point is
not judged.

### `material` on every part (in `model.parts`)

Null unless the design sets one (`part(material=)` or `$material`): `{"name":"PETG",
"dry":false,"builtin":true,"given":[],"missing":[],"layered":true,"walls":3,"infill":40,
"layer":0.2,"e":1900,"e_z":1700,"s":40,"s_z":26,"density":1.27}`. `given` names the numbers
the design replaced; the others come from the table when `builtin`. `missing` names print
settings that must be given and are not (`walls` and `infill` are then null). Without
`layered` the part is solid, the same in every direction. E and S in MPa, density in
g/cm3; `_z` is across the layers.

### Progress of a simulation

`GET /api/progress` and the event `progress` give `{"runs":[...]}`: the last commands that
solved something for this design, oldest first, at most four.

    {"id":"9906-1798308267816","pid":9906,"command":"check","args":"arm.reopenscad",
     "variant":false,"started":1798308267.8,"updated":1798308281.8,"status":"running",
     "solves":[{"solver":"structure","setup":"shelf","part":"Arm","status":"running",
       "reason":null,"elapsed":13.9,"estimate":82.3,"push_only":true,"again":false,
       "stage":"solve","pass":1,"grid":0.8,"cells":90200,"round":9,"iteration":90,
       "residual":0.017,"target":1e-7,"curve":[0.52,-0.9,-2.42]}]}

- Run `status`: `running`, `done`, or `lost` (its process is gone). `id` is that of the
  `activity` entry. `variant`: solved with -D, --expr, --also or @REV, so the result is not
  the one of the design on the page.
- Solve `status`: `queued`, `waiting` (another process solves), `running`, `solved`,
  `stored` (was there already), `no_answer` and `stopped` (both with `reason`).
- `stage`: `grid`, `solve`, `results`. `pass` counts the grids: 1 rough, 2 fine. `again`: a
  close call, solved once more on a finer grid. `round` counts contact rounds (`push_only`).
- `curve`: log10 of the error along this pass; done at `target`. In each contact round it
  falls anew. `estimate` in seconds is good to a factor of 3. No percentage is given.
- `ran_on` and `fell_back` of an airflow solve, as in its stored result. `ran_on` can
  be null in the first record; when the solve falls back midway, both change together.
  `"processor"` with `fell_back` null: the graphics processor was not asked for.

The command writes `.cache/progress/<id>.json` at most 4 times a second, only if a viewer
has opened the design, and holds a lock on `<id>.lock` until it exits. A viewer never solves.
