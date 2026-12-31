//! The models that can be asked, with what they cost.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// About how many characters a token has in code.
const CHARS: u64 = 3;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Model {
    /// `openrouter:` and the id there.
    pub id: String,
    pub name: String,
    pub context: u64,
    /// Dollars for a token read and a token written.
    pub read: f64,
    pub write: f64,
    /// The provider that runs it, when the user picked one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<String>,
    /// How hard it can be asked to think, on the user's ChatGPT plan, and what it does when nothing is said.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usual_effort: Option<String>,
}

/// A connection's name before the id of a model.
pub fn split(id: &str) -> Option<(&str, &str)> {
    id.split_once(':').filter(|(_, m)| !m.is_empty())
}

/// OpenRouter's list. Left out are models that do not answer in text, that choose another model for the user (their
/// price is not known), and the slow batch kind.
pub fn openrouter(answer: &Value) -> Vec<Model> {
    let price = |m: &Value, k: &str| m["pricing"][k].as_str().and_then(|p| p.parse::<f64>().ok());
    let text =
        |m: &Value| m["architecture"]["output_modalities"].as_array().is_none_or(|all| all.iter().any(|x| x == "text"));
    let all = answer["data"].as_array().into_iter().flatten();
    all.filter(|m| text(m))
        .filter_map(|m| {
            let id = m["id"].as_str().filter(|id| !id.ends_with(":batch"))?;
            let (read, write) = (price(m, "prompt")?, price(m, "completion")?);
            (read >= 0. && write >= 0.).then(|| Model {
                id: format!("openrouter:{id}"),
                name: m["name"].as_str().unwrap_or(id).to_owned(),
                context: m["context_length"].as_u64().unwrap_or(0),
                read,
                write,
                ..Model::default()
            })
        })
        .collect()
}

/// About how many tokens a text takes.
pub fn tokens(characters: usize) -> u64 {
    (characters as u64).div_ceil(CHARS)
}

impl Model {
    /// The most an answer can cost: all of `read` tokens and `write` tokens back.
    pub fn cost(&self, read: u64, write: u64) -> f64 {
        read as f64 * self.read + write as f64 * self.write
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_list_holds_what_answers_in_text_at_a_known_price() {
        let of = |id: &str, price: &str, out: &str| {
            json!({"id": id, "name": id.to_uppercase(), "context_length": 1000,
                "architecture": {"output_modalities": [out]}, "pricing": {"prompt": price, "completion": "0.000002"}})
        };
        let answer = json!({"data": [of("a/b", "0.000001", "text"), of("a/b:batch", "0.000001", "text"),
            of("auto", "-1", "text"), of("draws", "0.000001", "image"), {"id": "bare"}]});
        let list = openrouter(&answer);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].id.as_str(), list[0].name.as_str(), list[0].context), ("openrouter:a/b", "A/B", 1000));
        assert!((list[0].cost(1_000_000, 1_000_000) - 3.).abs() < 1e-9);
        assert_eq!(split("openrouter:a/b:free"), Some(("openrouter", "a/b:free")));
        assert_eq!((split("plain"), tokens(7)), (None, 3));
    }
}
