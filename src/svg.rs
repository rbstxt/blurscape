//! Edits the document as text: only the selected elements are touched, every
//! other byte passes through unchanged.

use roxmltree::{Document, Node, ParsingOptions};
use std::collections::HashSet;
use std::fmt::Write;
use std::ops::Range;

const SVG: &str = "http://www.w3.org/2000/svg";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const INKSCAPE: &str = "http://www.inkscape.org/namespaces/inkscape";
const SODIPODI: &str = "http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd";

pub fn parse(text: &str) -> Result<Document<'_>, roxmltree::Error> {
    Document::parse_with_options(text, ParsingOptions { allow_dtd: true, ..Default::default() })
}

/// Selected objects sharing a parent. They are blurred as one image so the
/// blur flows across object boundaries.
pub struct Group<'a, 'i> {
    pub nodes: Vec<Node<'a, 'i>>,
    pub wrapper: String,
}

pub fn groups<'a, 'i>(doc: &'a Document<'i>, ids: &HashSet<String>) -> Vec<Group<'a, 'i>> {
    let picked = |n: &Node| n.attribute("id").is_some_and(|id| ids.contains(id));
    let mut out: Vec<Group> = Vec::new();
    // Document order is stacking order.
    for n in doc.descendants().filter(picked) {
        if n.parent_element().is_none() || n.ancestors().skip(1).any(|a| picked(&a)) {
            continue;
        }
        match out.iter_mut().find(|g| g.nodes[0].parent() == n.parent()) {
            Some(g) => g.nodes.push(n),
            None => {
                let wrapper = format!("blurscape-export-{}", out.len());
                out.push(Group { nodes: vec![n], wrapper });
            }
        }
    }
    out
}

fn splice(text: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(r, _)| r.start);
    let mut out =
        String::with_capacity(text.len() + edits.iter().map(|e| e.1.len()).sum::<usize>());
    let mut at = 0;
    for (range, with) in edits {
        out.push_str(&text[at..range.start]);
        out.push_str(&with);
        at = range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// Every id mentioned as `#id` anywhere, skipping embedded data.
fn references<'a>(doc: &'a Document) -> HashSet<&'a str> {
    let mut found = HashSet::new();
    let mut scan = |v: &'a str| {
        if !v.starts_with("data:") {
            for part in v.split('#').skip(1) {
                let end =
                    part.find([')', '"', '\'', ' ', ';', ',', '{', '\n']).unwrap_or(part.len());
                found.insert(&part[..end]);
            }
        }
    };
    for n in doc.descendants() {
        n.attributes().for_each(|a| scan(a.value()));
        n.text().into_iter().for_each(&mut scan);
    }
    found
}

/// Effects a parent applies to its children as a whole. The result goes back
/// under the same parent, so rendering with them would apply them twice.
const GROUP_EFFECTS: [&str; 5] = ["opacity", "filter", "clip-path", "mask", "mix-blend-mode"];

fn without_group_effects(node: Node, edits: &mut Vec<(Range<usize>, String)>) {
    for a in node.attributes().filter(|a| a.namespace().is_none()) {
        if GROUP_EFFECTS.contains(&a.name()) {
            edits.push((a.range(), String::new()));
        } else if a.name() == "style" {
            let kept: Vec<&str> = a
                .value()
                .split(';')
                .filter(|d| {
                    let name = d.split(':').next().unwrap_or_default().trim();
                    !GROUP_EFFECTS.contains(&name)
                })
                .collect();
            edits.push((a.range(), format!("style=\"{}\"", escape(&kept.join(";")))));
        }
    }
}

