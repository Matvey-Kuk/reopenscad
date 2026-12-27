//! Software rasteriser: PNG sheets, sections, height and difference maps.
//!
//! These images are how an agent or a person sees a model without a GUI, so
//! every sheet carries measurement context: millimetre ticks on the borders
//! of the orthographic views, a scale bar, the overall bounds, a title per
//! panel and a legend of part names and colours.
//!
//! ```
//! use reopenscad_render::{decode_png, render, Item, RenderSpec, Scene};
//! # let mut mesh = reopenscad_geom::Mesh::new();
//! # mesh.verts = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]];
//! # mesh.tris = vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]];
//! # mesh.src = vec![0; 4];
//! let scene = Scene::new("case.reopenscad").with(Item::new("Case", &mesh));
//! let out = render(&scene, &RenderSpec::sized(320, 240)).unwrap();
//! let png = out.image.to_png(); // write this to case.png
//! assert_eq!(decode_png(&png).unwrap().0, 320);
//! assert_eq!(out.panels.len(), 4);
//! ```
//!
//! No dependencies besides `reopenscad-geom`; the PNG codec, font, BVH and
//! rasteriser are all here.

mod color;
pub mod font;
mod image;
pub mod nearest;
mod par;
pub mod png;
mod raster;
pub mod section;
mod sheet;

pub use color::{diverging, sequential, PALETTE, SCAN as SCAN_COLOR};
pub use image::{Image, Rect, Rgb};
pub use nearest::{Hit, SurfaceIndex};
pub use png::{decode_png, encode_png};
pub use raster::Camera;
pub use reopenscad_geom::Mesh;

/// Surface samples in mesh vertex order. Values above max are unsafe.
#[derive(Clone, Copy, Debug)]
pub struct FieldMap<'a> {
    pub values: &'a [f32],
    pub max: f64,
    pub legend: &'a str,
}

/// One mesh in a scene.
#[derive(Clone, Debug)]
pub struct Item<'a> {
    /// Shown in the legend.
    pub name: String,
    pub mesh: &'a Mesh,
    pub field: Option<FieldMap<'a>>,
    /// `None` picks the next palette colour, or light grey for a scan.
    pub color: Option<Rgb>,
    /// 1 is opaque. Anything lower is blended over the opaque items.
    pub opacity: f32,
    /// Row-major 4x4 applied to the vertices (`p' = M * [p, 1]`).
    pub transform: Option<[[f64; 4]; 4]>,
    /// A scan: may be open and huge. Drawn light grey, flat shaded, never
    /// filled or capped in sections.
    pub scan: bool,
}

impl<'a> Item<'a> {
    pub fn new(name: impl Into<String>, mesh: &'a Mesh) -> Item<'a> {
        Item { name: name.into(), mesh, field: None, color: None, opacity: 1.0, transform: None, scan: false }
    }
    pub fn scan(name: impl Into<String>, mesh: &'a Mesh) -> Item<'a> {
        Item { scan: true, ..Item::new(name, mesh) }
    }
    pub fn color(mut self, c: Rgb) -> Self {
        self.color = Some(c);
        self
    }
    pub fn opacity(mut self, a: f32) -> Self {
        self.opacity = a;
        self
    }
    pub fn transform(mut self, m: [[f64; 4]; 4]) -> Self {
        self.transform = Some(m);
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MarkerShape {
    Point([f64; 3]),
    Support([f64; 3]),
    Force { at: [f64; 3], direction: [f64; 3] },
    Segment([f64; 3], [f64; 3]),
    Box { lo: [f64; 3], hi: [f64; 3] },
}

/// A labelled annotation drawn on top of every panel, with a leader line.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub label: String,
    pub shape: MarkerShape,
    /// `None` is magenta.
    pub color: Option<Rgb>,
}

impl Marker {
    pub fn point(label: impl Into<String>, at: [f64; 3]) -> Marker {
        Marker { label: label.into(), shape: MarkerShape::Point(at), color: None }
    }
    pub fn segment(label: impl Into<String>, a: [f64; 3], b: [f64; 3]) -> Marker {
        Marker { label: label.into(), shape: MarkerShape::Segment(a, b), color: None }
    }
    pub fn boxed(label: impl Into<String>, lo: [f64; 3], hi: [f64; 3]) -> Marker {
        Marker { label: label.into(), shape: MarkerShape::Box { lo, hi }, color: None }
    }
    /// Bounds of the marker, for framing a view on it.
    pub fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        match &self.shape {
            MarkerShape::Point(p) | MarkerShape::Support(p) | MarkerShape::Force { at: p, .. } => (*p, *p),
            MarkerShape::Segment(a, b) => ([0, 1, 2].map(|k| a[k].min(b[k])), [0, 1, 2].map(|k| a[k].max(b[k]))),
            MarkerShape::Box { lo, hi } => (*lo, *hi),
        }
    }
}

/// Everything to draw.
#[derive(Clone, Debug)]
pub struct Scene<'a> {
    /// Printed in the sheet header, e.g. the file name.
    pub title: String,
    pub items: Vec<Item<'a>>,
    pub markers: Vec<Marker>,
}

impl<'a> Scene<'a> {
    pub fn new(title: impl Into<String>) -> Scene<'a> {
        Scene { title: title.into(), items: Vec::new(), markers: Vec::new() }
    }
    pub fn with(mut self, item: Item<'a>) -> Self {
        self.items.push(item);
        self
    }
    pub fn mark(mut self, m: Marker) -> Self {
        self.markers.push(m);
        self
    }
}

