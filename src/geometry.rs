#[derive(Debug, Clone, Copy)]
pub struct BoundingBox {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub confidence: f32,
    pub class_id: usize,
}

impl BoundingBox {
    pub fn area(&self) -> f32 {
        (self.x2 - self.x1).max(0.0) * (self.y2 - self.y1).max(0.0)
    }

    /// Calculates Intersection over Union (IoU) between two bounding boxes
    pub fn iou(&self, other: &Self) -> f32 {
        let inter_x1 = self.x1.max(other.x1);
        let inter_y1 = self.y1.max(other.y1);
        let inter_x2 = self.x2.min(other.x2);
        let inter_y2 = self.y2.min(other.y2);

        let inter_area = (inter_x2 - inter_x1).max(0.0) * (inter_y2 - inter_y1).max(0.0);
        if inter_area == 0.0 {
            return 0.0;
        }

        inter_area / (self.area() + other.area() - inter_area)
    }
}

/// Suppresses overlapping boxes, keeping only the highest confidence predictions
pub fn non_maximum_suppression(
    mut boxes: Vec<BoundingBox>,
    iou_threshold: f32,
) -> Vec<BoundingBox> {
    // Sort boxes by confidence in descending order
    boxes.sort_by(|a, b| b.confidence.partial_cmp(&a.confidence).unwrap());

    let mut keep = Vec::new();
    while !boxes.is_empty() {
        let current = boxes.remove(0);
        keep.push(current);

        // Discard any box that heavily overlaps with the current highest-confidence box
        boxes.retain(|b| current.iou(b) < iou_threshold);
    }
    keep
}
