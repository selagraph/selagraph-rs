//! Rendering the diagram model to the visual targets beyond Mermaid and
//! PlantUML: SVG, PostScript and PNG (R4, *Diagrams and visual*).
//!
//! The diagram model has one layout shared by every visual renderer: a
//! sequence diagram places its participants on lifelines and its edges as
//! horizontal messages; every other diagram lays its nodes out in a grid of
//! boxes with edges between their centres. [`Diagram::to_svg`],
//! [`Diagram::to_ps`] and [`Diagram::to_png`] render that layout.
//!
//! The PNG encoder and the bitmap font are deterministic and dependency-free
//! beyond zlib framing: the same diagram produces the same bytes.

use crate::algebra::diagram::Diagram;

/// The width of the diagram canvas, in pixels and points.
pub const DIAGRAM_WIDTH: usize = 800;
const MARGIN: usize = 24;
const BOX_WIDTH: usize = 140;
const LINE_HEIGHT: usize = 36;

/// A box of the layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedBox {
    /// Left edge.
    pub x: usize,
    /// Top edge.
    pub y: usize,
    /// Width.
    pub width: usize,
    /// Height.
    pub height: usize,
    /// The node label.
    pub label: String,
    /// Class members, in order.
    pub members: Vec<String>,
}

/// A straight line of the layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedLine {
    /// Start point.
    pub x1: usize,
    /// Start point.
    pub y1: usize,
    /// End point.
    pub x2: usize,
    /// End point.
    pub y2: usize,
    /// Whether the line is dashed.
    pub dashed: bool,
}

/// A text run of the layout. The `y` is the text baseline in SVG terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedText {
    /// The left edge of the text.
    pub x: usize,
    /// The baseline.
    pub y: usize,
    /// The text.
    pub text: String,
    /// The font size.
    pub size: usize,
    /// Whether the text is centred on `x` rather than left-aligned.
    pub centered: bool,
    /// Whether the text is monospace.
    pub mono: bool,
    /// Whether the text is bold.
    pub bold: bool,
}

/// The laid-out diagram: its canvas size and primitives in paint order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramLayout {
    /// Canvas width.
    pub width: usize,
    /// Canvas height.
    pub height: usize,
    /// Boxes to fill and stroke.
    pub boxes: Vec<PlacedBox>,
    /// Lines to stroke (dashed or solid).
    pub lines: Vec<PlacedLine>,
    /// Text runs.
    pub texts: Vec<PlacedText>,
}

fn box_height(node: &crate::algebra::diagram::DiagramNode) -> usize {
    36 + if node.members.is_empty() {
        0
    } else {
        16 * node.members.len() + 8
    }
}

