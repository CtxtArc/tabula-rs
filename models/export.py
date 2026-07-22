from huggingface_hub import hf_hub_download
from ultralytics import YOLO
import os
import shutil

print("1. Downloading PyTorch weights...")
weights_path = hf_hub_download(
    repo_id="foduucom/table-detection-and-extraction", 
    filename="best.pt"
)

print("2. Loading model...")
model = YOLO(weights_path)

print("3. Exporting to ONNX (this may take a minute)...")
# model.export returns the exact path to the generated .onnx file
generated_onnx_path = model.export(format="onnx", imgsz=640)

print("4. Moving to models directory...")
os.makedirs("models", exist_ok=True)
shutil.move(generated_onnx_path, "models/table_detector.onnx")

print("✅ Success! Your model is ready for Rust.")
