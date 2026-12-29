//! Turns ruling lines into tables, including merged cells.

use crate::geometry::{Rect, Rules, Segment};

/// Lines closer than this are the same line.
const SNAP: f32 = 2.0;
/// Largest gap bridged when joining the pieces (or dots) of one line.
const JOIN_GAP: f32 = 3.0;
/// Anything shorter than this, once joined, is not a table border.
const MIN_LINE: f32 = 6.0;
/// Rows and columns thinner than this are artefacts.
const MIN_CELL: f32 = 4.0;
/// Share of a table's width its top and bottom lines must span. Less than
/// all of it, because the top left corner is often left open.
const MIN_FRAME: f32 = 0.6;

/// A cell, possibly spanning several rows and columns (bounds inclusive).
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub row0: usize,
    pub col0: usize,
    pub row1: usize,
    pub col1: usize,
    pub rect: Rect,
}

#[derive(Debug, Clone)]
pub struct Grid {
    pub rows: usize,
    pub cols: usize,
    pub rect: Rect,
    pub cells: Vec<Cell>,
}

impl Grid {
    /// Rows taken up by the header: as many as its tallest cell spans.
    pub fn header_rows(&self) -> usize {
        let top = self.cells.iter().filter(|c| c.row0 == 0);
        top.map(|c| c.row1 + 1).max().unwrap_or(1)
    }

    /// Expands one text per cell into rows. A merged cell's value is repeated
    /// everywhere it spans, except for full-width notes and titles, which are
    /// written once.
    pub fn to_rows(&self, texts: &[String]) -> Vec<Vec<String>> {
        let mut out = vec![vec![String::new(); self.cols]; self.rows];
        for (cell, text) in self.cells.iter().zip(texts) {
            let full_width = self.cols > 1 && cell.col0 == 0 && cell.col1 + 1 == self.cols;
            let last_col = if full_width { 0 } else { cell.col1 };
            let last_row = if full_width { cell.row0 } else { cell.row1 };
            for row in &mut out[cell.row0..=last_row] {
                for value in &mut row[cell.col0..=last_col] {
                    value.clone_from(text);
                }
            }
        }
        out
    }
}

