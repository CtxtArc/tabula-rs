use anyhow::{anyhow, Context, Result};
use image::{imageops::FilterType, DynamicImage, GenericImageView};
use ndarray::Array4;
use ort::{session::builder::GraphOptimizationLevel, session::Session, value::Value};

use crate::geometry::{non_maximum_suppression, BoundingBox};

pub struct TableDetector {
    session: Session,
    input_size: u32,
    confidence_threshold: f32,
    iou_threshold: f32,
}

impl TableDetector {
    pub fn new(model_path: &str, input_size: u32) -> Result<Self> {
        // `ort`'s pre-release error type doesn't implement std::error::Error in a way
        // anyhow can convert via `?` directly, so we map it to a string ourselves
        // instead of unwrap()-panicking on a bad/missing model file.
        let session = Session::builder()
            .map_err(|e| anyhow!("Failed to create ONNX session builder: {e}"))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| anyhow!("Failed to set ONNX optimization level: {e}"))?
            .commit_from_file(model_path)
            .with_context(|| format!("Failed to load ONNX model at '{}'", model_path))?;

        Ok(Self {
            session,
            input_size,
            confidence_threshold: 0.5,
            iou_threshold: 0.45,
        })
    }

    /// Overrides the default detection confidence threshold (0.5).
    pub fn with_confidence_threshold(mut self, threshold: f32) -> Self {
        self.confidence_threshold = threshold;
        self
    }

    /// Overrides the default NMS IoU threshold (0.45).
    pub fn with_iou_threshold(mut self, threshold: f32) -> Self {
        self.iou_threshold = threshold;
        self
    }

    pub fn detect(&mut self, img: &DynamicImage) -> Result<Vec<BoundingBox>> {
        let (orig_w, orig_h) = img.dimensions();

        // 1. Preprocess: Resize and build tensor.
        //
        // NOTE: this does a direct (non-letterboxed) resize to a square input.
        // If the source YOLO model was trained/exported expecting letterboxed
        // (aspect-preserving, padded) input, this will slightly distort boxes on
        // non-square pages. Scaling back with independent scale_x/scale_y (below)
        // compensates for the stretch itself, but any accuracy loss from the model
        // seeing a distorted image at inference time is not something this step
        // can undo. Worth validating against your specific exported model.
        let resized = img.resize_exact(self.input_size, self.input_size, FilterType::Triangle);
        let mut input_tensor =
            Array4::<f32>::zeros((1, 3, self.input_size as usize, self.input_size as usize));

        for (x, y, pixel) in resized.pixels() {
            input_tensor[[0, 0, y as usize, x as usize]] = pixel[0] as f32 / 255.0;
            input_tensor[[0, 1, y as usize, x as usize]] = pixel[1] as f32 / 255.0;
            input_tensor[[0, 2, y as usize, x as usize]] = pixel[2] as f32 / 255.0;
        }

        // 2. Run Inference
        let input_value = Value::from_array(input_tensor)
            .map_err(|e| anyhow!("Failed to build input tensor: {e}"))?;

        let inputs = ort::inputs![&input_value];
        let outputs = self
            .session
            .run(inputs)
            .map_err(|e| anyhow!("ONNX inference failed: {e}"))?;

        // 3. Postprocess
        // Extract the tuple of (Shape, Flat Data Slice)
        let (shape, data) = outputs["output0"]
            .try_extract_tensor::<f32>()
            .map_err(|e| anyhow!("Failed to read model output tensor: {e}"))?;

        let mut raw_boxes = Vec::new();
        let scale_x = orig_w as f32 / self.input_size as f32;
        let scale_y = orig_h as f32 / self.input_size as f32;

        // Shape is [batch, channels, num_anchors] (e.g., [1, 5, 8400])
        let num_anchors = shape[2] as usize;

        for i in 0..num_anchors {
            // Read from the 1D flat slice: index = channel * num_anchors + i
            let cx = data[i];
            let cy = data[num_anchors + i];
            let w = data[2 * num_anchors + i];
            let h = data[3 * num_anchors + i];
            let confidence = data[4 * num_anchors + i];

            if confidence > self.confidence_threshold {
                let x1 = (cx - w / 2.0) * scale_x;
                let y1 = (cy - h / 2.0) * scale_y;
                let x2 = (cx + w / 2.0) * scale_x;
                let y2 = (cy + h / 2.0) * scale_y;

                raw_boxes.push(BoundingBox {
                    x1,
                    y1,
                    x2,
                    y2,
                    confidence,
                    class_id: 0,
                });
            }
        }

        let filtered_boxes = non_maximum_suppression(raw_boxes, self.iou_threshold);
        Ok(filtered_boxes)
    }
}