/// Lay a diagram out on the shared canvas.
pub fn layout(diagram: &Diagram) -> DiagramLayout {
    if diagram.kind == "sequence" {
        let count = diagram.nodes.len().max(1);
        let spacing = ((DIAGRAM_WIDTH - 2 * MARGIN) / count).max(BOX_WIDTH + 16);
        let height = MARGIN * 2 + 60 + diagram.edges.len().max(1) * LINE_HEIGHT;
        let mut layout = DiagramLayout {
            width: DIAGRAM_WIDTH,
            height,
            boxes: Vec::new(),
            lines: Vec::new(),
            texts: Vec::new(),
        };
        let mut positions = Vec::new();
        for (index, node) in diagram.nodes.iter().enumerate() {
            let x = MARGIN + index * spacing;
            let y = MARGIN;
            let center = x + BOX_WIDTH / 2;
            positions.push((node.id.clone(), center));
            layout.boxes.push(PlacedBox {
                x,
                y,
                width: BOX_WIDTH,
                height: 32,
                label: node.label.clone(),
                members: Vec::new(),
            });
            layout.texts.push(PlacedText {
                x: center,
                y: y + 21,
                text: node.label.clone(),
                size: 13,
                centered: true,
                mono: false,
                bold: false,
            });
            layout.lines.push(PlacedLine {
                x1: center,
                y1: y + 32,
                x2: center,
                y2: height - MARGIN,
                dashed: true,
            });
        }
        for (index, edge) in diagram.edges.iter().enumerate() {
            let y = MARGIN + 56 + index * LINE_HEIGHT;
            let from = positions
                .iter()
                .find(|(id, _)| id == &edge.from)
                .map(|(_, x)| *x)
                .unwrap_or(MARGIN + BOX_WIDTH / 2);
            let to = positions
                .iter()
                .find(|(id, _)| id == &edge.to)
                .map(|(_, x)| *x)
                .unwrap_or(MARGIN + BOX_WIDTH / 2);
            layout.lines.push(PlacedLine {
                x1: from,
                y1: y,
                x2: to,
                y2: y,
                dashed: edge.dashed,
            });
            if let Some(label) = &edge.label {
                if !label.is_empty() {
                    layout.texts.push(PlacedText {
                        x: (from + to) / 2,
                        y: y.saturating_sub(5),
                        text: label.clone(),
                        size: 12,
                        centered: true,
                        mono: false,
                        bold: false,
                    });
                }
            }
        }
        return layout;
    }
    let columns = diagram.nodes.len().clamp(1, 3);
    let rows = diagram.nodes.len().div_ceil(columns).max(1);
    let cell_width = (DIAGRAM_WIDTH - 2 * MARGIN) / columns;
    let max_height = diagram.nodes.iter().map(box_height).max().unwrap_or(36) + 32;
    let height = MARGIN * 2 + rows * max_height;
    let mut layout = DiagramLayout {
        width: DIAGRAM_WIDTH,
        height,
        boxes: Vec::new(),
        lines: Vec::new(),
        texts: Vec::new(),
    };
    let mut boxes: Vec<(&str, usize, usize, usize, usize)> = Vec::new();
    for (index, node) in diagram.nodes.iter().enumerate() {
        let column = index % columns;
        let row = index / columns;
        let x = MARGIN + column * cell_width + 8;
        let y = MARGIN + row * max_height + 8;
        let width = cell_width - 16;
        let box_h = box_height(node);
        boxes.push((node.id.as_str(), x, y, width, box_h));
        layout.boxes.push(PlacedBox {
            x,
            y,
            width,
            height: box_h,
            label: node.label.clone(),
            members: node.members.clone(),
        });
        layout.texts.push(PlacedText {
            x: x + 8,
            y: y + 20,
            text: node.label.clone(),
            size: 13,
            centered: false,
            mono: false,
            bold: true,
        });
        for (member_index, member) in node.members.iter().enumerate() {
            layout.texts.push(PlacedText {
                x: x + 8,
                y: y + 38 + member_index * 16,
                text: member.clone(),
                size: 11,
                centered: false,
                mono: true,
                bold: false,
            });
        }
    }
    for edge in &diagram.edges {
        let Some((_, fx, fy, fw, fh)) = boxes
            .iter()
            .find(|(id, ..)| *id == edge.from.as_str())
            .copied()
        else {
            continue;
        };
        let Some((_, tx, ty, tw, th)) = boxes
            .iter()
            .find(|(id, ..)| *id == edge.to.as_str())
            .copied()
        else {
            continue;
        };
        let x1 = fx + fw / 2;
        let y1 = fy + fh / 2;
        let x2 = tx + tw / 2;
        let y2 = ty + th / 2;
        layout.lines.push(PlacedLine {
            x1,
            y1,
            x2,
            y2,
            dashed: edge.dashed,
        });
        if let Some(label) = &edge.label {
            if !label.is_empty() {
                layout.texts.push(PlacedText {
                    x: (x1 + x2) / 2,
                    y: (y1 + y2) / 2,
                    text: label.clone(),
                    size: 12,
                    centered: true,
                    mono: false,
                    bold: false,
                });
            }
        }
    }
    layout
}