/// The document handed to Inkscape for rendering: each group is wrapped so a
/// single export captures it. Unrelated embedded images (typically earlier
/// blur results) are dropped because decoding them only costs time.
pub fn render_document(text: &str, doc: &Document, groups: &[Group]) -> String {
    let mut edits = Vec::new();
    let refs = references(doc);
    let selected: HashSet<_> = groups.iter().flat_map(|g| &g.nodes).map(|n| n.id()).collect();
    for n in doc.descendants().filter(|n| n.has_tag_name((SVG, "image"))) {
        let needed = n.ancestors().any(|a| {
            selected.contains(&a.id()) || a.attribute("id").is_some_and(|id| refs.contains(id))
        });
        if !needed {
            edits.push((n.range(), String::new()));
        }
    }
    // Window geometry changes constantly and never affects the render.
    for n in doc.root_element().children().filter(|n| n.has_tag_name((SODIPODI, "namedview"))) {
        edits.push((n.range(), String::new()));
    }
    let parents: HashSet<Node> =
        groups.iter().flat_map(|g| g.nodes[0].ancestors().skip(1)).collect();
    for n in parents {
        without_group_effects(n, &mut edits);
    }
    for g in groups {
        let (top, rest) = g.nodes.split_last().unwrap();
        let mut body = format!("<g xmlns=\"{SVG}\" id=\"{}\">", g.wrapper);
        for n in rest {
            body.push_str(&text[n.range()]);
            edits.push((n.range(), String::new()));
        }
        body.push_str(&text[top.range()]);
        body.push_str("</g>");
        edits.push((top.range(), body));
    }
    splice(text, edits)
}

/// Whether the selection pulls pixels from files we cannot fingerprint.
pub fn uses_linked_files(doc: &Document) -> bool {
    doc.descendants().filter(|n| n.has_tag_name((SVG, "image"))).any(|n| {
        n.attribute((XLINK, "href"))
            .or(n.attribute("href"))
            .is_some_and(|h| !h.starts_with("data:") && !h.starts_with('#'))
    })
}

pub struct Placed {
    /// x, y, width, height in root user units.
    pub rect: [f64; 4],
    pub png: Vec<u8>,
}

/// Replace each group by its image, at the topmost member's position.
pub fn result_document(text: &str, groups: &[Group], images: &[Placed]) -> String {
    use base64::Engine;
    let mut edits = Vec::new();
    for (g, img) in groups.iter().zip(images) {
        let (top, rest) = g.nodes.split_last().unwrap();
        edits.extend(rest.iter().map(|n| (n.range(), String::new())));
        let id = top.attribute("id").unwrap_or_default();
        let mut label = top.attribute((INKSCAPE, "label")).unwrap_or(id).to_string();
        if !rest.is_empty() {
            let _ = write!(label, " (+{})", rest.len());
        }
        let [x, y, w, h] = img.rect;
        let mut tag = format!(
            "<image xmlns=\"{SVG}\" xmlns:xlink=\"{XLINK}\" xmlns:inkscape=\"{INKSCAPE}\" \
             id=\"{}\" inkscape:label=\"{}\" x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" \
             preserveAspectRatio=\"none\"",
            escape(id),
            escape(&label),
        );
        // Coordinates are measured on the page, so undo the parent's transform.
        let ctm = top
            .ancestors()
            .skip(1)
            .filter_map(|a| a.attribute("transform"))
            .fold(IDENTITY, |m, t| mul(parse_transform(t), m));
        if let Some(inv) = invert(ctm).filter(|_| ctm != IDENTITY) {
            let [a, b, c, d, e, f] = inv;
            let _ = write!(tag, " transform=\"matrix({a},{b},{c},{d},{e},{f})\"");
        }
        tag.push_str(" xlink:href=\"data:image/png;base64,");
        base64::engine::general_purpose::STANDARD.encode_string(&img.png, &mut tag);
        tag.push_str("\"/>");
        edits.push((top.range(), tag));
    }
    splice(text, edits)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;").replace('\n', "&#10;")
}

/// Page pixels to root user units: user = (px - origin) / scale.
pub struct PageMap {
    scale: [f64; 2],
    origin: [f64; 2],
}

