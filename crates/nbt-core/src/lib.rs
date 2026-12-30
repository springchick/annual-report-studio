pub mod agent;
pub mod db;
pub mod diff;
pub mod export;
pub mod llm;
pub mod market;
pub mod matrix;
pub mod metrics;
pub mod models;
pub mod pdf;
pub mod rag;

use models::EmbedderStatus;
use pdf::pdfium::resolve_pdfium_path;
use rag::embedder::{resolve_model_dir, DEFAULT_MODEL_ID, EMBEDDING_DIM};

pub fn check_native_status() -> EmbedderStatus {
    let model_dir = resolve_model_dir();
    let pdfium_path = resolve_pdfium_path();

    let (available, model_path, tokenizer_path) = match &model_dir {
        Some(dir) => (
            true,
            Some(dir.join("model_quantized.onnx").to_string_lossy().to_string()),
            Some(dir.join("tokenizer.json").to_string_lossy().to_string()),
        ),
        None => (false, None, None),
    };

    let message = match (available, pdfium_path.is_some()) {
        (true, true) => "离线 ONNX 向量引擎与 PDFium 解析引擎均已就绪".to_string(),
        (false, true) => "PDFium 已就绪；缺少本地 ONNX 模型，将仅使用 FTS5 关键词检索".to_string(),
        (true, false) => "ONNX 已就绪；缺少 pdfium.dll，请运行 scripts/fetch-assets.ps1".to_string(),
        (false, false) => "尚未检测到 pdfium.dll 与本地 ONNX 模型".to_string(),
    };

    EmbedderStatus {
        available,
        model_id: DEFAULT_MODEL_ID.to_string(),
        model_path,
        tokenizer_path,
        pdfium_path: pdfium_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        pdfium_available: pdfium_path.is_some(),
        dim: EMBEDDING_DIM,
        message,
    }
}