fn svg_escape(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

/// Render the diagram layout to SVG.
pub fn render_svg(diagram: &Diagram) -> String {
    let layout = layout(diagram);
    let width = layout.width;
    let height = layout.height;
    let mut out = String::new();
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">\n"
    ));
    out.push_str(&format!(
        "<rect width=\"{width}\" height=\"{height}\" fill=\"#ffffff\"/>\n"
    ));
    for placed in &layout.boxes {
        out.push_str(&format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#f4f4f4\" stroke=\"#333333\"/>\n",
            placed.x, placed.y, placed.width, placed.height
        ));
    }
    let mut drawn_lines = String::new();
    for line in &layout.lines {
        let dash = if line.dashed {
            " stroke-dasharray=\"5 4\""
        } else {
            ""
        };
        drawn_lines.push_str(&format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#333333\"{dash}/>\n",
            line.x1, line.y1, line.x2, line.y2
        ));
    }
    // Lines are drawn before the text so labels stay legible.
    out.push_str(&drawn_lines);
    for text in &layout.texts {
        let anchor = if text.centered {
            " text-anchor=\"middle\""
        } else {
            ""
        };
        let weight = if text.bold {
            " font-weight=\"bold\""
        } else {
            ""
        };
        let family = if text.mono {
            "Courier, monospace"
        } else {
            "Helvetica, Arial, sans-serif"
        };
        out.push_str(&format!(
            "<text x=\"{}\" y=\"{}\"{anchor} font-family=\"{family}\" font-size=\"{}\"{weight} fill=\"#000000\">{}</text>\n",
            text.x,
            text.y,
            text.size,
            svg_escape(&text.text)
        ));
    }
    out.push_str("</svg>\n");
    out
}

fn ps_escape(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        match character {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(character);
            }
            '\n' | '\r' => out.push(' '),
            other if other.is_ascii() => out.push(other),
            other => {
                // PostScript standard fonts do not cover arbitrary Unicode;
                // unsupported characters are replaced in the text run.
                let _ = other;
                out.push('?');
            }
        }
    }
    out
}

/// Render the diagram layout to a PostScript 3 document (R4 visual target
/// `ps`). The page is the diagram canvas in points, with boxes, lines and
/// text drawn through the standard Helvetica and Courier fonts.
pub fn render_ps(diagram: &Diagram) -> String {
    render_ps_document(&[diagram])
}

fn ps_page(layout: &DiagramLayout, out: &mut String) {
    let height = layout.height;
    out.push_str("1 setlinejoin 1 setlinecap\n");
    out.push_str(&format!(
        "1 1 1 setrgbcolor 0 0 {} {height} rectfill\n",
        layout.width
    ));
    out.push_str("0.2 0.2 0.2 setrgbcolor 1 setlinewidth\n");
    for placed in &layout.boxes {
        let top = height.saturating_sub(placed.y + placed.height);
        out.push_str(&format!(
            "0.957 0.957 0.957 setrgbcolor newpath {} {} {} {} rectfill\n",
            placed.x, top, placed.width, placed.height
        ));
        out.push_str(&format!(
            "0.2 0.2 0.2 setrgbcolor newpath {} {} {} {} rectstroke\n",
            placed.x, top, placed.width, placed.height
        ));
    }
    for line in &layout.lines {
        let y1 = height.saturating_sub(line.y1);
        let y2 = height.saturating_sub(line.y2);
        out.push_str("0.2 0.2 0.2 setrgbcolor 1 setlinewidth newpath\n");
        if line.dashed {
            out.push_str("[5 4] 0 setdash\n");
        } else {
            out.push_str("[] 0 setdash\n");
        }
        out.push_str(&format!(
            "{} {} moveto {} {} lineto stroke\n",
            line.x1, y1, line.x2, y2
        ));
    }
    out.push_str("[] 0 setdash 0 0 0 setrgbcolor\n");
    for text in &layout.texts {
        let baseline = height.saturating_sub(text.y) + text.size / 3;
        let font = if text.mono {
            if text.bold {
                "Courier-Bold"
            } else {
                "Courier"
            }
        } else if text.bold {
            "Helvetica-Bold"
        } else {
            "Helvetica"
        };
        out.push_str(&format!(
            "/{font} findfont {} scalefont setfont\n",
            text.size
        ));
        let escaped = ps_escape(&text.text);
        if text.centered {
            out.push_str(&format!(
                "gsave {} {} moveto ({escaped}) dup stringwidth pop 2 div neg 0 rmoveto show grestore\n",
                text.x, baseline
            ));
        } else {
            out.push_str(&format!(
                "{} {} moveto ({escaped}) show\n",
                text.x, baseline
            ));
        }
    }
}