impl PageMap {
    pub fn new(root: Node) -> Self {
        let nums = |s: &str| -> Vec<f64> {
            s.split([' ', ',', '\t', '\n']).filter_map(|v| v.parse().ok()).collect()
        };
        let vb = root.attribute("viewBox").map(nums).unwrap_or_default();
        let one = PageMap { scale: [1.0; 2], origin: [0.0; 2] };
        let &[vx, vy, vw, vh] = &vb[..] else { return one };
        if !(vw > 0.0 && vh > 0.0) {
            return one;
        }
        let px = |name, fallback| root.attribute(name).and_then(length_px).unwrap_or(fallback);
        let (w, h) = (px("width", vw), px("height", vh));
        let mut scale = [w / vw, h / vh];
        let mut origin = [0.0; 2];
        let par = root.attribute("preserveAspectRatio").unwrap_or("xMidYMid");
        if !par.contains("none") {
            let s =
                if par.contains("slice") { scale[0].max(scale[1]) } else { scale[0].min(scale[1]) };
            let align = |min, max| {
                if par.contains(min) {
                    0.0
                } else if par.contains(max) {
                    1.0
                } else {
                    0.5
                }
            };
            origin = [(w - vw * s) * align("xMin", "xMax"), (h - vh * s) * align("YMin", "YMax")];
            scale = [s, s];
        }
        PageMap { scale, origin: [origin[0] - vx * scale[0], origin[1] - vy * scale[1]] }
    }

    pub fn rect(&self, px: [f64; 4]) -> [f64; 4] {
        [
            (px[0] - self.origin[0]) / self.scale[0],
            (px[1] - self.origin[1]) / self.scale[1],
            px[2] / self.scale[0],
            px[3] / self.scale[1],
        ]
    }

    /// Pixels per user unit.
    pub fn scale(&self) -> f64 {
        (self.scale[0] + self.scale[1]) / 2.0
    }
}

