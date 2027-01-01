use serde_json::json;

use crate::state::*;

#[derive(Clone, Copy)]
pub struct Usage {
    pub used: u64,
    pub counted: bool,
    pub context: u64,
    pub summarize_at: f64,
}
fn token_count(n: u64) -> String {
    let (unit, suffix, precision) = match n {
        0..1_000 => return n.to_string(),
        1_000..100_000 => (1_000., "k", 1),
        100_000..999_500 => (1_000., "k", 0),
        _ => (1_000_000., "M", 2),
    };
    let digits = format!("{:.*}", precision, n as f64 / unit);
    let compact = if digits.contains('.') { digits.trim_end_matches('0').trim_end_matches('.') } else { &digits };
    format!("{compact}{suffix}")
}

impl Usage {
    pub fn nearly_full(self) -> bool {
        self.counted && self.used >= self.context - self.context / 10
    }

    pub fn fraction(self) -> f64 {
        (self.used as f64 / (self.context as f64 * self.summarize_at)).min(1.)
    }
    pub fn description(self) -> String {
        format!(
            "{}{} of {} tokens",
            if self.counted { "" } else { "About " },
            token_count(self.used),
            token_count(self.context)
        )
    }
    pub fn detail(self) -> String {
        format!(
            "Past {} tokens ({:.0}%), the agent summarizes the older messages to make room. The ring shows the way to that point.",
            token_count((self.context as f64 * self.summarize_at).round() as u64),
            100. * self.summarize_at
        )
    }
}
impl State {
    /// Stop the model and have it summarize the open chat now.
    pub fn compact_now(&mut self) {
        self.modal = None;
        let c = &self.chat;
        if c.compacting || c.id.is_empty() {
            return;
        }
        let (model, talk) = (self.chat_model().to_owned(), c.talk);
        if model.is_empty() {
            self.error = "Start the engine first. The model itself writes the summary.".into();
            return;
        }
        let (path, generation) = (format!("/a/v1/chats/{}/compact", encode(&c.id)), c.generation);
        let mut body = json!({});
        self.ask_of(false, talk, model, &mut body);
        self.chat.compacting = true;
        self.request("agent:request", json!(["POST", path, body, true]), move |s, r| {
            if s.chat.generation == generation {
                s.chat.compacting = false;
            }
            if let Err(error) = r {
                s.error = error;
            }
        });
    }
    pub fn context_usage(&self, salty: bool) -> Option<Usage> {
        let all = &self.conv(salty).turns;
        // the model reads the last summary and what follows it
        let turns = &all[all.iter().rposition(|t| t["role"] == "summary").unwrap_or(0)..];
        let context = self.frame["engine"]["max_context"].as_u64()?;
        let hello = self.data("/a/v1/hello");
        let mut summarize_at = hello["summarize_at"].as_f64()?;
        if let Some(most) = hello["summarize_max"].as_u64() {
            summarize_at = summarize_at.min(most as f64 / context as f64);
        }
        if turns.is_empty() || context == 0 || summarize_at <= 0. || summarize_at > 1. {
            return None;
        }
        let usage = turns.iter().rev().find(|t| t["usage"].is_object()).map(|t| &t["usage"]);
        let count = usage.map_or(0, |u| {
            u["prompt"].as_u64().unwrap_or_default().saturating_add(u["completion"].as_u64().unwrap_or_default())
        });
        let used = if count > 0 {
            count
        } else {
            turns
                .iter()
                .flat_map(|t| [text(&t["content"]), text(&t["reasoning"])])
                .map(|v| v.encode_utf16().count() as u64)
                .sum::<u64>()
                .div_ceil(4)
        };
        Some(Usage { used, context, summarize_at, counted: count > 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_tooltip_preserves_the_exact_ring_fraction() {
        let usage = Usage { used: 6_222, counted: true, context: 1_048_576, summarize_at: 0.85 };
        assert_eq!(usage.description(), "6.2k of 1.05M tokens");
        assert!(!usage.nearly_full());
        assert!(Usage { used: 8184, context: 8192, ..usage }.nearly_full());
        assert!(!Usage { used: 8184, context: 8192, counted: false, ..usage }.nearly_full());
        assert!(usage.detail().starts_with("Past 891k tokens (85%),"));
        assert_eq!(usage.fraction(), 6_222. / (1_048_576. * 0.85));
        assert_eq!(Usage { counted: false, ..usage }.description(), "About 6.2k of 1.05M tokens");
        for (n, expected) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1k"),
            (700_000, "700k"),
            (999_499, "999k"),
            (999_500, "1M"),
            (1_000_000, "1M"),
            (1_500_000, "1.5M"),
        ] {
            assert_eq!(token_count(n), expected);
        }
    }

    #[test]
    fn context_uses_the_last_reported_usage_and_agent_threshold() {
        let mut s = State::default();
        s.frame = json!({"engine":{"max_context":100}});
        s.chat.turns = vec![json!({"content":"abcd","reasoning":"x"})];
        assert!(s.context_usage(false).is_none());
        s.cache.insert("/a/v1/hello".into(), json!({"summarize_at":0.8}));
        let estimate = s.context_usage(false).unwrap();
        assert!(!estimate.counted);
        assert_eq!(estimate.used, 2);
        assert!(s.context_usage(true).is_none());
        s.chat.turns.extend([json!({"usage":{"prompt":36,"completion":4}}), json!({"content":"next"})]);
        assert_eq!(s.context_usage(false).unwrap().fraction(), 0.5);
        s.chat.turns.push(json!({"usage":{"prompt":86,"completion":8}}));
        assert_eq!(s.context_usage(false).unwrap().fraction(), 1.);
        s.chat.turns.push(json!({"role":"summary","content":"abcdefgh"}));
        assert_eq!(s.context_usage(false).unwrap().used, 2, "what the engine counted before a summary no longer holds");
        s.cache.insert("/a/v1/hello".into(), json!({"summarize_at":0.85,"summarize_max":800_000}));
        s.frame = json!({"engine":{"max_context":1_048_576}});
        assert!(s.context_usage(false).unwrap().detail().starts_with("Past 800k tokens (76%),"));
    }
}
