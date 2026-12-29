//! Assigns the PDF's own characters to table cells.

use crate::geometry::Rect;
use crate::grid::Grid;

#[derive(Debug, Clone, Copy)]
pub struct Glyph {
    pub ch: char,
    /// A point well inside the glyph, used to decide which cell owns it.
    pub x: f32,
    pub y: f32,
    pub right: f32,
    pub size: f32,
    /// Inserted by the PDF engine (spaces, line breaks), so has no position.
    pub generated: bool,
}

/// Cell texts, and whether each one is readable.
pub fn fill_cells(grid: &Grid, glyphs: &[Glyph]) -> Vec<(String, bool)> {
    let mut builders: Vec<CellText> = grid.cells.iter().map(|_| CellText::default()).collect();
    let mut current: Option<usize> = None;

    for glyph in glyphs {
        if glyph.generated {
            if let Some(i) = current {
                builders[i].pause(glyph.ch == '\n' || glyph.ch == '\r');
            }
            continue;
        }
        let hit = |i: &usize| grid.cells[*i].rect.contains(glyph.x, glyph.y);
        let owner = current.filter(|i| hit(i)).or_else(|| {
            grid.rect
                .contains(glyph.x, glyph.y)
                .then(|| (0..grid.cells.len()).find(|i| hit(i)))
                .flatten()
        });
        if owner != current {
            if let Some(i) = current {
                builders[i].pause(false);
            }
            current = owner;
        }
        if let Some(i) = owner {
            builders[i].push(glyph, &grid.cells[i].rect);
        }
    }

    builders.into_iter().map(CellText::finish).collect()
}

#[derive(Default)]
struct CellText {
    text: String,
    garbled: usize,
    visible: usize,
    pending_space: bool,
    /// The line broke without a space, right against the cell's edge.
    pending_break: bool,
    last_right: f32,
}

impl CellText {
    fn pause(&mut self, line_break: bool) {
        if line_break {
            self.pending_break = !self.pending_space;
        }
        self.pending_space |= !line_break;
    }

    fn push(&mut self, glyph: &Glyph, cell: &Rect) {
        let ch = normalize(glyph.ch);
        if ch.is_whitespace() {
            self.pending_space = true;
            self.pending_break = false;
            return;
        }
        if self.pending_break {
            let last = self.text.chars().next_back().unwrap_or(' ');
            let touches_edge = cell.x1 - self.last_right < glyph.size * 1.6;
            let numeric = |c: char| c.is_ascii_digit() || matches!(c, ',' | '.');
            // A number too wide for its cell: "0,9" + "0" is "0,90".
            let split_number = numeric(last) && numeric(ch) && touches_edge;
            let split_word = last == '-' && ch.is_lowercase() && self.ends_with_hyphenated_word();
            if !split_number && !split_word {
                self.pending_space = true;
            }
        }
        if self.pending_space && !self.text.is_empty() {
            self.text.push(' ');
        }
        self.pending_space = false;
        self.pending_break = false;
        self.visible += 1;
        self.garbled += usize::from(is_garbled(ch));
        self.text.push(ch);
        self.last_right = glyph.right;
    }

    fn ends_with_hyphenated_word(&self) -> bool {
        self.text
            .chars()
            .rev()
            .nth(1)
            .is_some_and(char::is_lowercase)
    }

    fn finish(self) -> (String, bool) {
        let readable = self.garbled * 4 <= self.visible;
        (self.text, readable)
    }
}

fn is_garbled(ch: char) -> bool {
    ch == '\u{fffd}' || ch.is_control() || ('\u{e000}'..='\u{f8ff}').contains(&ch)
}

/// Maps the Symbol font's private code points to the characters they show.
fn normalize(ch: char) -> char {
    match ch {
        '\u{a0}' | '\u{2009}' | '\u{202f}' => ' ',
        // pdfium marks a hyphen at the end of a line this way.
        '\u{2}' | '\u{ad}' => '-',
        '\u{f0a3}' => '≤',
        '\u{f0b3}' => '≥',
        '\u{f0b1}' => '±',
        '\u{f0b4}' => '×',
        '\u{f0b0}' => '°',
        '\u{f0b7}' => '•',
        '\u{f02d}' => '−',
        '\u{f061}' => 'α',
        '\u{f062}' => 'β',
        '\u{f06d}' => 'µ',
        '\u{f020}'..='\u{f03f}' => char::from_u32(ch as u32 - 0xf000).unwrap_or(ch),
        _ => ch,
    }
}

/// Whether a line of text introduces a table ("Table 3", "Tableau A.1", ...).
pub fn is_caption(line: &str) -> bool {
    let line = line.trim_start().to_lowercase();
    let word: String = line.chars().take_while(|c| c.is_alphabetic()).collect();
    matches!(
        word.as_str(),
        "table" | "tableau" | "tabelle" | "tabla" | "tabella" | "tabela"
    ) && line[word.len()..]
        .trim_start()
        .chars()
        .next()
        .is_some_and(char::is_alphanumeric)
}

/// Whether a caption sits between `top` and `bottom` on the page.
pub fn has_caption(glyphs: &[Glyph], top: f32, bottom: f32) -> bool {
    let mut line = String::new();
    let mut inside = false;
    for g in glyphs {
        if g.generated && g.ch != ' ' {
            if inside && is_caption(&line) {
                return true;
            }
            line.clear();
            continue;
        }
        if !g.generated {
            inside = g.y > top && g.y < bottom;
        }
        line.push(g.ch);
    }
    inside && is_caption(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: Rect = Rect {
        x0: 0.0,
        y0: 0.0,
        x1: 30.0,
        y1: 30.0,
    };

    /// Types text into a cell; '\n' is a generated break after `right`.
    fn typed(text: &str, right: f32) -> String {
        let mut cell = CellText::default();
        for ch in text.chars() {
            if ch == '\n' {
                cell.pause(true);
            } else {
                let g = Glyph {
                    ch,
                    x: 0.0,
                    y: 0.0,
                    right,
                    size: 8.0,
                    generated: false,
                };
                cell.push(&g, &CELL);
            }
        }
        cell.finish().0
    }

    #[test]
    fn line_breaks() {
        assert_eq!(typed("0,9\n0", 28.0), "0,90");
        assert_eq!(typed("0,\n20", 28.0), "0,20");
        assert_eq!(typed("10\n20", 12.0), "10 20");
        assert_eq!(typed("Longitu-\ndinal", 28.0), "Longitu-dinal");
        assert_eq!(typed("de \nl'acier", 28.0), "de l'acier");
        assert_eq!(typed("a\nb", 28.0), "a b");
    }

    #[test]
    fn symbol_font_is_translated() {
        assert_eq!(typed("\u{f0a3} 0,04", 10.0), "≤ 0,04");
    }

    #[test]
    fn captions() {
        assert!(is_caption("Tableau 3 — Composition"));
        assert!(is_caption("Table A.1"));
        assert!(!is_caption("Tableaux de facteurs"));
        assert!(!is_caption("Les tableaux"));
    }
}
