//! List prices, only to weigh the tokens of one model against another's: none is ever shown as money.

struct Price {
    prefix: &'static str,
    input: f64,
    write: f64,
    read: f64,
    output: f64,
}

const fn price(prefix: &'static str, input: f64, write: f64, read: f64, output: f64) -> Price {
    Price { prefix, input, write, read, output }
}

/// USD per million tokens, cache writes at the one-hour price: https://platform.claude.com/docs/en/about-claude/pricing, read 2026-12-28.
const CLAUDE: &[Price] = &[
    price("claude-opus-5-5", 4.0, 8.0, 0.20, 20.0),
    price("claude-opus-5-6", 4.0, 8.0, 0.20, 20.0),
    price("claude-opus", 5.0, 10.0, 0.50, 25.0),
    price("claude-sonnet-5-5", 2.0, 4.0, 0.10, 10.0),
    price("claude-sonnet-5-6", 2.0, 4.0, 0.10, 10.0),
    price("claude-sonnet-5", 2.0, 4.0, 0.20, 10.0),
    price("claude-sonnet", 3.0, 6.0, 0.30, 15.0),
    // Its price above 100,000 prompt tokens cannot be told from 10-minute sums.
    price("claude-haiku-5-5", 0.10, 0.20, 0.01, 0.50),
    price("claude-haiku", 1.0, 2.0, 0.10, 5.0),
    price("claude-fable-5-2", 8.0, 16.0, 0.20, 40.0),
    price("claude-fable-5-1", 10.0, 20.0, 0.25, 50.0),
    price("claude-fable", 10.0, 20.0, 1.0, 50.0),
];

/// Credits per million tokens, a cache write weighing as input: https://learn.chatgpt.com/docs/pricing, read 2026-12-28.
const CODEX: &[Price] = &[
    price("gpt-6.2-astra", 200.0, 200.0, 10.0, 1000.0),
    price("gpt-6.3-astra", 200.0, 200.0, 10.0, 1000.0),
    price("gpt-6-astra", 250.0, 250.0, 25.0, 1250.0),
    price("gpt-6.1-sol", 50.0, 50.0, 2.5, 250.0),
    price("gpt-6.2-sol", 50.0, 50.0, 2.5, 250.0),
    price("gpt-6-sol", 50.0, 50.0, 5.0, 250.0),
    price("gpt-6.1-terra", 25.0, 25.0, 1.25, 125.0),
    price("gpt-6-luna", 2.5, 2.5, 0.25, 12.5),
    price("gpt-5.6-sol", 125.0, 125.0, 12.5, 750.0),
    price("gpt-5.6-terra", 50.0, 50.0, 5.0, 300.0),
    price("gpt-5.6-luna", 5.0, 5.0, 0.5, 30.0),
];

/// The weight of these tokens among those of one engine (`claude` or `codex`); None when the model's price is not known.
pub fn weight(engine: &str, model: &str, input: i64, cache_write: i64, cache_read: i64, output: i64) -> Option<f64> {
    if input == 0 && cache_write == 0 && cache_read == 0 && output == 0 {
        return Some(0.0);
    }
    let table = match engine {
        "claude" => CLAUDE,
        "codex" => CODEX,
        _ => return None,
    };
    let p = table.iter().filter(|p| model.starts_with(p.prefix)).max_by_key(|p| p.prefix.len())?;
    Some(input as f64 * p.input + cache_write as f64 * p.write + cache_read as f64 * p.read + output as f64 * p.output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn each(engine: &str, model: &str) -> [Option<f64>; 4] {
        [weight(engine, model, 1, 0, 0, 0), weight(engine, model, 0, 1, 0, 0), weight(engine, model, 0, 0, 1, 0), weight(engine, model, 0, 0, 0, 1)]
    }

    #[test]
    fn the_longest_prefix_gives_the_price() {
        assert_eq!(each("claude", "claude-opus-5-5"), [Some(4.0), Some(8.0), Some(0.20), Some(20.0)]);
        assert_eq!(each("claude", "claude-opus-4-8"), [Some(5.0), Some(10.0), Some(0.50), Some(25.0)]);
        assert_eq!(each("claude", "claude-sonnet-5"), [Some(2.0), Some(4.0), Some(0.20), Some(10.0)]);
        assert_eq!(each("claude", "claude-haiku-5-5-20261001"), [Some(0.10), Some(0.20), Some(0.01), Some(0.50)]);
        assert_eq!(each("codex", "gpt-6-astra"), [Some(250.0), Some(250.0), Some(25.0), Some(1250.0)]);
    }

    #[test]
    fn a_model_without_a_listed_price_has_no_weight_unless_it_used_nothing() {
        assert_eq!(weight("claude", "claude-nova-1", 1, 0, 0, 0), None);
        assert_eq!(weight("codex", "gpt-7", 0, 0, 0, 1), None);
        assert_eq!(weight("claude", "", 0, 0, 1, 0), None);
        assert_eq!(weight("claude", "<synthetic>", 0, 0, 0, 0), Some(0.0));
    }
}
