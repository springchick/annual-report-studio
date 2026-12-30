use anyhow::{anyhow, Result};
use ndarray::Array2;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tokenizers::Tokenizer;

pub const DEFAULT_MODEL_ID: &str = "multilingual-e5-small-int8";
pub const EMBEDDING_DIM: usize = 384;
const MAX_SEQ_LEN: usize = 256;
const PASSAGE_BATCH_SIZE: usize = 32;

fn optimal_cpu_threads() -> usize {
    let avail = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(6);
    avail.saturating_sub(2).clamp(4, 12)
}

pub fn resolve_model_dir() -> Option<PathBuf> {
    if let Ok(env_dir) = std::env::var("NBT_MODEL_DIR") {
        let p = PathBuf::from(env_dir);
        if p.join("model_quantized.onnx").exists() && p.join("tokenizer.json").exists() {
            return Some(p);
        }
    }

    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("models").join("multilingual-e5-small"));
            candidates.push(dir.join("resources").join("models").join("multilingual-e5-small"));
            if let Some(parent) = dir.parent() {
                candidates.push(
                    parent
                        .join("resources")
                        .join("models")
                        .join("multilingual-e5-small"),
                );
                if let Some(grand) = parent.parent() {
                    candidates.push(
                        grand
                            .join("src-tauri")
                            .join("resources")
                            .join("models")
                            .join("multilingual-e5-small"),
                    );
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(
            cwd.join("src-tauri")
                .join("resources")
                .join("models")
                .join("multilingual-e5-small"),
        );
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("src-tauri")
            .join("resources")
            .join("models")
            .join("multilingual-e5-small"),
    );

    candidates
        .into_iter()
        .find(|p| p.join("model_quantized.onnx").exists() && p.join("tokenizer.json").exists())
}

pub struct LocalEmbedder {
    session: Mutex<Session>,
    tokenizer: Tokenizer,
    input_names: Vec<String>,
    pub model_dir: PathBuf,
    pub execution_provider: String,
}

impl LocalEmbedder {
    pub fn load_default() -> Result<Self> {
        let dir = resolve_model_dir().ok_or_else(|| {
            anyhow!("未找到本地 ONNX 模型 (multilingual-e5-small)，请先运行 scripts/fetch-assets.ps1")
        })?;
        Self::load_from_dir(&dir)
    }

