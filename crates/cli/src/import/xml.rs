//! A small XML reader, enough for 3MF models and SVG drawings: elements, attributes, text.
//! Comments, processing instructions, DOCTYPE and CDATA markers are skipped.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    /// Name without a namespace prefix.
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    pub text: String,
}

impl Element {
    /// An attribute by name; a namespace prefix on the attribute is ignored.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let c = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n if n.starts_with("#x") || n.starts_with("#X") => u32::from_str_radix(&n[2..], 16).ok().and_then(char::from_u32),
            n if n.starts_with('#') => n[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_string()
}

fn line_of(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].bytes().filter(|b| *b == b'\n').count() + 1
}

/// Parse a document and return its root element. Errors name the line.
pub fn parse(text: &str) -> Result<Element, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let b = text.as_bytes();
    let mut i = 0;
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    while i < b.len() {
        if b[i] != b'<' {
            let end = text[i..].find('<').map_or(b.len(), |e| i + e);
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&unescape(&text[i..end]));
            }
            i = end;
            continue;
        }
        let rest = &text[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").map(|e| e + 3).ok_or_else(|| format!("line {}: a comment is never closed", line_of(text, i)))?;
        } else if rest.starts_with("<![CDATA[") {
            let end = rest.find("]]>").ok_or_else(|| format!("line {}: a CDATA block is never closed", line_of(text, i)))?;
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&rest[9..end]);
            }
            i += end + 3;
        } else if rest.starts_with("<?") {
            i += rest.find("?>").map(|e| e + 2).ok_or_else(|| format!("line {}: `<?` is never closed", line_of(text, i)))?;
        } else if rest.starts_with("<!") {
            // DOCTYPE, possibly with an internal subset in brackets
            let mut depth = 0;
            let mut j = i;
            loop {
                match b.get(j) {
                    Some(b'[') => depth += 1,
                    Some(b']') => depth -= 1,
                    Some(b'>') if depth <= 0 => break,
                    None => return Err(format!("line {}: `<!` is never closed", line_of(text, i))),
                    _ => {}
                }
                j += 1;
            }
            i = j + 1;
        } else if rest.starts_with("</") {
            let end = rest.find('>').ok_or_else(|| format!("line {}: a closing tag is never finished", line_of(text, i)))?;
            let name = local(rest[2..end].trim());
            let done = stack.pop().ok_or_else(|| format!("line {}: `</{name}>` closes nothing", line_of(text, i)))?;
            if done.name != name {
                return Err(format!("line {}: `</{name}>` closes `<{}>`", line_of(text, i), done.name));
            }
            i += end + 1;
            match stack.last_mut() {
                Some(parent) => parent.children.push(done),
                None => root = Some(done),
            }
        } else {
            // a start tag: name, attributes, optional `/`
            let mut j = i + 1;
            while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' && b[j] != b'/' {
                j += 1;
            }
            let mut el = Element { name: local(&text[i + 1..j]), ..Element::default() };
            let mut closed = false;
            loop {
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                match b.get(j) {
                    None => return Err(format!("line {}: the tag `<{}` is never finished", line_of(text, i), el.name)),
                    Some(b'>') => {
                        j += 1;
                        break;
                    }
                    Some(b'/') => {
                        closed = true;
                        j += 1;
                    }
                    Some(_) => {
                        let start = j;
                        while j < b.len() && b[j] != b'=' && !b[j].is_ascii_whitespace() && b[j] != b'>' && b[j] != b'/' {
                            j += 1;
                        }
                        let key = local(&text[start..j]);
                        while j < b.len() && b[j].is_ascii_whitespace() {
                            j += 1;
                        }
                        if b.get(j) != Some(&b'=') {
                            el.attrs.push((key, String::new()));
                            continue;
                        }
                        j += 1;
                        while j < b.len() && b[j].is_ascii_whitespace() {
                            j += 1;
                        }
                        let q = *b.get(j).ok_or_else(|| format!("line {}: the attribute `{key}` has no value", line_of(text, j)))?;
                        if q != b'"' && q != b'\'' {
                            return Err(format!("line {}: the value of `{key}` is not in quotes", line_of(text, j)));
                        }
                        let vend = text[j + 1..].find(q as char).ok_or_else(|| format!("line {}: the value of `{key}` is never closed", line_of(text, j)))?;
                        el.attrs.push((key, unescape(&text[j + 1..j + 1 + vend])));
                        j += vend + 2;
                    }
                }
            }
            i = j;
            if closed {
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => root = Some(el),
                }
            } else {
                stack.push(el);
            }
        }
    }
    if let Some(open) = stack.last() {
        return Err(format!("`<{}>` is never closed", open.name));
    }
    root.ok_or_else(|| "the file has no XML element".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_elements_attributes_and_text() {
        let doc = "<?xml version=\"1.0\"?>\n<!DOCTYPE svg>\n<!-- c --><svg:svg xmlns:svg=\"x\" width='10mm'><g id=\"a&amp;b\"><path d=\"M0 0\"/>t&lt;x</g><![CDATA[<raw>]]></svg:svg>";
        let r = parse(doc).unwrap();
        assert_eq!((r.name.as_str(), r.attr("width")), ("svg", Some("10mm")));
        let g = r.child("g").unwrap();
        assert_eq!((g.attr("id"), g.text.as_str(), g.children[0].name.as_str()), (Some("a&b"), "t<x", "path"));
        assert_eq!(r.text, "<raw>");
        assert!(parse("<a><b></a>").unwrap_err().contains("line 1"));
        assert!(parse("<a>").is_err());
    }
}