/// Render a document's diagram layouts as one PostScript 3 document with one
/// page per diagram. A document with no diagram produces one empty page.
pub fn render_ps_document(diagrams: &[&Diagram]) -> String {
    let layouts: Vec<DiagramLayout> = diagrams.iter().map(|diagram| layout(diagram)).collect();
    let pages = layouts.len().max(1);
    let first = layouts.first();
    let (width, height) = first
        .map(|layout| (layout.width, layout.height))
        .unwrap_or((DIAGRAM_WIDTH, 48));
    let mut out = String::new();
    out.push_str("%!PS-Adobe-3.0\n");
    out.push_str("%%Creator: Selagraph\n");
    out.push_str("%%Title: Selagraph diagrams\n");
    out.push_str(&format!("%%BoundingBox: 0 0 {} {height}\n", width));
    out.push_str(&format!("%%Pages: {pages}\n%%EndComments\n"));
    for (index, layout) in layouts.iter().enumerate() {
        out.push_str(&format!("%%Page: {} {}\n", index + 1, index + 1));
        ps_page(layout, &mut out);
        out.push_str("showpage\n");
    }
    if layouts.is_empty() {
        out.push_str("%%Page: 1 1\n1 1 1 setrgbcolor 0 0 800 48 rectfill\nshowpage\n");
    }
    out.push_str("%%EOF\n");
    out
}

// --- PNG --------------------------------------------------------------------

/// A 5x7 bitmap font, five columns per glyph (bit 0 is the top row).
fn glyph(character: char) -> Option<[u8; 5]> {
    let upper = character.to_ascii_uppercase();
    Some(match upper {
        ' ' => [0, 0, 0, 0, 0],
        'A' => [0x7E, 0x11, 0x11, 0x11, 0x7E],
        'B' => [0x7F, 0x49, 0x49, 0x49, 0x36],
        'C' => [0x3E, 0x41, 0x41, 0x41, 0x22],
        'D' => [0x7F, 0x41, 0x41, 0x22, 0x1C],
        'E' => [0x7F, 0x49, 0x49, 0x49, 0x41],
        'F' => [0x7F, 0x09, 0x09, 0x09, 0x01],
        'G' => [0x3E, 0x41, 0x49, 0x49, 0x7A],
        'H' => [0x7F, 0x08, 0x08, 0x08, 0x7F],
        'I' => [0x00, 0x41, 0x7F, 0x41, 0x00],
        'J' => [0x20, 0x40, 0x41, 0x3F, 0x01],
        'K' => [0x7F, 0x08, 0x14, 0x22, 0x41],
        'L' => [0x7F, 0x40, 0x40, 0x40, 0x40],
        'M' => [0x7F, 0x02, 0x0C, 0x02, 0x7F],
        'N' => [0x7F, 0x04, 0x08, 0x10, 0x7F],
        'O' => [0x3E, 0x41, 0x41, 0x41, 0x3E],
        'P' => [0x7F, 0x09, 0x09, 0x09, 0x06],
        'Q' => [0x3E, 0x41, 0x51, 0x21, 0x5E],
        'R' => [0x7F, 0x09, 0x19, 0x29, 0x46],
        'S' => [0x46, 0x49, 0x49, 0x49, 0x31],
        'T' => [0x01, 0x01, 0x7F, 0x01, 0x01],
        'U' => [0x3F, 0x40, 0x40, 0x40, 0x3F],
        'V' => [0x1F, 0x20, 0x40, 0x20, 0x1F],
        'W' => [0x3F, 0x40, 0x38, 0x40, 0x3F],
        'X' => [0x63, 0x14, 0x08, 0x14, 0x63],
        'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
        'Z' => [0x61, 0x51, 0x49, 0x45, 0x43],
        '0' => [0x3E, 0x51, 0x49, 0x45, 0x3E],
        '1' => [0x00, 0x42, 0x7F, 0x40, 0x00],
        '2' => [0x42, 0x61, 0x51, 0x49, 0x46],
        '3' => [0x21, 0x41, 0x45, 0x4B, 0x31],
        '4' => [0x18, 0x14, 0x12, 0x7F, 0x10],
        '5' => [0x27, 0x45, 0x45, 0x45, 0x39],
        '6' => [0x3C, 0x4A, 0x49, 0x49, 0x30],
        '7' => [0x01, 0x71, 0x09, 0x05, 0x03],
        '8' => [0x36, 0x49, 0x49, 0x49, 0x36],
        '9' => [0x06, 0x49, 0x49, 0x29, 0x1E],
        '.' => [0x00, 0x60, 0x60, 0x00, 0x00],
        ',' => [0x00, 0x50, 0x30, 0x00, 0x00],
        ':' => [0x00, 0x36, 0x36, 0x00, 0x00],
        ';' => [0x00, 0x56, 0x36, 0x00, 0x00],
        '-' => [0x08, 0x08, 0x08, 0x08, 0x08],
        '_' => [0x40, 0x40, 0x40, 0x40, 0x40],
        '+' => [0x08, 0x08, 0x3E, 0x08, 0x08],
        '=' => [0x14, 0x14, 0x14, 0x14, 0x14],
        '/' => [0x20, 0x10, 0x08, 0x04, 0x02],
        '\\' => [0x02, 0x04, 0x08, 0x10, 0x20],
        '(' => [0x00, 0x1C, 0x22, 0x41, 0x00],
        ')' => [0x00, 0x41, 0x22, 0x1C, 0x00],
        '[' => [0x00, 0x7F, 0x41, 0x41, 0x00],
        ']' => [0x00, 0x41, 0x41, 0x7F, 0x00],
        '<' => [0x08, 0x14, 0x22, 0x41, 0x00],
        '>' => [0x00, 0x41, 0x22, 0x14, 0x08],
        '!' => [0x00, 0x00, 0x5F, 0x00, 0x00],
        '?' => [0x02, 0x01, 0x51, 0x09, 0x06],
        '\'' => [0x00, 0x05, 0x03, 0x00, 0x00],
        '"' => [0x00, 0x07, 0x00, 0x07, 0x00],
        '#' => [0x14, 0x7F, 0x14, 0x7F, 0x14],
        '%' => [0x23, 0x13, 0x08, 0x64, 0x62],
        '&' => [0x36, 0x49, 0x55, 0x22, 0x50],
        '*' => [0x14, 0x08, 0x3E, 0x08, 0x14],
        '@' => [0x32, 0x49, 0x79, 0x41, 0x3E],
        '|' => [0x00, 0x00, 0x7F, 0x00, 0x00],
        _ => return None,
    })
}

struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Self {
        Canvas {
            width,
            height,
            pixels: vec![255u8; width * height * 3],
        }
    }

    fn set(&mut self, x: usize, y: usize, rgb: [u8; 3]) {
        if x >= self.width || y >= self.height {
            return;
        }
        let offset = (y * self.width + x) * 3;
        self.pixels[offset..offset + 3].copy_from_slice(&rgb);
    }

    fn fill_rect(&mut self, x: usize, y: usize, width: usize, height: usize, rgb: [u8; 3]) {
        for py in y..(y + height).min(self.height) {
            for px in x..(x + width).min(self.width) {
                self.set(px, py, rgb);
            }
        }
    }

    fn stroke_rect(&mut self, x: usize, y: usize, width: usize, height: usize, rgb: [u8; 3]) {
        if width == 0 || height == 0 {
            return;
        }
        let right = x + width - 1;
        let bottom = y + height - 1;
        for px in x..=right {
            self.set(px, y, rgb);
            self.set(px, bottom, rgb);
        }
        for py in y..=bottom {
            self.set(x, py, rgb);
            self.set(right, py, rgb);
        }
    }

    fn line(&mut self, x1: usize, y1: usize, x2: usize, y2: usize, dashed: bool, rgb: [u8; 3]) {
        let (mut x, mut y) = (x1 as isize, y1 as isize);
        let (tx, ty) = (x2 as isize, y2 as isize);
        let dx = (tx - x).abs();
        let dy = -(ty - y).abs();
        let sx = if x < tx { 1 } else { -1 };
        let sy = if y < ty { 1 } else { -1 };
        let mut err = dx + dy;
        let mut step = 0usize;
        loop {
            let draw = !dashed || (step / 4) % 2 == 0;
            if draw && x >= 0 && y >= 0 {
                self.set(x as usize, y as usize, rgb);
            }
            if x == tx && y == ty {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
            step += 1;
        }
    }

    fn text(
        &mut self,
        x: usize,
        baseline: usize,
        text: &str,
        size: usize,
        centered: bool,
        bold: bool,
    ) {
        let scale = if size >= 13 { 2 } else { 1 };
        let advance = (5 * scale + scale) as isize;
        let total = if text.is_empty() {
            0
        } else {
            text.chars().count() * (5 * scale + scale) - scale
        };
        let start = if centered {
            (x as isize - total as isize / 2).max(0) as usize
        } else {
            x
        };
        let top = baseline.saturating_sub(7 * scale);
        for (index, character) in text.chars().enumerate() {
            let bits = glyph(character).unwrap_or([0x7F, 0x41, 0x5D, 0x41, 0x7F]);
            let origin = start + index * advance as usize;
            for (column, column_bits) in bits.iter().enumerate() {
                for row in 0..7 {
                    if column_bits & (1 << row) == 0 {
                        continue;
                    }
                    let px = origin + column * scale;
                    let py = top + row * scale;
                    self.fill_rect(px, py, scale, scale, [0, 0, 0]);
                    if bold && px + scale < self.width {
                        self.fill_rect(px + scale, py, 1, scale, [0, 0, 0]);
                    }
                }
            }
        }
    }

    fn to_png(&self) -> Vec<u8> {
        let mut raw = Vec::with_capacity((self.width * 3 + 1) * self.height);
        for row in 0..self.height {
            raw.push(0); // filter type None
            let start = row * self.width * 3;
            raw.extend_from_slice(&self.pixels[start..start + self.width * 3]);
        }
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, &raw).expect("in-memory encoding succeeds");
        let compressed = encoder.finish().expect("in-memory encoding succeeds");
        let mut out = Vec::new();
        out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&(self.width as u32).to_be_bytes());
        ihdr.extend_from_slice(&(self.height as u32).to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        push_png_chunk(&mut out, b"IHDR", &ihdr);
        push_png_chunk(&mut out, b"IDAT", &compressed);
        push_png_chunk(&mut out, b"IEND", &[]);
        out
    }
}

