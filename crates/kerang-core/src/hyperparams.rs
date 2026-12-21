//! Sampling + thinking settings exposed in the inspector ("Hyperparameters").
//!
//! Field names match the `aria-label`s in `ui/index.html` so the webview and the
//! core serialise to the same JSON keys without a translation table:
//! `temperature`, `top_p`, `top_k`, `min_p`, `repeat_penalty`, `max_tokens`,
//! `thinking`, `reasoning_budget`.

use serde::{Deserialize, Serialize};

/// How much reasoning the model is allowed to spend before answering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    Off,
    Low,
    High,
}

impl Thinking {
    /// `chat_template_kwargs` value understood by Spark's jinja template.
    pub fn as_template_kwarg(self) -> serde_json::Value {
        match self {
            Thinking::Off => serde_json::json!({ "enable_thinking": false }),
            Thinking::Low => serde_json::json!({ "reasoning_effort": "low" }),
            Thinking::High => serde_json::json!({ "reasoning_effort": "high" }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HyperParameters {
    pub temperature: f32,
    pub top_p: f32,
    /// `None` = disabled ("off" in the UI).
    pub top_k: Option<u32>,
    pub min_p: f32,
    pub repeat_penalty: f32,
    pub max_tokens: u32,
    pub thinking: Thinking,
    pub reasoning_budget: u32,
}

impl Default for HyperParameters {
    fn default() -> Self {
        Self {
            temperature: 1.0,
            top_p: 0.95,
            top_k: None,
            min_p: 0.05,
            repeat_penalty: 1.0,
            max_tokens: 2048,
            thinking: Thinking::Low,
            reasoning_budget: 512,
        }
    }
}

impl HyperParameters {
    /// Clamp every field into a sane range so a typo in the inspector can never
    /// poison a request. Returns a normalised copy.
    pub fn clamped(mut self) -> Self {
        self.temperature = self.temperature.clamp(0.0, 2.0);
        self.top_p = self.top_p.clamp(0.0, 1.0);
        self.min_p = self.min_p.clamp(0.0, 1.0);
        self.repeat_penalty = self.repeat_penalty.clamp(0.5, 2.0);
        self.max_tokens = self.max_tokens.clamp(64, 16_384);
        self.reasoning_budget = self.reasoning_budget.min(8_192);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_mockup() {
        let d = HyperParameters::default();
        assert_eq!(d.temperature, 1.0);
        assert_eq!(d.top_p, 0.95);
        assert_eq!(d.top_k, None);
        assert_eq!(d.min_p, 0.05);
        assert_eq!(d.repeat_penalty, 1.0);
        assert_eq!(d.max_tokens, 2048);
        assert_eq!(d.thinking, Thinking::Low);
        assert_eq!(d.reasoning_budget, 512);
    }

    #[test]
    fn json_keys_match_the_ui_labels() {
        let v = serde_json::to_value(HyperParameters::default()).unwrap();
        for key in [
            "temperature",
            "top_p",
            "top_k",
            "min_p",
            "repeat_penalty",
            "max_tokens",
            "thinking",
            "reasoning_budget",
        ] {
            assert!(v.get(key).is_some(), "missing {key}");
        }
        assert_eq!(v["thinking"], "low");
        assert!(v["top_k"].is_null());
    }

    #[test]
    fn clamping_bounds() {
        let h = HyperParameters {
            temperature: 99.0,
            top_k: Some(10),
            max_tokens: 5,
            ..HyperParameters::default()
        }
        .clamped();
        assert_eq!(h.temperature, 2.0);
        assert_eq!(h.max_tokens, 64);
    }
}