/// Viewing direction. Z is up; `Front` looks from -Y, `Right` from +X,
/// `Top` from +Z with +Y up the image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Iso,
    Top,
    Bottom,
    Front,
    Back,
    Left,
    Right,
    /// Degrees. Azimuth 0 is `Front`, 90 is `Right`; elevation 90 is `Top`.
    AzEl { az: f64, el: f64 },
}

impl View {
    /// `top`, `bottom`, `front`, `back`, `left`, `right`, `iso`, or
    /// `AZ,EL` in degrees (for example `30,20`).
    pub fn parse(s: &str) -> Result<View, String> {
        let t = s.trim().to_ascii_lowercase();
        Ok(match t.as_str() {
            "iso" | "isometric" => View::Iso,
            "top" => View::Top,
            "bottom" => View::Bottom,
            "front" => View::Front,
            "back" => View::Back,
            "left" => View::Left,
            "right" => View::Right,
            _ => {
                let parts: Vec<&str> = t.split(',').collect();
                let num = |p: &str| p.trim().trim_start_matches("az=").trim_start_matches("el=").parse::<f64>().ok().filter(|v| v.is_finite());
                match (parts.len(), parts.first().and_then(|p| num(p)), parts.get(1).and_then(|p| num(p))) {
                    (2, Some(az), Some(el)) if (-90.0..=90.0).contains(&el) => View::AzEl { az, el },
                    _ => return Err(format!("unknown view '{s}': use top, bottom, front, back, left, right, iso, or AZ,EL in degrees with EL from -90 to 90")),
                }
            }
        })
    }
    /// (azimuth, elevation) in degrees.
    pub fn angles(&self) -> (f64, f64) {
        match *self {
            View::Iso => (45.0, (1.0f64 / 3.0f64.sqrt()).asin().to_degrees()),
            View::Top => (0.0, 90.0),
            View::Bottom => (0.0, -90.0),
            View::Front => (0.0, 0.0),
            View::Back => (180.0, 0.0),
            View::Left => (270.0, 0.0),
            View::Right => (90.0, 0.0),
            View::AzEl { az, el } => (az, el),
        }
    }
    /// Panel title.
    pub fn title(&self) -> String {
        match *self {
            View::Iso => "ISO".into(),
            View::Top => "TOP (from +Z)".into(),
            View::Bottom => "BOTTOM (from -Z)".into(),
            View::Front => "FRONT (from -Y)".into(),
            View::Back => "BACK (from +Y)".into(),
            View::Left => "LEFT (from -X)".into(),
            View::Right => "RIGHT (from +X)".into(),
            View::AzEl { az, el } => format!("VIEW az {} el {}", sheet::fmt_mm(az), sheet::fmt_mm(el)),
        }
    }
}

/// What the view is fitted to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Frame {
    /// The bounds of all items.
    Fit,
    Box { lo: [f64; 3], hi: [f64; 3] },
    /// A cube of edge `size` around `center`.
    Center { center: [f64; 3], size: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn index(self) -> usize {
        self as usize
    }
    pub fn letter(self) -> char {
        ['x', 'y', 'z'][self as usize]
    }
}