fn length_px(s: &str) -> Option<f64> {
    let s = s.trim();
    let split = s.find(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E' || c == '%');
    let (num, unit) = s.split_at(split.unwrap_or(s.len()));
    let k = match unit.trim() {
        "" | "px" => 1.0,
        "mm" => 96.0 / 25.4,
        "cm" => 96.0 / 2.54,
        "in" => 96.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        _ => return None,
    };
    num.trim().parse::<f64>().ok().map(|v| v * k).filter(|v| *v > 0.0)
}

type Matrix = [f64; 6];
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// Apply `n` first, then `m`.
fn mul(m: Matrix, n: Matrix) -> Matrix {
    [
        m[0] * n[0] + m[2] * n[1],
        m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3],
        m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4],
        m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

fn invert(m: Matrix) -> Option<Matrix> {
    let det = m[0] * m[3] - m[1] * m[2];
    (det.abs() > 1e-12).then(|| {
        [
            m[3] / det,
            -m[1] / det,
            -m[2] / det,
            m[0] / det,
            (m[2] * m[5] - m[3] * m[4]) / det,
            (m[1] * m[4] - m[0] * m[5]) / det,
        ]
    })
}

fn parse_transform(s: &str) -> Matrix {
    let mut out = IDENTITY;
    for part in s.split(')') {
        let Some((name, args)) = part.split_once('(') else { continue };
        let v: Vec<f64> =
            args.split([' ', ',', '\t', '\n']).filter_map(|v| v.parse().ok()).collect();
        let at = |i: usize, d: f64| v.get(i).copied().unwrap_or(d);
        let m = match name.trim_matches([' ', ',', '\t', '\n']) {
            "matrix" if v.len() == 6 => [v[0], v[1], v[2], v[3], v[4], v[5]],
            "translate" => [1.0, 0.0, 0.0, 1.0, at(0, 0.0), at(1, 0.0)],
            "scale" => [at(0, 1.0), 0.0, 0.0, at(1, at(0, 1.0)), 0.0, 0.0],
            "rotate" => {
                let (n, c) = at(0, 0.0).to_radians().sin_cos();
                let (x, y) = (at(1, 0.0), at(2, 0.0));
                [c, n, -n, c, x - c * x + n * y, y - n * x - c * y]
            }
            "skewX" => [1.0, 0.0, at(0, 0.0).to_radians().tan(), 1.0, 0.0, 0.0],
            "skewY" => [1.0, at(0, 0.0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => IDENTITY,
        };
        out = mul(out, m);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
 width="210mm" height="297mm" viewBox="0 0 210 297"><!-- keep é --><image id="old" xlink:href="data:x"/>
<image id="used" xlink:href="data:y"/><use xlink:href="#used"/>
<g id="layer" transform="translate(10,20) scale(2)"><rect id="a"/><rect id="b"/><circle id="c"><title id="t"/></circle></g></svg>"##;

    fn ids(v: &[&str]) -> HashSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn render_document_wraps_and_drops_unrelated_images() {
        let doc = parse(DOC).unwrap();
        // "t" sits inside "c" and must not become its own group.
        let g = groups(&doc, &ids(&["c", "a", "t"]));
        assert_eq!(g.len(), 1);
        let out = render_document(DOC, &doc, &g);
        parse(&out).unwrap();
        assert!(!out.contains("data:x") && out.contains("data:y"));
        assert!(out.contains(
            r#"<rect id="b"/><g xmlns="http://www.w3.org/2000/svg" id="blurscape-export-0"><rect id="a"/><circle id="c">"#
        ));
    }

    #[test]
    fn parent_effects_are_not_rendered_twice() {
        let text = r#"<svg xmlns="http://www.w3.org/2000/svg"><g opacity="0.5" style="fill:red;opacity:.5;filter:url(#f)"><rect id="a" opacity="0.3"/></g></svg>"#;
        let doc = parse(text).unwrap();
        let out = render_document(text, &doc, &groups(&doc, &ids(&["a"])));
        assert!(out.contains(r#"<g  style="fill:red">"#), "{out}");
        assert!(out.contains(r#"<rect id="a" opacity="0.3"/>"#));
    }

    #[test]
    fn result_replaces_only_the_selection() {
        let doc = parse(DOC).unwrap();
        let g = groups(&doc, &ids(&["a"]));
        let placed = Placed { rect: [1.0, 2.0, 3.0, 4.0], png: vec![1, 2, 3] };
        let out = result_document(DOC, &g, &[placed]);
        let new = parse(&out).unwrap();
        let img = new.descendants().find(|n| n.attribute("id") == Some("a")).unwrap();
        assert!(img.has_tag_name((SVG, "image")));
        assert_eq!(
            parse_transform(img.attribute("transform").unwrap()),
            [0.5, 0.0, 0.0, 0.5, -5.0, -10.0]
        );
        assert!(out.contains("<!-- keep é -->") && out.contains("data:x"));
    }

    #[test]
    fn page_map_handles_units_and_view_box() {
        let doc = parse(DOC).unwrap();
        let r = PageMap::new(doc.root_element()).rect([96.0, 192.0, 96.0, 96.0]);
        for (got, want) in r.iter().zip([25.4, 50.8, 25.4, 25.4]) {
            assert!((got - want).abs() < 1e-9);
        }
        let doc = parse(r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="10 10 50 50"/>"#).unwrap();
        assert_eq!(
            PageMap::new(doc.root_element()).rect([50.0, 0.0, 20.0, 20.0]),
            [10.0, 10.0, 10.0, 10.0]
        );
    }

    #[test]
    fn transforms_round_trip() {
        let m = parse_transform("translate(3 4) rotate(30, 5, 6), scale(2,-3) skewX(10)");
        for (got, want) in mul(m, invert(m).unwrap()).iter().zip(IDENTITY) {
            assert!((got - want).abs() < 1e-9);
        }
    }
}
