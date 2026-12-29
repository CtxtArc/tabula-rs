//! Corrects OCR mistakes that change a number's meaning: lost decimal
//! commas ("7,1" read as "741" or "71") and "≤", "≥", "±" read without
//! their bar. Each is checked against the shapes actually on the page.

use crate::raster::Gray;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    /// Small and on the baseline.
    Comma,
    Period,
    /// Something above a separate flat bar, as in "≤".
    Barred,
    Other,
}

/// Fixes one line of text given its image.
pub fn repair(text: &str, image: &Gray, threshold: u8) -> String {
    let shapes = shapes(image, threshold);
    let visible: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if visible.is_empty() || shapes.is_empty() {
        return text.to_string();
    }
    if let Some(number) = repair_number(text, &visible, &shapes) {
        return number;
    }

    // Shapes and characters can only be paired up if none are touching,
    // except for the first, which always correspond.
    let aligned = shapes.len() == visible.len();
    let before_number = visible[1..]
        .iter()
        .all(|c| c.is_ascii_digit() || ",.".contains(*c));
    let mut index = 0;
    text.chars()
        .map(|c| {
            if c.is_whitespace() {
                return c;
            }
            let barred = (aligned || index == 0) && shapes.get(index) == Some(&Shape::Barred);
            index += 1;
            if barred {
                with_bar(c, before_number)
            } else {
                c
            }
        })
        .collect()
}

/// `before_number`: only digits follow, so a letter here is a misread sign.
fn with_bar(c: char, before_number: bool) -> char {
    match c {
        '<' => '≤',
        '>' => '≥',
        's' | 'S' if before_number => '≤',
        'z' | 'Z' if before_number => '≥',
        '+' => '±',
        _ => c,
    }
}

fn is_point(shape: &Shape) -> bool {
    matches!(shape, Shape::Comma | Shape::Period)
}

/// Puts the decimal separators of a plain number where the page has them.
fn repair_number(text: &str, visible: &[char], shapes: &[Shape]) -> Option<String> {
    let is_separator = |c: &char| matches!(c, ',' | '.');
    let numeric = |c: &char| c.is_ascii_digit() || is_separator(c);
    if text.contains(' ') || !visible.iter().all(numeric) {
        return None;
    }
    let points = shapes.iter().filter(|s| is_point(s)).count();
    if points != 1 || is_point(&shapes[0]) || is_point(shapes.last()?) {
        return None;
    }

    let digits: Vec<char> = visible
        .iter()
        .copied()
        .filter(|c| !is_separator(c))
        .collect();
    let digits = if digits.len() + points == shapes.len() {
        digits
    } else if visible.len() == shapes.len() {
        // The separator itself was read as a digit: drop that one.
        let kept = visible.iter().zip(shapes).filter(|(_, s)| !is_point(s));
        kept.map(|(c, _)| *c).collect()
    } else {
        return None;
    };
    let mut digits = digits.into_iter();
    shapes
        .iter()
        .map(|shape| match shape {
            Shape::Comma => Some(','),
            Shape::Period => Some('.'),
            _ => digits.next(),
        })
        .collect()
}

