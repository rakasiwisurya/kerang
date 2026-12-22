//! Command-line for the bundled `llama-server` running the built-in model.
//!
//! ```text
//! llama-server -m <Q8_0.gguf> -ngl 999 -fa on -c 32768 -ctk q4_0 -ctv q4_0
//!              -np 1 -b 2048 -ub 512 --jinja --reasoning-budget 512
//!              --host 127.0.0.1 --port <port> --no-webui --alias spark
//! ```
//!
//! `-ctk/-ctv q4_0` is not optional: F16 KV at 32k costs ~1.75 GiB, q4_0 ~0.5
//! GiB, and q4_0 has been the stable config in the benchmarks.

use std::path::Path;

use crate::model::BuiltinModel;

/// Knobs the app decides; everything else is a constant (see [`ServerArgs`]).
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Path to the `llama-server` binary (bundled or `$PATH`).
    pub binary: String,
    /// Path to the Q8_0 gguf.
    pub model_path: std::path::PathBuf,
    pub port: u16,
    /// Reasoning budget injected as `--reasoning-budget` (0 = off).
    pub reasoning_budget: u32,
}

impl ServerConfig {
    pub fn new(binary: impl Into<String>, model_path: impl Into<std::path::PathBuf>, port: u16) -> Self {
        Self {
            binary: binary.into(),
            model_path: model_path.into(),
            port,
            reasoning_budget: 512,
        }
    }

    /// Base URL the driver talks to, e.g. `http://127.0.0.1:53127`.
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

#[derive(Debug, Clone)]
pub struct ServerArgs {
    pub program: String,
    pub args: Vec<String>,
}

impl ServerArgs {
    /// Argument vector for [`ServerConfig`] running the fixed built-in model.
    pub fn build(cfg: &ServerConfig, model: &BuiltinModel) -> Self {
        let mut args = vec![
            "-m".into(),
            cfg.model_path.display().to_string(),
            "-fa".into(),
            "on".into(),
            "-c".into(),
            model.context_tokens.to_string(),
            "-ctk".into(),
            "q4_0".into(),
            "-ctv".into(),
            "q4_0".into(),
            "-np".into(),
            "1".into(),
            "-b".into(),
            "2048".into(),
            "-ub".into(),
            "512".into(),
            "--jinja".into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--port".into(),
            cfg.port.to_string(),
            "--no-webui".into(),
            "--alias".into(),
            "spark".into(),
        ];
        // Apple silicon: put every layer on the GPU. Windows machines vary (a
        // 2 GB card cannot hold it all), so llama.cpp fits the layers itself.
        if !cfg!(windows) {
            args.push("-ngl".into());
            args.push("999".into());
        }
        if cfg.reasoning_budget > 0 {
            args.push("--reasoning-budget".into());
            args.push(cfg.reasoning_budget.to_string());
        }
        Self {
            program: cfg.binary.clone(),
            args,
        }
    }

    /// Convenience for error messages: the command line as a string.
    pub fn display(&self) -> String {
        format!("{} {}", self.program, self.args.join(" "))
    }
}

/// `true` when `path` looks like a usable gguf for the built-in model (size
/// checked exactly so a partial download is never started by mistake).
pub fn model_file_ok(path: &Path, model: &BuiltinModel) -> bool {
    match std::fs::metadata(path) {
        Ok(m) => m.len() == model.size_bytes,
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model;

    fn cfg() -> ServerConfig {
        ServerConfig::new("/bin/llama-server", "/tmp/m.gguf", 53127)
    }

    #[test]
    fn args_carry_the_measured_flags() {
        let a = ServerArgs::build(&cfg(), &model::builtin());
        let s = a.args.join(" ");
        for needle in [
            "-m /tmp/m.gguf",
            "-fa on",
            "-c 32768",
            "-ctk q4_0",
            "-ctv q4_0",
            "-np 1",
            "--jinja",
            "--host 127.0.0.1",
            "--port 53127",
            "--no-webui",
            "--alias spark",
            "--reasoning-budget 512",
        ] {
            assert!(s.contains(needle), "missing {needle} in {s}");
        }
    }

    #[test]
    fn gpu_layers_forced_only_off_windows() {
        let a = ServerArgs::build(&cfg(), &model::builtin());
        assert_eq!(a.args.iter().any(|x| x == "-ngl"), !cfg!(windows));
    }

    #[test]
    fn zero_budget_omits_the_flag() {
        let mut c = cfg();
        c.reasoning_budget = 0;
        let a = ServerArgs::build(&c, &model::builtin());
        assert!(!a.args.iter().any(|x| x == "--reasoning-budget"));
    }

    #[test]
    fn base_url_shape() {
        assert_eq!(cfg().base_url(), "http://127.0.0.1:53127");
    }

    #[test]
    fn missing_model_is_not_ok() {
        assert!(!model_file_ok(Path::new("/tmp/definitely-not-here.gguf"), &model::builtin()));
    }
}
