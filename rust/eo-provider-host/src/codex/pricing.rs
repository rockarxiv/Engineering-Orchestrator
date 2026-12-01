//! `providers/codexPricing.ts`: what a Codex turn cost, from the prices EO ships (EO-374).

use serde_json::Value;

/// A model's price, in cents per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub input: f64,
    pub cached_input: f64,
    pub output: f64,
}

/// `CODEX_MODEL_PRICES`, in its order.
pub const PRICES: &[(&str, Price)] = &[
    (
        "gpt-6.2-sol",
        Price {
            input: 200.0,
            cached_input: 10.0,
            output: 1_000.0,
        },
    ),
    (
        "gpt-6.2-astra",
        Price {
            input: 800.0,
            cached_input: 40.0,
            output: 4_000.0,
        },
    ),
    (
        "gpt-6.1-sol",
        Price {
            input: 200.0,
            cached_input: 10.0,
            output: 1_000.0,
        },
    ),
    (
        "gpt-6-astra",
        Price {
            input: 1_000.0,
            cached_input: 100.0,
            output: 5_000.0,
        },
    ),
    (
        "gpt-6.1-terra",
        Price {
            input: 100.0,
            cached_input: 5.0,
            output: 500.0,
        },
    ),
    (
        "gpt-6-sol",
        Price {
            input: 200.0,
            cached_input: 20.0,
            output: 1_000.0,
        },
    ),
    (
        "gpt-6-luna",
        Price {
            input: 10.0,
            cached_input: 1.0,
            output: 50.0,
        },
    ),
    (
        "gpt-5.6-sol",
        Price {
            input: 400.0,
            cached_input: 40.0,
            output: 2_000.0,
        },
    ),
    (
        "gpt-5.6-terra",
        Price {
            input: 200.0,
            cached_input: 20.0,
            output: 1_200.0,
        },
    ),
    (
        "gpt-5.6-luna",
        Price {
            input: 20.0,
            cached_input: 2.0,
            output: 120.0,
        },
    ),
    (
        "gpt-5.5",
        Price {
            input: 500.0,
            cached_input: 50.0,
            output: 3_000.0,
        },
    ),
];

/// `codexModelPrice`.
pub fn model_price(model: &str) -> Option<Price> {
    PRICES.iter().find(|(m, _)| *m == model).map(|(_, p)| *p)
}

fn field(usage: &Value, key: &str) -> f64 {
    usage.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// `codexTurnCostMicrocents`, from a `Usage` (`input_tokens`, `cached_input_tokens`, `output_tokens`).
pub fn turn_cost_microcents(usage: &Value, price: Price) -> f64 {
    let input = field(usage, "input_tokens");
    let cached = field(usage, "cached_input_tokens")
        .max(0.0)
        .min(input.max(0.0));
    let uncached = input.max(0.0) - cached;
    let output = field(usage, "output_tokens").max(0.0);
    uncached * price.input + cached * price.cached_input + output * price.output
}

/// `codexTurnCostCents`: `Math.round`, which rounds a half up.
pub fn turn_cost_cents(usage: &Value, price: Price) -> f64 {
    (turn_cost_microcents(usage, price) / 1_000_000.0 + 0.5).floor()
}

/// `smallestCodexModel`: the cheapest priced model of those listed, the first on a tie.
pub fn smallest_model(models: &[Value]) -> Option<String> {
    let mut best: Option<(String, f64)> = None;
    for model in models {
        let Some(value) = model.get("value").and_then(Value::as_str) else {
            continue;
        };
        let Some(price) = model_price(value) else {
            continue;
        };
        let cost = price.input + price.output;
        if best.as_ref().is_none_or(|(_, b)| cost < *b) {
            best = Some((value.to_string(), cost));
        }
    }
    best.map(|(value, _)| value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn costs_as_the_typescript_does() {
        let price = model_price("gpt-5.5").unwrap();
        let usage = json!({ "input_tokens": 1_000_000, "cached_input_tokens": 400_000, "output_tokens": 10_000 });
        assert_eq!(
            turn_cost_microcents(&usage, price),
            600_000.0 * 500.0 + 400_000.0 * 50.0 + 10_000.0 * 3_000.0
        );
        assert_eq!(turn_cost_cents(&usage, price), 350.0);
        assert!(model_price("gpt-4").is_none());
        assert_eq!(
            smallest_model(&[
                json!({ "value": "gpt-5.5" }),
                json!({ "value": "gpt-6-luna" }),
                json!({ "value": "x" })
            ]),
            Some("gpt-6-luna".into())
        );
    }
}
