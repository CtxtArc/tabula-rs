//! Finds ruling lines in a page image, for scans.

use crate::geometry::{Rules, Segment};

/// An 8-bit greyscale image.
#[derive(Debug, Clone)]
pub struct Gray {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Gray {
    pub fn row(&self, y: usize) -> &[u8] {
        &self.data[y * self.width..(y + 1) * self.width]
    }

    fn transposed(&self) -> Gray {
        const BLOCK: usize = 32;
        let (w, h) = (self.width, self.height);
        let mut data = vec![0; w * h];
        for by in (0..h).step_by(BLOCK) {
            for bx in (0..w).step_by(BLOCK) {
                for y in by..(by + BLOCK).min(h) {
                    for x in bx..(bx + BLOCK).min(w) {
                        data[x * h + y] = self.data[y * w + x];
                    }
                }
            }
        }
        Gray {
            width: h,
            height: w,
            data,
        }
    }

    /// Rotates about the centre, keeping the size and filling with white.
    fn rotated(&self, radians: f32) -> Gray {
        let (sin, cos) = radians.sin_cos();
        let (cx, cy) = (self.width as f32 / 2.0, self.height as f32 / 2.0);
        let mut data = vec![255; self.data.len()];
        for y in 0..self.height {
            let dy = y as f32 - cy;
            for x in 0..self.width {
                let dx = x as f32 - cx;
                let sx = cx + dx * cos - dy * sin;
                let sy = cy + dx * sin + dy * cos;
                if sx < 0.0 || sy < 0.0 {
                    continue;
                }
                let (ix, iy) = (sx as usize, sy as usize);
                if ix + 1 >= self.width || iy + 1 >= self.height {
                    continue;
                }
                let (fx, fy) = (sx - ix as f32, sy - iy as f32);
                let at = |x: usize, y: usize| self.data[y * self.width + x] as f32;
                let top = at(ix, iy) * (1.0 - fx) + at(ix + 1, iy) * fx;
                let bottom = at(ix, iy + 1) * (1.0 - fx) + at(ix + 1, iy + 1) * fx;
                data[y * self.width + x] = (top * (1.0 - fy) + bottom * fy) as u8;
            }
        }
        Gray {
            width: self.width,
            height: self.height,
            data,
        }
    }

    fn histogram(&self) -> [f64; 256] {
        let mut histogram = [0f64; 256];
        for &p in &self.data {
            histogram[p as usize] += 1.0;
        }
        histogram
    }

    /// A lighter level than [`Gray::ink_threshold`], which also catches the
    /// thin and dotted lines that scanning turns grey.
    fn faint_threshold(&self) -> u8 {
        let ink = self.ink_threshold() as usize;
        let histogram = self.histogram();
        let paper = (ink..256).max_by(|&a, &b| histogram[a].total_cmp(&histogram[b]));
        (ink + (paper.unwrap_or(255) - ink) * 2 / 5) as u8
    }