fn push_png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32fast::hash(&crc_input).to_be_bytes());
}

/// Render the diagram layout to a PNG image (R4 visual target `png`): a
/// truecolour 8-bit image on the shared canvas, with boxes, lines and labels
/// drawn from the built-in bitmap font.
pub fn render_png(diagram: &Diagram) -> Vec<u8> {
    render_png_document(&[diagram])
}

fn paint_layout(canvas: &mut Canvas, layout: &DiagramLayout, y_offset: usize) {
    for placed in &layout.boxes {
        canvas.fill_rect(
            placed.x,
            placed.y + y_offset,
            placed.width,
            placed.height,
            [0xf4, 0xf4, 0xf4],
        );
        canvas.stroke_rect(
            placed.x,
            placed.y + y_offset,
            placed.width,
            placed.height,
            [0x33, 0x33, 0x33],
        );
    }
    for line in &layout.lines {
        canvas.line(
            line.x1,
            line.y1 + y_offset,
            line.x2,
            line.y2 + y_offset,
            line.dashed,
            [0x33, 0x33, 0x33],
        );
    }
    for text in &layout.texts {
        canvas.text(
            text.x,
            text.y + y_offset,
            &text.text,
            text.size,
            text.centered,
            text.bold,
        );
    }
}

/// Render a document's diagram layouts as one PNG image stacked vertically.
/// A document with no diagram produces a blank white canvas.
pub fn render_png_document(diagrams: &[&Diagram]) -> Vec<u8> {
    let layouts: Vec<DiagramLayout> = diagrams.iter().map(|diagram| layout(diagram)).collect();
    if layouts.is_empty() {
        return Canvas::new(DIAGRAM_WIDTH, 48).to_png();
    }
    let width = layouts
        .iter()
        .map(|layout| layout.width)
        .max()
        .unwrap_or(DIAGRAM_WIDTH);
    let height: usize = layouts.iter().map(|layout| layout.height).sum();
    let mut canvas = Canvas::new(width, height);
    let mut y = 0usize;
    for layout in &layouts {
        paint_layout(&mut canvas, layout, y);
        y += layout.height;
    }
    canvas.to_png()
}