/// Classifies each group of inked columns, from left to right.
fn shapes(image: &Gray, threshold: u8) -> Vec<Shape> {
    let dark = |x: usize, y: usize| image.data[y * image.width + x] < threshold;
    let columns: Vec<bool> = (0..image.width)
        .map(|x| (0..image.height).any(|y| dark(x, y)))
        .collect();

    // (left, right, ink in each row) of each group.
    let mut groups: Vec<(usize, usize, Vec<usize>)> = Vec::new();
    let mut x = 0;
    while x < columns.len() {
        if !columns[x] {
            x += 1;
            continue;
        }
        let left = x;
        while x < columns.len() && columns[x] {
            x += 1;
        }
        let rows = (0..image.height)
            .map(|y| (left..x).filter(|&x| dark(x, y)).count())
            .collect();
        groups.push((left, x, rows));
    }

    let extent = |rows: &[usize]| {
        let top = rows.iter().position(|n| *n > 0).unwrap_or(0);
        let bottom = rows.iter().rposition(|n| *n > 0).map_or(0, |i| i + 1);
        (top, bottom)
    };
    let tallest = groups
        .iter()
        .map(|(_, _, rows)| extent(rows))
        .max_by_key(|(t, b)| b - t);
    let Some((line_top, line_bottom)) = tallest else {
        return Vec::new();
    };
    let line_height = (line_bottom - line_top) as f32;

    groups
        .iter()
        .map(|(left, right, rows)| {
            let (top, bottom) = extent(rows);
            let (width, height) = ((right - left) as f32, (bottom - top) as f32);
            let low = top as f32 > line_top as f32 + 0.6 * line_height;
            if low && height < 0.5 * line_height && width < 0.4 * line_height {
                return if height > 1.3 * width {
                    Shape::Comma
                } else {
                    Shape::Period
                };
            }
            if height > 0.4 * line_height && has_bar(&rows[top..bottom], width) {
                Shape::Barred
            } else {
                Shape::Other
            }
        })
        .collect()
}

/// Whether a glyph ends in a wide flat stroke, set off from the part above.
/// Scans may leave the two just touching, and the bar slightly slanted.
fn has_bar(rows: &[usize], width: f32) -> bool {
    let wide = |n: &&usize| **n as f32 >= 0.6 * width;
    let uneven = rows.iter().rev().take(2).take_while(|n| !wide(n)).count();
    let rows = &rows[..rows.len() - uneven];
    let bar = rows.iter().rev().take_while(wide).count();
    let above = &rows[..rows.len() - bar];
    let gap = above
        .iter()
        .rev()
        .take(3)
        .min()
        .copied()
        .unwrap_or(usize::MAX);
    bar > 0 && bar * 2 < above.len() && gap as f32 <= 0.35 * width
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGIT: &[(usize, usize, usize, usize)] = &[(0, 0, 12, 24)];
    const COMMA: &[(usize, usize, usize, usize)] = &[(0, 20, 4, 28)];
    const PERIOD: &[(usize, usize, usize, usize)] = &[(0, 20, 4, 24)];
    const BARRED: &[(usize, usize, usize, usize)] = &[(0, 4, 14, 18), (0, 21, 14, 24)];

    /// Draws glyphs made of (x0, y0, x1, y1) boxes, side by side.
    fn line(glyphs: &[&[(usize, usize, usize, usize)]]) -> Gray {
        let (width, height) = (20 * glyphs.len(), 32);
        let mut data = vec![255; width * height];
        for (i, glyph) in glyphs.iter().enumerate() {
            for &(x0, y0, x1, y1) in *glyph {
                for y in y0..y1 {
                    data[y * width + i * 20 + x0..y * width + i * 20 + x1].fill(0);
                }
            }
        }
        Gray {
            width,
            height,
            data,
        }
    }

    #[test]
    fn decimal_separators() {
        let comma = line(&[DIGIT, COMMA, DIGIT]);
        for misread in ["741", "71", "7.1", "7,1"] {
            assert_eq!(repair(misread, &comma, 128), "7,1", "{misread}");
        }
        assert_eq!(repair("71", &line(&[DIGIT, PERIOD, DIGIT]), 128), "7.1");
        assert_eq!(repair("741", &line(&[DIGIT, DIGIT, DIGIT]), 128), "741");
    }

    #[test]
    fn barred_signs() {
        let image = line(&[BARRED, DIGIT, DIGIT]);
        assert_eq!(repair("< 60", &image, 128), "≤ 60");
        assert_eq!(repair("s 60", &image, 128), "≤ 60");
        assert_eq!(repair("+60", &image, 128), "±60");
        assert_eq!(repair("< 60", &line(&[DIGIT, DIGIT, DIGIT]), 128), "< 60");
    }

    #[test]
    fn leaves_other_text_alone() {
        assert_eq!(
            repair("P235GH", &line(&[DIGIT, COMMA, DIGIT]), 128),
            "P235GH"
        );
    }
}