    fn build_cpu_session(env: &ort::environment::Environment, model_path: &Path, threads: usize) -> Result<Session> {
        Session::builder(env)
            .map_err(|e| anyhow!("create ort session builder: {}", e))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| anyhow!("set ort opt level: {}", e))?
            .with_intra_threads(threads)
            .map_err(|e| anyhow!("set ort intra threads: {}", e))?
            .commit_from_file(model_path)
            .map_err(|e| anyhow!("load onnx model {}: {}", model_path.display(), e))
    }

    #[cfg(target_os = "windows")]
    fn try_build_directml_session(
        env: &ort::environment::Environment,
        model_path: &Path,
        threads: usize,
    ) -> Result<Session> {
        use ort::ep::directml::PerformancePreference;
        Session::builder(env)
            .map_err(|e| anyhow!("create ort dml builder: {}", e))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| anyhow!("set ort opt level: {}", e))?
            .with_parallel_execution(false)
            .map_err(|e| anyhow!("set ort parallel exec: {}", e))?
            .with_memory_pattern(false)
            .map_err(|e| anyhow!("set ort memory pattern: {}", e))?
            .with_intra_threads(threads)
            .map_err(|e| anyhow!("set ort intra threads: {}", e))?
            .with_execution_providers([
                ort::ep::DirectML::default()
                    .with_performance_preference(PerformancePreference::HighPerformance)
                    .build(),
                ort::ep::CPU::default().build(),
            ])
            .map_err(|e| anyhow!("register DirectML EP: {}", e))?
            .commit_from_file(model_path)
            .map_err(|e| anyhow!("load onnx DirectML model {}: {}", model_path.display(), e))
    }

    pub fn load_from_dir(dir: &Path) -> Result<Self> {
        let model_path = dir.join("model_quantized.onnx");
        let tokenizer_path = dir.join("tokenizer.json");
        if !model_path.exists() {
            return Err(anyhow!("缺少模型文件: {}", model_path.display()));
        }
        if !tokenizer_path.exists() {
            return Err(anyhow!("缺少分词器文件: {}", tokenizer_path.display()));
        }

        let mut tokenizer = Tokenizer::from_file(&tokenizer_path)
            .map_err(|e| anyhow!("加载 tokenizer.json 失败: {}", e))?;
        let _ = tokenizer.with_truncation(Some(tokenizers::TruncationParams {
            max_length: MAX_SEQ_LEN,
            ..Default::default()
        }));

        let env = ort::init()
            .with_name("nianbaotong")
            .build()
            .map_err(|e| anyhow!("create ort environment failed: {}", e))?;

        let threads = optimal_cpu_threads();

        #[cfg(target_os = "windows")]
        {
            let disable_dml = std::env::var("NBT_DISABLE_DIRECTML")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            if !disable_dml {
                if let Ok(dml_session) = Self::try_build_directml_session(&env, &model_path, threads) {
                    let input_names = dml_session
                        .inputs()
                        .iter()
                        .map(|inp| inp.name().to_string())
                        .collect::<Vec<_>>();
                    let candidate = Self {
                        session: Mutex::new(dml_session),
                        tokenizer: tokenizer.clone(),
                        input_names,
                        model_dir: dir.to_path_buf(),
                        execution_provider: format!("DirectML GPU + CPU({}线程回退)", threads),
                    };
                    if candidate.embed_query("warmup").is_ok() {
                        tracing::info!("ONNX Embedder loaded with DirectML GPU acceleration");
                        return Ok(candidate);
                    }
                    tracing::warn!("DirectML warmup failed on quantized model, falling back to multi-core CPU");
                }
            }
        }

        let session = Self::build_cpu_session(&env, &model_path, threads)?;
        let input_names = session
            .inputs()
            .iter()
            .map(|inp| inp.name().to_string())
            .collect::<Vec<_>>();

        Ok(Self {
            session: Mutex::new(session),
            tokenizer,
            input_names,
            model_dir: dir.to_path_buf(),
            execution_provider: format!("CPU ({} 线程 · 长度分桶)", threads),
        })
    }

    pub fn embed_query(&self, text: &str) -> Result<Vec<f32>> {
        let prefixed = format!("query: {}", text.trim());
        let mut batch = self.embed_raw_batch(&[prefixed])?;
        batch
            .pop()
            .ok_or_else(|| anyhow!("ONNX embedding returned empty batch"))
    }

    pub fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        self.embed_passages_with_progress(texts, |_, _| {})
    }

    /// Length-bucketed batch embedding: sorts passages by length so short chunks don't pay
    /// 256-token padding cost alongside long chunks, then restores original index ordering.
    pub fn embed_passages_with_progress<F>(
        &self,
        texts: &[String],
        mut on_progress: F,
    ) -> Result<Vec<Vec<f32>>>
    where
        F: FnMut(usize, usize),
    {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let total = texts.len();
        let mut order: Vec<(usize, usize)> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| (i, t.chars().count()))
            .collect();
        order.sort_unstable_by_key(|&(_, len)| len);

        let mut results: Vec<Vec<f32>> = vec![Vec::new(); total];
        let mut completed = 0usize;

        for bucket in order.chunks(PASSAGE_BATCH_SIZE) {
            let prefixed: Vec<String> = bucket
                .iter()
                .map(|&(orig_idx, _)| format!("passage: {}", texts[orig_idx].trim()))
                .collect();
            let vecs = self.embed_raw_batch(&prefixed)?;
            for (&(orig_idx, _), vec) in bucket.iter().zip(vecs.into_iter()) {
                results[orig_idx] = vec;
            }
            completed += bucket.len();
            on_progress(completed, total);
        }
        Ok(results)
    }

    fn embed_raw_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let batch_size = texts.len();
        let encodings = self
            .tokenizer
            .encode_batch(texts.to_vec(), true)
            .map_err(|e| anyhow!("tokenizer encode_batch failed: {}", e))?;

        let seq_len = encodings
            .iter()
            .map(|e| e.len().min(MAX_SEQ_LEN))
            .max()
            .unwrap_or(1)
            .max(1);

        let mut input_ids = Array2::<i64>::zeros((batch_size, seq_len));
        let mut attention_mask = Array2::<i64>::zeros((batch_size, seq_len));
        let mut token_type_ids = Array2::<i64>::zeros((batch_size, seq_len));

        for (b, enc) in encodings.iter().enumerate() {
            let ids = enc.get_ids();
            let mask = enc.get_attention_mask();
            let types = enc.get_type_ids();
            let take = ids.len().min(seq_len);
            for t in 0..take {
                input_ids[[b, t]] = ids[t] as i64;
                attention_mask[[b, t]] = mask[t] as i64;
                token_type_ids[[b, t]] = types.get(t).copied().unwrap_or(0) as i64;
            }
        }

        let ids_tensor = Tensor::from_array(input_ids).map_err(|e| anyhow!("{}", e))?;
        let mask_tensor = Tensor::from_array(attention_mask.clone()).map_err(|e| anyhow!("{}", e))?;
        let needs_token_type = self.input_names.iter().any(|n| n == "token_type_ids");

        let mut session = self
            .session
            .lock()
            .map_err(|_| anyhow!("ONNX session lock poisoned"))?;

        let outputs = if needs_token_type {
            let type_tensor = Tensor::from_array(token_type_ids).map_err(|e| anyhow!("{}", e))?;
            session.run(ort::inputs![
                "input_ids" => ids_tensor,
                "attention_mask" => mask_tensor,
                "token_type_ids" => type_tensor,
            ]).map_err(|e| anyhow!("{}", e))?
        } else {
            session.run(ort::inputs![
                "input_ids" => ids_tensor,
                "attention_mask" => mask_tensor,
            ]).map_err(|e| anyhow!("{}", e))?
        };

        let first = outputs
            .get("last_hidden_state")
            .unwrap_or_else(|| &outputs[0]);
        let (shape, data) = first.try_extract_tensor::<f32>().map_err(|e| anyhow!("{}", e))?;
        if shape.len() != 3 {
            return Err(anyhow!("unexpected embedding output shape: {:?}", shape));
        }
        let s_len = shape[1] as usize;
        let hidden = shape[2] as usize;

        let mut result = Vec::with_capacity(batch_size);
        for b in 0..batch_size {
            let mut pooled = vec![0.0f32; hidden];
            let mut count = 0.0f32;
            for t in 0..s_len.min(seq_len) {
                if attention_mask[[b, t]] == 0 {
                    continue;
                }
                count += 1.0;
                let base = (b * s_len + t) * hidden;
                for h in 0..hidden {
                    pooled[h] += data[base + h];
                }
            }
            if count > 0.0 {
                for v in &mut pooled {
                    *v /= count;
                }
            }
            l2_normalize(&mut pooled);
            result.push(pooled);
        }
        Ok(result)
    }
}

pub fn l2_normalize(vec: &mut [f32]) {
    let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-12 {
        for v in vec.iter_mut() {
            *v /= norm;
        }
    }
}

pub fn dot_product(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

pub fn encode_vec_f32(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for &v in vec {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
}

pub fn decode_vec_f32(bytes: &[u8]) -> Vec<f32> {
    let n = bytes.len() / 4;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let mut arr = [0u8; 4];
        arr.copy_from_slice(&bytes[i * 4..(i + 1) * 4]);
        out.push(f32::from_le_bytes(arr));
    }
    out
}
