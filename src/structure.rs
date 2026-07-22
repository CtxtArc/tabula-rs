use image::{DynamicImage, GenericImageView};

#[derive(Debug)]
pub struct CellBbox {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub row: usize,
    pub col: usize,
}

pub fn detect_grid(img: &DynamicImage) -> Vec<CellBbox> {
    let gray = img.to_luma8();
    let (width, height) = gray.dimensions();

    let mut row_sums = vec![0; height as usize];
    let mut col_sums = vec![0; width as usize];

    // 1. Projection Profile: Count black pixels in every row and column
    for y in 0..height {
        for x in 0..width {
            let pixel = gray.get_pixel(x, y)[0];
            // If the pixel is dark (threshold < 150), count it as a line pixel
            if pixel < 150 {
                row_sums[y as usize] += 1;
                col_sums[x as usize] += 1;
            }
        }
    }

    // 2. Thresholds: A line must span at least 60% of the table's width/height
    let horizontal_threshold = (width as f32 * 0.6) as u32;
    let vertical_threshold = (height as f32 * 0.6) as u32;

    let row_lines = extract_line_centers(&row_sums, horizontal_threshold);
    let col_lines = extract_line_centers(&col_sums, vertical_threshold);

    // 3. Build Cell Bounding Boxes from intersecting lines
    let mut cells = Vec::new();

    // We need at least 2 lines to make a cell
    if row_lines.len() < 2 || col_lines.len() < 2 {
        return cells;
    }

    for row_idx in 0..row_lines.len() - 1 {
        for col_idx in 0..col_lines.len() - 1 {
            let y1 = row_lines[row_idx];
            let y2 = row_lines[row_idx + 1];
            let x1 = col_lines[col_idx];
            let x2 = col_lines[col_idx + 1];

            // Add a 2-pixel margin so we don't include the black grid line in the OCR crop
            cells.push(CellBbox {
                x: x1 + 2,
                y: y1 + 2,
                width: (x2 - x1).saturating_sub(4),
                height: (y2 - y1).saturating_sub(4),
                row: row_idx,
                col: col_idx,
            });
        }
    }

    cells
}

/// Helper function to find the center coordinate of thick lines
fn extract_line_centers(sums: &[u32], threshold: u32) -> Vec<u32> {
    let mut lines = Vec::new();
    let mut in_line = false;
    let mut line_start = 0;

    for (i, &val) in sums.iter().enumerate() {
        if val > threshold {
            if !in_line {
                in_line = true;
                line_start = i;
            }
        } else if in_line {
            // Found the end of a thick line, calculate its center
            let line_end = i;
            lines.push(((line_start + line_end) / 2) as u32);
            in_line = false;
        }
    }
    lines
}
