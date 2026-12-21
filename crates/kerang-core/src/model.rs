//! The built-in model.
//!
//! Kerang ships exactly **one** model — `Spark-X2.6-1.7B Q8_0` — and it is not
//! user-selectable. There is deliberately no "model id" parameter anywhere in
//! the request path: everything reads [`builtin`].
//!
//! Values below were measured on the dev machine (M3 Pro, llama.cpp b11429):
//! decode ≈ 47.5 tok/s, prefill ≈ 1 000 tok/s, KV cache q4_0 → 32k ctx.

use std::path::{Path, PathBuf};

/// Quantisation used in the app. Q8_0 was picked over Q4_K_M: 2.9 % larger
/// (1.82 GB vs 1.77 GB) but avoids the empty-answer / length-stop truncations
/// seen on Q4_K_M.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quant {
    Q8_0,
}

impl Quant {
    pub fn label(self) -> &'static str {
        match self {
            Quant::Q8_0 => "Q8_0",
        }
    }
}

/// Static description of the one model the app runs.
#[derive(Debug, Clone)]
pub struct BuiltinModel {
    pub display_name: &'static str,
    pub repo: &'static str,
    pub file_name: &'static str,
    pub download_url: &'static str,
    pub sha256: &'static str,
    pub size_bytes: u64,
    pub quant: Quant,
    /// Context window the server is started with.
    pub context_tokens: u32,
}

/// The built-in model. Fixed by construction — do not add a setter.
pub const fn builtin() -> BuiltinModel {
    BuiltinModel {
        display_name: "Spark-X2.6-1.7B",
        repo: "XHToken/Spark-X2.6-1.7B-GGUF",
        file_name: "Spark-X2.6-1.7B-Q8_0.gguf",
        download_url: "https://huggingface.co/XHToken/Spark-X2.6-1.7B-GGUF/resolve/main/Spark-X2.6-1.7B-Q8_0.gguf",
        sha256: "8d96279c95ae2be111576f3f599880598be0922efee15069b4d7e4dd96ef6ed4",
        size_bytes: 1_820_113_440,
        quant: Quant::Q8_0,
        context_tokens: 32_768,
    }
}

/// Where the app keeps its own copy of the model.
pub fn models_dir(app_support: &Path) -> PathBuf {
    app_support.join("models")
}

impl BuiltinModel {
    /// Full path of the gguf under `app_support` (e.g. `~/Library/Application Support/Kerang`).
    pub fn path(&self, app_support: &Path) -> PathBuf {
        models_dir(app_support).join(self.file_name)
    }

    /// Label shown in UI/inspector, e.g. `Spark-X2.6-1.7B · Q8_0 · built-in`.
    pub fn badge(&self) -> String {
        format!("{} · {} · built-in", self.display_name, self.quant.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_is_fixed_and_sized() {
        let m = builtin();
        assert_eq!(m.quant, Quant::Q8_0);
        assert_eq!(m.context_tokens, 32_768);
        assert_eq!(m.size_bytes, 1_820_113_440);
        assert!(m.badge().ends_with("built-in"));
    }

    #[test]
    fn path_lives_under_app_support_models() {
        let m = builtin();
        let p = m.path(Path::new("/tmp/kerang"));
        assert_eq!(p, Path::new("/tmp/kerang/models/Spark-X2.6-1.7B-Q8_0.gguf"));
    }
}