/// Parses `--cut` arguments: `z=28` gives one value, `z=0:5:80` a range
/// (start:step:end, end included).
pub fn parse_cut(s: &str) -> Result<(Axis, Vec<f64>), String> {
    let bad = || format!("bad cut '{s}': use AXIS=VALUE or AXIS=START:STEP:END, for example z=28 or z=0:5:80");
    let (a, v) = s.split_once('=').ok_or_else(bad)?;
    let axis = match a.trim().to_ascii_lowercase().as_str() {
        "x" => Axis::X,
        "y" => Axis::Y,
        "z" => Axis::Z,
        _ => return Err(bad()),
    };
    let nums: Vec<f64> = v.split(':').map(|p| p.trim().parse::<f64>().ok().filter(|x| x.is_finite())).collect::<Option<_>>().ok_or_else(bad)?;
    match nums.as_slice() {
        [one] => Ok((axis, vec![*one])),
        [start, step, end] => {
            if *step == 0.0 || (end - start) / step < 0.0 {
                return Err(format!("bad cut '{s}': the step never reaches the end"));
            }
            let n = ((end - start) / step + 1e-9).floor() as usize + 1;
            if n > 400 {
                return Err(format!("bad cut '{s}': {n} sections is too many for one sheet (limit 400)"));
            }
            Ok((axis, (0..n).map(|i| start + step * i as f64).collect()))
        }
        _ => Err(bad()),
    }
}

/// How cut planes are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CutStyle {
    /// One value: the clipped 3D model beside the 2D section drawing, or
    /// just the clipped model when a view is named. Several values: a sheet
    /// of 2D section drawings.
    Auto,
    /// Clipped 3D model with hatched caps only.
    Clipped,
    /// 2D section drawing only.
    Drawing,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// The default sheet: top, isometric, front and right.
    Sheet,
    /// One view.
    View(View),
    /// Section cuts at `coordinate[axis] == value` for every value.
    Cut { axis: Axis, values: Vec<f64>, view: Option<View>, style: CutStyle },
    /// Top-down Z as colour, with a colour bar.
    HeightMap,
    /// Item `a` coloured by its signed distance to item `b`'s surface
    /// (positive where `a` is outside `b`). `range` fixes the colour scale
    /// to +-range mm; `None` picks it from the data. `view: None` draws the
    /// four-view sheet.
    DiffMap { a: usize, b: usize, range: Option<f64>, view: Option<View> },
    /// One panel per group of items (for example one per state of an
    /// assembly), all at one scale and framed alike. `view: None` is the
    /// isometric view. With a cut, each panel is the model cut there, or the
    /// 2D section drawing when no view is named or the view looks along the
    /// cut axis.
    Groups { groups: Vec<Group>, view: Option<View>, cut: Option<(Axis, f64)> },
}

