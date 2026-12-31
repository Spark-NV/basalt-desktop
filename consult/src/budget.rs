//! How a limit in dollars is shared among the models that are asked. The room each gets to write is set so that even
//! the longest answers stay within the limit.
use crate::catalog::Model;

/// The most a model may write, thinking included; the least worth asking for; and what an answer usually takes.
const WRITE_MAX: u64 = 32_000;
const WRITE_MIN: u64 = 3_000;
const WRITE_USUAL: u64 = 6_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Share {
    pub write: u64,
    /// The usual cost and the highest one, in dollars.
    pub about: f64,
    pub most: f64,
}

/// A share for each model and the tokens it reads.
pub fn shares(asked: &[(Model, u64)], limit: f64) -> Result<Vec<Share>, String> {
    let mut left = limit - asked.iter().map(|(m, read)| m.cost(*read, 0)).sum::<f64>();
    // the cheap ones first, so that what they leave goes to the others
    let mut order: Vec<usize> = (0..asked.len()).collect();
    order.sort_by(|a, b| asked[*a].0.write.total_cmp(&asked[*b].0.write));
    let mut out = vec![Share { write: 0, about: 0., most: 0. }; asked.len()];
    for (done, i) in order.into_iter().enumerate() {
        let (m, read) = &asked[i];
        let part = left / (asked.len() - done) as f64;
        let room = if m.context > 0 { m.context.saturating_sub(*read) } else { WRITE_MAX };
        if room < WRITE_MIN {
            return Err(format!("This is too much for {}: it reads at most {} tokens.", m.name, m.context));
        }
        let paid = if m.write > 0. { (part / m.write).max(0.) as u64 } else { WRITE_MAX };
        let write = paid.min(room).min(WRITE_MAX);
        if write < WRITE_MIN || part < 0. {
            return Err(format!(
                "This would cost more than ${limit:.2}. Ask fewer or cheaper models, send fewer files, \
                or raise the limit on the Add-ons page."
            ));
        }
        out[i] = Share { write, about: m.cost(*read, write.min(WRITE_USUAL)), most: m.cost(*read, write) };
        left -= m.cost(0, write);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(name: &str, read: f64, write: f64, context: u64) -> Model {
        Model { id: name.into(), name: name.into(), context, read: read / 1e6, write: write / 1e6, ..Model::default() }
    }

    #[test]
    fn the_longest_answers_stay_within_the_limit() {
        let asked = [(model("dear", 5., 25., 1_000_000), 40_000), (model("cheap", 0.1, 0.4, 128_000), 40_000)];
        let s = shares(&asked, 1.).unwrap();
        assert!(s.iter().map(|s| s.most).sum::<f64>() <= 1. + 1e-9);
        assert_eq!(s[1].write, WRITE_MAX);
        assert!(s[0].write > 25_000 && s[0].about < s[0].most, "{s:?}");
        assert!(shares(&asked, 0.2).unwrap_err().contains("$0.20"));
    }

    #[test]
    fn a_small_context_and_a_free_model() {
        let small = [(model("small", 0., 0., 8_000), 6_000)];
        assert!(shares(&small, 1.).unwrap_err().contains("too much for small"));
        let free = [(model("free", 0., 0., 0), 6_000)];
        assert_eq!(shares(&free, 0.).unwrap()[0], Share { write: WRITE_MAX, about: 0., most: 0. });
    }
}
