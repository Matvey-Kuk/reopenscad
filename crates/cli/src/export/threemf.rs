//! 3MF: a zip holding one model file, with one object per part.

use super::zip;
use reopenscad_geom::Mesh;

pub struct Object<'a> {
    pub name: &'a str,
    pub mesh: &'a Mesh,
    /// `[r, g, b, a]`, each 0..1.
    pub color: Option<[f64; 4]>,
    /// Where the object sits on the plate.
    pub offset: [f64; 3],
}

fn xml(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c if (c as u32) < 0x20 => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

fn num(n: f64) -> String {
    // the shortest text that reads back as the same number: no vertex moves, no triangle collapses
    let n = if n == 0.0 { 0.0 } else { n };
    format!("{n}")
}

fn hex(c: [f64; 4]) -> String {
    let b = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}{:02X}", b(c[0]), b(c[1]), b(c[2]), b(c[3]))
}

/// The model file: millimetres, one object and one build item per part.
pub fn model_xml(objects: &[Object], title: &str) -> String {
    let mut s = String::new();
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s.push_str("<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n");
    s.push_str(&format!(" <metadata name=\"Title\">{}</metadata>\n", xml(title)));
    s.push_str(" <metadata name=\"Application\">ReOpenSCAD</metadata>\n");
    s.push_str(" <resources>\n");
    let colored: Vec<(usize, [f64; 4])> = objects.iter().enumerate().filter_map(|(i, o)| o.color.map(|c| (i, c))).collect();
    if !colored.is_empty() {
        s.push_str("  <basematerials id=\"1\">\n");
        for (i, c) in &colored {
            s.push_str(&format!("   <base name=\"{}\" displaycolor=\"{}\"/>\n", xml(objects[*i].name), hex(*c)));
        }
        s.push_str("  </basematerials>\n");
    }
    for (i, o) in objects.iter().enumerate() {
        let id = i + 2;
        let material = colored.iter().position(|(ci, _)| *ci == i).map(|p| format!(" pid=\"1\" pindex=\"{p}\"")).unwrap_or_default();
        s.push_str(&format!("  <object id=\"{id}\" type=\"model\" name=\"{}\"{material}>\n   <mesh>\n    <vertices>\n", xml(o.name)));
        for v in &o.mesh.verts {
            s.push_str(&format!("     <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>\n", num(v[0]), num(v[1]), num(v[2])));
        }
        s.push_str("    </vertices>\n    <triangles>\n");
        for t in &o.mesh.tris {
            s.push_str(&format!("     <triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>\n", t[0], t[1], t[2]));
        }
        s.push_str("    </triangles>\n   </mesh>\n  </object>\n");
    }
    s.push_str(" </resources>\n <build>\n");
    for (i, o) in objects.iter().enumerate() {
        if o.offset == [0.0; 3] {
            s.push_str(&format!("  <item objectid=\"{}\"/>\n", i + 2));
        } else {
            s.push_str(&format!("  <item objectid=\"{}\" transform=\"1 0 0 0 1 0 0 0 1 {} {} {}\"/>\n", i + 2, num(o.offset[0]), num(o.offset[1]), num(o.offset[2])));
        }
    }
    s.push_str(" </build>\n</model>\n");
    s
}

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n <Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\n</Types>\n";
const RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n <Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>\n</Relationships>\n";

pub fn file(objects: &[Object], title: &str) -> Result<Vec<u8>, String> {
    let model = model_xml(objects, title);
    zip::archive(&[("[Content_Types].xml", CONTENT_TYPES.as_bytes()), ("_rels/.rels", RELS.as_bytes()), ("3D/3dmodel.model", model.as_bytes())])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_lists_objects_and_colours() {
        let m = Mesh { verts: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], tris: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]], src: vec![0; 4] };
        let x = model_xml(&[Object { name: "A & B", mesh: &m, color: Some([1.0, 0.0, 0.5, 1.0]), offset: [0.0; 3] }, Object { name: "C", mesh: &m, color: None, offset: [5.0, 0.0, 0.0] }], "t");
        assert!(x.contains("name=\"A &amp; B\" pid=\"1\" pindex=\"0\""));
        assert!(x.contains("displaycolor=\"#FF0080FF\""));
        assert!(x.contains("<object id=\"3\" type=\"model\" name=\"C\">"));
        assert_eq!(x.matches("<vertex ").count(), 8);
        assert_eq!(x.matches("<item ").count(), 2);
        assert!(x.contains("<item objectid=\"3\" transform=\"1 0 0 0 1 0 0 0 1 5 0 0\"/>"));
    }
}
