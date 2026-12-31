//! Who runs a model of OpenRouter: the companies that offer it, and which of them the user wants.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::catalog::Model;

/// How the provider of a model is chosen.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    /// OpenRouter weighs price, speed and failures.
    #[default]
    Automatic,
    Cheapest,
    Fastest,
    /// This one and no other, by its tag.
    Only(String),
}

impl Via {
    /// Whether what it costs is only known from the list of providers.
    pub fn needs_list(&self) -> bool {
        matches!(self, Via::Fastest | Via::Only(_))
    }

    /// The `provider` part of a request; null when there is nothing to say.
    pub fn wish(&self, private: bool) -> Value {
        let mut out = match self {
            Via::Automatic => json!({}),
            Via::Cheapest => json!({"sort": "price"}),
            Via::Fastest => json!({"sort": "throughput"}),
            Via::Only(tag) => json!({"only": [tag]}),
        };
        if private {
            out["data_collection"] = json!("deny");
        }
        if out == json!({}) {
            Value::Null
        } else {
            out
        }
    }

    /// The model as it is with this choice: its price, its room, and who runs it when that is certain.
    pub fn apply(&self, m: &Model, providers: &[Provider]) -> Model {
        let mut m = m.clone();
        match self {
            Via::Automatic | Via::Cheapest => {}
            // the fastest changes by the minute, so the dearest one counts
            Via::Fastest => {
                for p in providers.iter().filter(|p| p.up) {
                    (m.read, m.write) = (m.read.max(p.read), m.write.max(p.write));
                }
            }
            Via::Only(tag) => match providers.iter().find(|p| p.tag == *tag) {
                Some(p) => {
                    (m.read, m.write, m.through) = (p.read, p.write, Some(p.name.clone()));
                    m.context = if p.context > 0 { p.context } else { m.context };
                }
                None => m.through = Some(tag.clone()),
            },
        }
        m
    }
}

/// One offer of a model.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Provider {
    pub tag: String,
    pub name: String,
    /// Dollars for a token read and a token written.
    pub read: f64,
    pub write: f64,
    pub context: u64,
    /// How far the model is compressed, such as `fp8`.
    pub precision: Option<String>,
    /// Tokens a second, as OpenRouter measured them last.
    pub speed: Option<f64>,
    /// It answers at the moment.
    pub up: bool,
}

/// The offers in OpenRouter's answer, the cheapest first. Those of another service tier are left out: they are only
/// used when a request asks for that tier.
pub fn parse(answer: &Value) -> Vec<Provider> {
    let one = |e: &Value| {
        let price = |k: &str| e["pricing"][k].as_str()?.parse::<f64>().ok().filter(|p| *p >= 0.);
        let tag = e["tag"].as_str().filter(|_| e["service_tier"].is_null())?;
        let precision = e["quantization"].as_str().filter(|q| *q != "unknown");
        // what tells two offers of one company apart, such as the place
        let kind: Vec<&str> = tag.split('/').skip(1).filter(|p| Some(*p) != precision).collect();
        let name = e["provider_name"].as_str().unwrap_or(tag);
        Some(Provider {
            tag: tag.into(),
            name: if kind.is_empty() { name.into() } else { format!("{name} ({})", kind.join(", ")) },
            read: price("prompt")?,
            write: price("completion")?,
            context: e["context_length"].as_u64().unwrap_or(0),
            precision: precision.map(str::to_owned),
            speed: e["throughput_last_30m"]["p50"].as_f64(),
            up: e["status"].as_i64().unwrap_or(0) >= 0,
        })
    };
    let mut out: Vec<Provider> = answer["data"]["endpoints"].as_array().into_iter().flatten().filter_map(one).collect();
    out.sort_by(|a, b| (a.read + a.write).total_cmp(&(b.read + b.write)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offers() -> Vec<Provider> {
        let of = |tag: &str, name: &str, write: &str, status: i64, tier: Value| {
            json!({"tag": tag, "provider_name": name, "quantization": "fp8", "context_length": 500, "status": status,
                "service_tier": tier, "pricing": {"prompt": "0.000001", "completion": write},
                "throughput_last_30m": {"p50": 40.5}})
        };
        parse(&json!({"data": {"endpoints": [of("dear/fp8/us", "Dear", "0.00001", 0, Value::Null),
            of("cheap/fp8", "Cheap", "0.000002", 0, Value::Null), of("down", "Down", "0.0001", -2, Value::Null),
            of("cheap/fast", "Cheap", "0.001", 0, json!("priority")), {"tag": "bare"}]}}))
    }

    #[test]
    fn offers_come_cheapest_first_with_what_tells_them_apart() {
        let names: Vec<_> = offers().into_iter().map(|p| (p.name, p.up)).collect();
        assert_eq!(names, [("Cheap".into(), true), ("Dear (us)".into(), true), ("Down".into(), false)]);
        assert_eq!((offers()[0].speed, offers()[0].precision.as_deref()), (Some(40.5), Some("fp8")));
    }

    #[test]
    fn a_choice_changes_the_request_and_the_price() {
        let m = Model { id: "m".into(), name: "M".into(), context: 1000, read: 1e-6, write: 3e-6, ..Model::default() };
        assert_eq!(Via::Automatic.apply(&m, &offers()), m);
        assert_eq!(Via::Fastest.apply(&m, &offers()).write, 1e-5, "one that is down does not count");
        let only = Via::Only("dear/fp8/us".into());
        let one = only.apply(&m, &offers());
        assert_eq!((one.write, one.context, one.through.as_deref()), (1e-5, 500, Some("Dear (us)")));
        assert_eq!(only.wish(true), json!({"only": ["dear/fp8/us"], "data_collection": "deny"}));
        assert_eq!((Via::Automatic.wish(false), Via::Cheapest.wish(false)), (Value::Null, json!({"sort": "price"})));
        assert_eq!(json!([Via::Fastest, only]), json!(["fastest", {"only": "dear/fp8/us"}]));
    }
}