/// Items drawn together in one panel of [`What::Groups`].
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Leads the panel title, e.g. the state name.
    pub title: String,
    /// Indexes into `Scene::items`.
    pub items: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    Orthographic,
    /// Vertical field of view in degrees. Rulers and scale bars are left out.
    Perspective { fov: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shading {
    Flat,
    /// Normals averaged across edges flatter than the edge angle.
    Smooth,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderSpec {
    pub width: u32,
    pub height: u32,
    pub what: What,
    pub frame: Frame,
    pub projection: Projection,
    pub shading: Shading,
    /// Dark lines on creases and outlines.
    pub edges: bool,
    /// Dihedral angle in degrees above which an edge is drawn.
    pub edge_angle: f64,
    /// Samples per pixel edge (1 to 4).
    pub supersample: u32,
    /// Header, titles, rulers, scale bars, legend. Off gives the bare view
    /// filling the image (single views only make sense that way).
    pub annotate: bool,
    /// Darken surfaces lying below their surroundings (orthographic views of
    /// lit models only), so engraving reads as recessed even seen straight on.
    pub depth_cue: bool,
}

impl Default for RenderSpec {
    fn default() -> Self {
        RenderSpec {
            width: 1600,
            height: 1200,
            what: What::Sheet,
            frame: Frame::Fit,
            projection: Projection::Orthographic,
            shading: Shading::Smooth,
            edges: true,
            edge_angle: 20.0,
            supersample: 2,
            annotate: true,
            depth_cue: true,
        }
    }
}

impl RenderSpec {
    pub fn sized(width: u32, height: u32) -> RenderSpec {
        RenderSpec { width, height, ..Default::default() }
    }
    pub fn what(mut self, what: What) -> Self {
        self.what = what;
        self
    }
    pub fn frame(mut self, frame: Frame) -> Self {
        self.frame = frame;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PanelKind {
    View,
    /// A 2D section drawing in the plane `axis = value`.
    Section { axis: Axis, value: f64 },
    /// The 3D model with everything on one side of `axis = value` removed.
    Clipped { axis: Axis, value: f64 },
}

/// Where one panel sits in the image and how it maps millimetres to pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    pub title: String,
    pub kind: PanelKind,
    /// The drawing area (inside the rulers).
    pub plot: Rect,
    /// Maps world points to image pixels; `camera.scale` is pixels per mm.
    pub camera: Camera,
    /// The scale bar: `(x0, x1, y, mm)` in image pixels, when drawn.
    pub scale_bar: Option<(i32, i32, i32, f64)>,
    /// The group this panel shows, for [`What::Groups`].
    pub group: Option<String>,
}

/// Signed deviation of A's surface from B's, in mm, area weighted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiffStats {
    pub samples: usize,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub rms: f64,
    pub p05: f64,
    pub p50: f64,
    pub p95: f64,
    /// Colour scale half-width used on the image.
    pub range: f64,
}

#[derive(Clone, Debug)]
pub struct Rendered {
    pub image: Image,
    pub panels: Vec<Panel>,
    /// Bounds of all items, world mm.
    pub bounds: ([f64; 3], [f64; 3]),
    pub diff: Option<DiffStats>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RenderError {
    /// No item has any triangle.
    Empty,
    BadItem { name: String, reason: String },
    BadSpec(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderError::Empty => write!(f, "nothing to render: no item has any triangles"),
            RenderError::BadItem { name, reason } => write!(f, "cannot render '{name}': {reason}"),
            RenderError::BadSpec(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for RenderError {}

/// Renders the scene as described by `spec`.
pub fn render(scene: &Scene, spec: &RenderSpec) -> Result<Rendered, RenderError> {
    sheet::render(scene, spec)
}

#[cfg(test)]
mod field_tests {
    use super::*;

    #[test]
    fn unjudged_corner_excludes_the_triangle_from_overload() {
        let mesh = Mesh { verts: vec![[0.,0.,0.],[1.,0.,0.],[0.,1.,0.]], tris: vec![[0,1,2]], src: vec![0] };
        let mut item = Item::new("face", &mesh);
        item.field = Some(FieldMap { values: &[2., f32::NAN, 2.], max: 1., legend: "0 - 100%" });
        let spec = RenderSpec::sized(640,480).what(What::View(View::Top));
        let picture = render(&Scene::new("use").with(item), &spec).unwrap();
        let (_, _, pixels) = decode_png(&picture.image.to_png()).unwrap();
        let surface = pixels.chunks_exact(4).skip(640*80);
        assert!(!surface.clone().any(|p| p[..3] == [230,42,57]));
        assert!(surface.filter(|p| p[..3] == [150;3]).count() > 1000);
    }

    #[test]
    fn field_png_interpolates_and_marks_overload() {
        let mesh = Mesh { verts: vec![[0.,0.,0.],[1.,0.,0.],[0.,1.,0.]], tris: vec![[0,1,2]], src: vec![0] };
        let mut item = Item::new("face", &mesh);
        item.field = Some(FieldMap { values: &[0., 2., 0.], max: 1., legend: "0 - 100%" });
        let picture = render(&Scene::new("use").with(item), &RenderSpec::sized(640,480)).unwrap();
        let png = picture.image.to_png();
        let (_, _, pixels) = decode_png(&png).unwrap();
        let count = |rgb: Rgb| pixels.chunks_exact(4).skip(640*80).filter(|p| p[..3] == rgb).count();
        assert!(count([230,42,57]) > 100);
        assert!(pixels.chunks_exact(4).skip(640*80).any(|p| p[0] < 50 && p[1] > 155 && p[2] > 150));
    }
}