/// Finds every grid formed by the given lines, from top to bottom.
pub fn find_grids(rules: &Rules) -> Vec<Grid> {
    let horizontal = join_segments(&rules.horizontal);
    let vertical = join_segments(&rules.vertical);

    let mut grids: Vec<Grid> = connected_groups(&horizontal, &vertical)
        .into_iter()
        .filter_map(|(h, v)| build_grid(&h, &v))
        .collect();
    grids.sort_by(|a, b| {
        (a.rect.y0, a.rect.x0)
            .partial_cmp(&(b.rect.y0, b.rect.x0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    grids
}

/// Joins collinear pieces into full lines and drops the short leftovers.
fn join_segments(segments: &[Segment]) -> Vec<Segment> {
    let mut sorted: Vec<Segment> = segments.to_vec();
    sorted.sort_by(|a, b| a.pos.total_cmp(&b.pos));

    let mut out = Vec::new();
    let mut i = 0;
    while i < sorted.len() {
        let mut j = i + 1;
        while j < sorted.len()
            && sorted[j].pos - sorted[j - 1].pos <= SNAP / 2.0
            && sorted[j].pos - sorted[i].pos <= SNAP
        {
            j += 1;
        }
        let line = &mut sorted[i..j];
        line.sort_by(|a, b| a.start.total_cmp(&b.start));

        // Position is weighted by length so that stray dots don't shift it.
        let mut current = line[0];
        let mut weight = current.len().max(0.01);
        let mut weighted_pos = current.pos * weight;
        let mut flush = |seg: Segment, weighted: f32, weight: f32| {
            if seg.len() >= MIN_LINE {
                out.push(Segment {
                    pos: weighted / weight,
                    ..seg
                });
            }
        };
        for seg in &line[1..] {
            let w = seg.len().max(0.01);
            if seg.start - current.end <= JOIN_GAP {
                current.end = current.end.max(seg.end);
                weighted_pos += seg.pos * w;
                weight += w;
            } else {
                flush(current, weighted_pos, weight);
                current = *seg;
                weight = w;
                weighted_pos = seg.pos * w;
            }
        }
        flush(current, weighted_pos, weight);
        i = j;
    }

    // Thick or slightly slanted lines leave fragments alongside the main one.
    let is_fragment = |a: &Segment| {
        out.iter().any(|b| {
            (a.pos - b.pos).abs() < MIN_CELL
                && a.len() < b.len()
                && a.start >= b.start - JOIN_GAP
                && a.end <= b.end + JOIN_GAP
        })
    };
    out.iter().filter(|s| !is_fragment(s)).copied().collect()
}

/// Splits lines into groups that touch each other: one group per table.
fn connected_groups(h: &[Segment], v: &[Segment]) -> Vec<(Vec<Segment>, Vec<Segment>)> {
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }

    let mut parent: Vec<usize> = (0..h.len() + v.len()).collect();
    for (i, a) in h.iter().enumerate() {
        for (j, b) in v.iter().enumerate() {
            let touches = b.pos >= a.start - JOIN_GAP
                && b.pos <= a.end + JOIN_GAP
                && a.pos >= b.start - JOIN_GAP
                && a.pos <= b.end + JOIN_GAP;
            if touches {
                let (ra, rb) = (root(&mut parent, i), root(&mut parent, h.len() + j));
                parent[ra] = rb;
            }
        }
    }

    let mut groups = std::collections::BTreeMap::<usize, (Vec<Segment>, Vec<Segment>)>::new();
    for (i, seg) in h.iter().enumerate() {
        groups.entry(root(&mut parent, i)).or_default().0.push(*seg);
    }
    for (j, seg) in v.iter().enumerate() {
        let r = root(&mut parent, h.len() + j);
        groups.entry(r).or_default().1.push(*seg);
    }
    groups
        .into_values()
        .filter(|(h, v)| h.len() >= 2 && v.len() >= 2)
        .collect()
}

/// Row (or column) boundaries: the lines themselves, plus places where a
/// crossing line starts or stops. The latter matter for headers whose rows
/// are separated by nothing but where the column lines begin.
fn boundaries(lines: &[Segment], crossing: &[Segment]) -> Vec<f32> {
    let mut positions: Vec<f32> = lines.iter().map(|s| s.pos).collect();
    positions.sort_by(f32::total_cmp);
    positions.dedup_by(|b, a| *b - *a < MIN_CELL);

    for end in crossing.iter().flat_map(|s| [s.start, s.end]) {
        if positions.iter().all(|p| (p - end).abs() >= MIN_CELL) {
            positions.push(end);
        }
    }
    positions.sort_by(f32::total_cmp);
    positions
}

/// Whether lines at `pos` cover at least the given share of `from..to`.
fn covers(lines: &[Segment], pos: f32, from: f32, to: f32, share: f32) -> bool {
    let covered: f32 = lines
        .iter()
        .filter(|s| (s.pos - pos).abs() < MIN_CELL)
        .map(|s| (s.end.min(to) - s.start.max(from)).max(0.0))
        .sum();
    covered >= share * (to - from)
}

fn build_grid(h: &[Segment], v: &[Segment]) -> Option<Grid> {
    let ys = boundaries(h, v);
    let xs = boundaries(v, h);
    if ys.len() < 2 || xs.len() < 2 {
        return None;
    }
    let (rows, cols) = (ys.len() - 1, xs.len() - 1);
    // Technical drawings also contain crossing lines, but no proper frame.
    if ![ys[0], ys[rows]]
        .iter()
        .all(|&y| covers(h, y, xs[0], xs[cols], MIN_FRAME))
    {
        return None;
    }

    // above[r][c]: wall on top of cell (r, c). left[r][c]: wall on its left.
    let above: Vec<Vec<bool>> = ys
        .iter()
        .map(|&y| {
            (0..cols)
                .map(|c| covers(h, y, xs[c], xs[c + 1], 0.5))
                .collect()
        })
        .collect();
    let left: Vec<Vec<bool>> = (0..rows)
        .map(|r| {
            xs.iter()
                .map(|&x| covers(v, x, ys[r], ys[r + 1], 0.5))
                .collect()
        })
        .collect();

    // Two neighbours belong to one merged cell when nothing separates them
    // and their outer edges agree. The second test keeps a column apart from
    // its neighbour when the line between them was simply not drawn.
    let joins_right = |r: usize, c: usize| {
        !left[r][c + 1] && above[r][c] == above[r][c + 1] && above[r + 1][c] == above[r + 1][c + 1]
    };
    let joins_down = |r: usize, c: usize| {
        !above[r + 1][c] && left[r][c] == left[r + 1][c] && left[r][c + 1] == left[r + 1][c + 1]
    };

    let mut owner = vec![vec![usize::MAX; cols]; rows];
    let mut spans: Vec<(usize, usize, usize, usize)> = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            if owner[r][c] != usize::MAX {
                continue;
            }
            let mut c1 = c;
            while c1 + 1 < cols && owner[r][c1 + 1] == usize::MAX && joins_right(r, c1) {
                c1 += 1;
            }
            let mut r1 = r;
            while r1 + 1 < rows
                && (c..=c1).all(|k| owner[r1 + 1][k] == usize::MAX && joins_down(r1, k))
                && (c..c1).all(|k| !left[r1 + 1][k + 1])
            {
                r1 += 1;
            }
            for row in &mut owner[r..=r1] {
                row[c..=c1].fill(spans.len());
            }
            spans.push((r, c, r1, c1));
        }
    }
    if spans.len() < 2 {
        return None;
    }

    // Drop boundaries that separate nothing.
    let keep_row: Vec<bool> = (0..rows)
        .map(|r| r == 0 || owner[r] != owner[r - 1])
        .collect();
    let keep_col: Vec<bool> = (0..cols)
        .map(|c| c == 0 || owner.iter().any(|row| row[c] != row[c - 1]))
        .collect();
    let new_index = |keep: &[bool], i: usize| keep[..=i].iter().filter(|k| **k).count() - 1;

    let cells = spans
        .into_iter()
        .map(|(r0, c0, r1, c1)| Cell {
            row0: new_index(&keep_row, r0),
            col0: new_index(&keep_col, c0),
            row1: new_index(&keep_row, r1),
            col1: new_index(&keep_col, c1),
            rect: Rect {
                x0: xs[c0],
                y0: ys[r0],
                x1: xs[c1 + 1],
                y1: ys[r1 + 1],
            },
        })
        .collect();

    Some(Grid {
        rows: keep_row.iter().filter(|k| **k).count(),
        cols: keep_col.iter().filter(|k| **k).count(),
        rect: Rect {
            x0: xs[0],
            y0: ys[0],
            x1: xs[cols],
            y1: ys[rows],
        },
        cells,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(pos: f32, start: f32, end: f32) -> Segment {
        Segment { pos, start, end }
    }

    fn only_grid(horizontal: Vec<Segment>, vertical: Vec<Segment>) -> Grid {
        let mut grids = find_grids(&Rules {
            horizontal,
            vertical,
        });
        assert_eq!(grids.len(), 1);
        grids.remove(0)
    }

    fn numbered(grid: &Grid) -> Vec<Vec<String>> {
        let texts: Vec<String> = (0..grid.cells.len()).map(|i| i.to_string()).collect();
        grid.to_rows(&texts)
    }

    #[test]
    fn plain_grid() {
        let lines = || (0..4).map(|i| seg(i as f32 * 20.0, 0.0, 60.0)).collect();
        let grid = only_grid(lines(), lines());
        assert_eq!((grid.rows, grid.cols, grid.cells.len()), (3, 3, 9));
    }

    #[test]
    fn dotted_lines_are_joined() {
        let dots = |pos: f32| (0..60).map(move |i| seg(pos, i as f32, i as f32 + 0.5));
        let h = [0.0, 20.0, 40.0].into_iter().flat_map(dots).collect();
        let v = [0.0, 30.0, 60.0]
            .into_iter()
            .flat_map(dots)
            .collect::<Vec<_>>();
        let v = v.into_iter().filter(|s| s.end <= 40.5).collect();
        let grid = only_grid(h, v);
        assert_eq!((grid.rows, grid.cols), (2, 2));
    }

    #[test]
    fn row_span_is_repeated() {
        // The first column spans both rows.
        let grid = only_grid(
            vec![
                seg(0.0, 0.0, 60.0),
                seg(20.0, 30.0, 60.0),
                seg(40.0, 0.0, 60.0),
            ],
            vec![
                seg(0.0, 0.0, 40.0),
                seg(30.0, 0.0, 40.0),
                seg(60.0, 0.0, 40.0),
            ],
        );
        assert_eq!(numbered(&grid), [["0", "1"], ["0", "2"]]);
    }

    #[test]
    fn header_split_without_a_rule() {
        // The column line starts below the header text, with no row line there.
        let grid = only_grid(
            vec![
                seg(0.0, 0.0, 60.0),
                seg(40.0, 0.0, 60.0),
                seg(60.0, 0.0, 60.0),
            ],
            vec![
                seg(0.0, 0.0, 60.0),
                seg(30.0, 20.0, 60.0),
                seg(60.0, 0.0, 60.0),
            ],
        );
        assert_eq!(numbered(&grid), [["0", ""], ["1", "2"], ["3", "4"]]);
    }

    #[test]
    fn missing_side_does_not_merge_columns() {
        // Column 1 has no right border and no row lines; column 2 has rows.
        let grid = only_grid(
            vec![
                seg(0.0, 0.0, 60.0),
                seg(20.0, 30.0, 60.0),
                seg(40.0, 30.0, 60.0),
                seg(60.0, 0.0, 60.0),
            ],
            vec![seg(0.0, 0.0, 60.0), seg(60.0, 0.0, 60.0)],
        );
        assert_eq!(numbered(&grid)[1], ["0", "2"]);
    }

    #[test]
    fn separate_tables_stay_separate() {
        let v = |x: f32| [seg(x, 0.0, 20.0), seg(x, 100.0, 120.0)];
        let grids = find_grids(&Rules {
            horizontal: [0.0, 20.0, 100.0, 120.0]
                .map(|y| seg(y, 0.0, 60.0))
                .to_vec(),
            vertical: [0.0, 30.0, 60.0].into_iter().flat_map(v).collect(),
        });
        assert_eq!(grids.len(), 2);
    }
}
