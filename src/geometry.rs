//! Page geometry, in points (1/72 inch) with the origin at the top left.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
}

/// An axis-aligned line. For a horizontal line `pos` is its y and
/// `start..end` its x extent; for a vertical line it is the other way round.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    pub pos: f32,
    pub start: f32,
    pub end: f32,
}

impl Segment {
    pub fn len(&self) -> f32 {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }
}

/// The ruling lines of one page.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    pub horizontal: Vec<Segment>,
    pub vertical: Vec<Segment>,
}
