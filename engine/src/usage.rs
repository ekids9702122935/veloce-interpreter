//! Local usage metering. Providers call `record` when they send audio or text; the engine drains the totals
//! every few seconds and forwards them to the app as deltas (the app keeps the running totals).
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

static USAGE: OnceLock<Mutex<HashMap<(String, String), f64>>> = OnceLock::new();

fn store() -> &'static Mutex<HashMap<(String, String), f64>> {
    USAGE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// kind: "audio_sec" | "llm_in_chars" | "llm_out_chars" | "tts_chars"
pub fn record(provider: &str, kind: &str, amount: f64) {
    if amount <= 0.0 || provider.is_empty() {
        return;
    }
    if let Ok(mut m) = store().lock() {
        *m.entry((provider.to_string(), kind.to_string())).or_insert(0.0) += amount;
    }
}

/// 16 kHz mono 16-bit PCM bytes -> seconds.
pub fn pcm16k_seconds(bytes: usize) -> f64 {
    bytes as f64 / 32_000.0
}

pub fn take() -> Vec<(String, String, f64)> {
    match store().lock() {
        Ok(mut m) => m.drain().map(|((p, k), v)| (p, k, v)).collect(),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_record_and_take_accumulates() {
        record("usage_test_prov", "audio_sec", 1.5);
        record("usage_test_prov", "audio_sec", 2.0);
        record("usage_test_prov", "tts_chars", 0.0);
        let items = take();
        let sum: f64 = items
            .iter()
            .filter(|(p, k, _)| p == "usage_test_prov" && k == "audio_sec")
            .map(|(_, _, v)| *v)
            .sum();
        assert!((sum - 3.5).abs() < 1e-9);
        assert!(!items.iter().any(|(p, k, _)| p == "usage_test_prov" && k == "tts_chars"));
    }
}