    /// The level separating ink from paper (Otsu's method, kept in a range
    /// that is sensible for documents).
    pub fn ink_threshold(&self) -> u8 {
        let histogram = self.histogram();
        let total = self.data.len() as f64;
        let sum: f64 = histogram
            .iter()
            .enumerate()
            .map(|(i, n)| i as f64 * n)
            .sum();
        let (mut below, mut sum_below, mut best, mut level) = (0.0, 0.0, 0.0, 128);
        for (i, n) in histogram.iter().enumerate() {
            below += n;
            sum_below += i as f64 * n;
            if below == 0.0 || below == total {
                continue;
            }
            let diff = sum_below / below - (sum - sum_below) / (total - below);
            let variance = below * (total - below) * diff * diff;
            if variance > best {
                best = variance;
                level = i;
            }
        }
        level.clamp(110, 190) as u8
    }
}

/// Straightens a scan that was fed in at a slight angle.
pub fn deskew(image: Gray) -> Gray {
    let angle = skew(&image);
    if angle.abs() < 0.0008 {
        image
    } else {
        image.rotated(angle)
    }
}

/// Skew in radians, up to about three degrees either way: the slope along
/// which ink piles up into the sharpest rows.
fn skew(image: &Gray) -> f32 {
    const LIMIT: f32 = 0.055;
    let threshold = image.ink_threshold();
    let mut ink: Vec<(f32, f32)> = Vec::new();
    for y in 0..image.height {
        // A different offset per row avoids sampling only some columns.
        for x in ((y * 3) % 7..image.width).step_by(7) {
            if image.data[y * image.width + x] < threshold {
                ink.push((x as f32, y as f32));
            }
        }
    }
    if ink.len() < 500 {
        return 0.0;
    }

    let margin = (image.width as f32 * LIMIT) as usize + 2;
    let mut bins = vec![0u32; image.height + 2 * margin];
    let mut score = |slope: f32| -> u64 {
        bins.fill(0);
        for (x, y) in &ink {
            bins[(y - x * slope + margin as f32) as usize] += 1;
        }
        bins.iter().map(|&n| n as u64 * n as u64).sum()
    };
    let mut best = (score(0.0), 0.0f32);
    for (step, range) in [(0.002f32, LIMIT - 0.003), (0.0003, 0.002)] {
        let centre = best.1;
        let n = (range / step) as i32;
        for i in -n..=n {
            let slope = centre + i as f32 * step;
            let s = score(slope);
            if s > best.0 {
                best = (s, slope);
            }
        }
    }
    best.1.atan()
}

/// Finds horizontal and vertical lines, solid or dotted. Positions are
/// returned in points.
pub fn find_rules(image: &Gray, dpi: f32) -> Rules {
    let threshold = image.faint_threshold();
    Rules {
        horizontal: find_lines(image, threshold, dpi),
        vertical: find_lines(&image.transposed(), threshold, dpi),
    }
}

const MAX_INK_BESIDE_LINE: f32 = 0.12;

struct Stroke {
    start: usize,
    end: usize,
    first_row: usize,
    last_row: usize,
    ink: usize,
    /// Share of the best row that is ink rather than bridged gaps.
    solidity: f32,
    weighted_row: usize,
}

fn find_lines(image: &Gray, threshold: u8, dpi: f32) -> Vec<Segment> {
    let points = 72.0 / dpi;
    let bridge = (1.3 / points) as usize;
    let min_length = (11.0 / points) as usize;
    let max_thickness = 4.0 / points;
    let max_dotted_thickness = 1.7 / points;

    let mut open: Vec<Stroke> = Vec::new();
    let mut done: Vec<Stroke> = Vec::new();
    for y in 0..image.height {
        for (start, end, dark) in dark_runs(image.row(y), threshold, bridge, min_length) {
            let length = end - start;
            let solidity = dark as f32 / length as f32;
            let touching = open
                .iter_mut()
                .find(|s| s.last_row + 2 >= y && s.start <= end && start <= s.end);
            match touching {
                Some(s) => {
                    s.start = s.start.min(start);
                    s.end = s.end.max(end);
                    s.last_row = y;
                    s.ink += length;
                    s.solidity = s.solidity.max(solidity);
                    s.weighted_row += length * y;
                }
                None => open.push(Stroke {
                    start,
                    end,
                    first_row: y,
                    last_row: y,
                    ink: length,
                    solidity,
                    weighted_row: length * y,
                }),
            }
        }
        let mut i = 0;
        while i < open.len() {
            if open[i].last_row + 2 < y {
                done.push(open.swap_remove(i));
            } else {
                i += 1;
            }
        }
    }
    done.append(&mut open);

    // A row of tightly set text can look like a dotted line, but it has more
    // ink right next to it; a real line has paper on both sides.
    let beside = (0.9 / points).round() as usize;
    let crowded = |s: &Stroke, y: Option<usize>| {
        y.filter(|y| *y < image.height).is_some_and(|y| {
            let row = &image.row(y)[s.start..s.end];
            let ink = row.iter().filter(|&&p| p < threshold).count();
            ink as f32 > MAX_INK_BESIDE_LINE * row.len() as f32
        })
    };

    done.iter()
        .filter(|s| {
            let thickness = s.ink as f32 / (s.end - s.start) as f32;
            if s.solidity > 0.95 {
                return thickness <= max_thickness;
            }
            thickness <= max_dotted_thickness
                && !crowded(s, s.first_row.checked_sub(beside))
                && !crowded(s, Some(s.last_row + beside))
        })
        .map(|s| Segment {
            pos: (s.weighted_row as f32 / s.ink as f32 + 0.5) * points,
            start: s.start as f32 * points,
            end: s.end as f32 * points,
        })
        .collect()
}

/// Stretches of ink at least `min_length` long, ignoring gaps up to `bridge`:
/// their start, end, and number of dark pixels.
fn dark_runs(
    row: &[u8],
    threshold: u8,
    bridge: usize,
    min_length: usize,
) -> Vec<(usize, usize, usize)> {
    let mut runs = Vec::new();
    let mut run = (0, 0, 0);
    for (x, &p) in row.iter().enumerate() {
        if p >= threshold {
            continue;
        }
        if run.2 > 0 && x - run.1 <= bridge {
            run = (run.0, x + 1, run.2 + 1);
        } else {
            runs.push(run);
            run = (x, x + 1, 1);
        }
    }
    runs.push(run);
    runs.retain(|(start, end, _)| end - start >= min_length);
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::find_grids;

    /// A 3x2 grid of 100 px cells at 300 dpi, sheared by `slope`.
    fn page(slope: f32) -> Gray {
        let mut image = Gray {
            width: 600,
            height: 700,
            data: vec![255; 600 * 700],
        };
        let mut dot = |x: f32, y: f32| {
            let (x, y) = (x - y * slope, y + x * slope);
            for d in 0..4 {
                image.data[(y as usize + d) * 600 + x as usize] = 0;
                image.data[y as usize * 600 + x as usize + d] = 0;
            }
        };
        for i in 0..=300 {
            for y in [100.0, 200.0, 300.0, 400.0] {
                if i <= 200 {
                    dot(100.0 + i as f32, y);
                }
            }
            for x in [100.0, 200.0, 300.0] {
                dot(x, 100.0 + i as f32);
            }
        }
        image
    }

    #[test]
    fn straight_and_skewed_pages() {
        for slope in [0.0, 0.02, -0.03] {
            let grids = find_grids(&find_rules(&deskew(page(slope)), 300.0));
            assert_eq!(grids.len(), 1, "slope {slope}");
            assert_eq!((grids[0].rows, grids[0].cols), (3, 2), "slope {slope}");
        }
    }
}
