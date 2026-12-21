//! Guardrails for a 1.7 B model — ported 1:1 from `spark_agent.py` (Limits).
//!
//! | guardrail        | rule                                                       |
//! |------------------|------------------------------------------------------------|
//! | turn limit       | soft reminder at `soft_warn_at`, hard stop at `max_turns`   |
//! | anti-duplicate   | identical (name, normalised args) is never run twice        |
//! | anti-loop        | `max_no_progress` turns without a new tool → stop           |
//! | error streak     | `max_consecutive_errors` failed tools → stop                |
//! | truncation retry | output cut by `max_tokens` may be retried N times           |
//! | context          | warn at `ctx_soft`, force-finish at `ctx_hard` of n_ctx     |

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Limits {
    pub max_turns: u32,
    pub soft_warn_at: f32,
    pub max_identical_calls: u32,
    pub max_no_progress: u32,
    pub max_consecutive_errors: u32,
    pub max_truncation_retries: u32,
    pub ctx_soft: f32,
    pub ctx_hard: f32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_turns: 15,
            soft_warn_at: 0.7,
            max_identical_calls: 1,
            max_no_progress: 3,
            max_consecutive_errors: 4,
            max_truncation_retries: 2,
            ctx_soft: 0.80,
            ctx_hard: 0.95,
        }
    }
}

impl Limits {
    pub fn soft_turn(&self) -> u32 {
        (self.max_turns as f32 * self.soft_warn_at).max(1.0) as u32
    }
}

/// What the driver should do before executing a proposed tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnVerdict {
    /// Run the call.
    Proceed,
    /// Blocked by a guardrail; the returned text is fed back to the model as the
    /// tool result so it can recover.
    Blocked(String),
    /// Stop the loop now with this user-facing reason.
    Finish(String),
}

/// Mutable state the guardrails track across a single user request.
#[derive(Debug, Clone, Default)]
pub struct Guardrails {
    pub limits: Limits,
    pub turns: u32,
    pub no_progress: u32,
    pub consecutive_errors: u32,
    pub truncation_retries: u32,
    seen_calls: Vec<String>,
}

/// Normalised signature for a tool call — key order in the JSON arguments is
/// ignored so `{"a":1,"b":2}` and `{"b":2,"a":1}` count as the same call.
pub fn call_signature(name: &str, arguments: &str) -> String {
    let norm = serde_json::from_str::<serde_json::Value>(arguments)
        .map(|v| serde_json::to_string(&v).unwrap_or_else(|_| v.to_string()))
        .unwrap_or_else(|_| arguments.trim().to_string());
    format!("{name}|{norm}")
}

impl Guardrails {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    /// Call once at the top of every model turn.
    pub fn begin_turn(&mut self) -> TurnVerdict {
        self.turns += 1;
        if self.turns > self.limits.max_turns {
            return TurnVerdict::Finish(format!(
                "turn limit reached ({}); stopping",
                self.limits.max_turns
            ));
        }
        if self.no_progress >= self.limits.max_no_progress {
            return TurnVerdict::Finish(format!(
                "no progress for {} turns; stopping",
                self.limits.max_no_progress
            ));
        }
        if self.consecutive_errors >= self.limits.max_consecutive_errors {
            return TurnVerdict::Finish(format!(
                "{} consecutive tool errors; stopping",
                self.limits.max_consecutive_errors
            ));
        }
        TurnVerdict::Proceed
    }

    /// Check one proposed tool call before it is executed.
    pub fn check_call(&mut self, name: &str, arguments: &str) -> TurnVerdict {
        let sig = call_signature(name, arguments);
        let dupes = self.seen_calls.iter().filter(|s| **s == sig).count();
        if dupes >= self.limits.max_identical_calls as usize {
            return TurnVerdict::Blocked(format!(
                "duplicate call blocked: {name} was already run with these arguments; \
                 use the previous result or try something different"
            ));
        }
        self.seen_calls.push(sig);
        self.no_progress += 1;
        TurnVerdict::Proceed
    }

    /// Record the outcome of an executed tool.
    pub fn record_result(&mut self, ok: bool, made_progress: bool) {
        if ok {
            self.consecutive_errors = 0;
        } else {
            self.consecutive_errors += 1;
        }
        if made_progress {
            self.no_progress = 0;
        }
    }

    /// Record that the model finished a turn with text (progress by definition).
    pub fn record_assistant_text(&mut self) {
        self.no_progress = 0;
    }

    /// `used` vs. the model's context window; `Err` means force-finish.
    pub fn check_context(&self, used_tokens: u32, context_tokens: u32) -> TurnVerdict {
        let frac = used_tokens as f32 / context_tokens.max(1) as f32;
        if frac >= self.limits.ctx_hard {
            TurnVerdict::Finish("context window nearly full; compacting required".into())
        } else {
            TurnVerdict::Proceed
        }
    }

    pub fn should_warn_context(&self, used_tokens: u32, context_tokens: u32) -> bool {
        used_tokens as f32 / context_tokens.max(1) as f32 >= self.limits.ctx_soft
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_call_is_blocked() {
        let mut g = Guardrails::default();
        assert_eq!(g.check_call("run_terminal", r#"{"command":"ls"}"#), TurnVerdict::Proceed);
        // same call, keys reordered → still a duplicate
        let v = g.check_call("run_terminal", r#"{ "command" : "ls" }"#);
        assert!(matches!(v, TurnVerdict::Blocked(_)));
    }

    #[test]
    fn turn_limit_finishes() {
        let mut g = Guardrails::new(Limits {
            max_turns: 2,
            ..Limits::default()
        });
        assert_eq!(g.begin_turn(), TurnVerdict::Proceed);
        assert_eq!(g.begin_turn(), TurnVerdict::Proceed);
        assert!(matches!(g.begin_turn(), TurnVerdict::Finish(_)));
    }

    #[test]
    fn consecutive_errors_finish() {
        let mut g = Guardrails::new(Limits {
            max_consecutive_errors: 2,
            max_no_progress: 99,
            ..Limits::default()
        });
        g.record_result(false, false);
        g.record_result(false, false);
        assert!(matches!(g.begin_turn(), TurnVerdict::Finish(_)));
    }

    #[test]
    fn context_hard_limit() {
        let g = Guardrails::default();
        assert_eq!(g.check_context(10_000, 32_768), TurnVerdict::Proceed);
        assert!(matches!(g.check_context(32_000, 32_768), TurnVerdict::Finish(_)));
        assert!(g.should_warn_context(27_000, 32_768));
    }
}
