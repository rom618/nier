//! The rises of an engine's own weekly meter, shared over the work done between two readings.

/// A reading of the meter; a `base` one is a starting point, its % belongs to no work here.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub at: i64,
    pub used_pct: f64,
    pub base: bool,
}

/// Work of 10 minutes; `topic` None is what no topic holds, `weight` None a model whose price is not known.
#[derive(Clone, Debug)]
pub struct Slice {
    pub at: i64,
    pub topic: Option<String>,
    pub model: String,
    pub weight: Option<f64>,
    pub warm: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub at: i64,
    pub topic: Option<String>,
    pub model: String,
    pub pct: Option<f64>,
    pub warm_pct: Option<f64>,
}

#[derive(Debug, Default)]
pub struct Split {
    pub parts: Vec<Part>,
    /// Rises that cannot be shared, a model of unknown price having run in their span: (time of the reading, %).
    pub unsplit: Vec<(i64, f64)>,
}

/// `steps` are those of one window, oldest first; `slices` those of its engine, in any order.
pub fn split(window_start: i64, steps: &[Step], slices: &[Slice]) -> Split {
    let mut out = Split::default();
    let (mut from, mut used) = (window_start, 0.0);
    for step in steps {
        let rise = if step.base { 0.0 } else { step.used_pct - used };
        let span: Vec<&Slice> = slices.iter().filter(|s| s.at > from && s.at <= step.at).collect();
        (from, used) = (step.at, step.used_pct);
        if rise <= 0.0 {
            continue;
        }
        let weight = span.iter().try_fold(0.0, |sum, s| Some(sum + s.weight?));
        match weight {
            Some(total) if total > 0.0 => out.parts.extend(span.iter().map(|s| {
                let pct = rise * s.weight.unwrap_or_default() / total;
                part(s, Some(pct), Some(if s.warm { pct } else { 0.0 }))
            })),
            Some(_) => out.parts.push(Part { at: step.at, topic: None, model: String::new(), pct: Some(rise), warm_pct: Some(0.0) }),
            None => {
                out.unsplit.push((step.at, rise));
                out.parts.extend(span.iter().map(|s| part(s, None, (!s.warm).then_some(0.0))));
            }
        }
    }
    out
}

fn part(s: &Slice, pct: Option<f64>, warm_pct: Option<f64>) -> Part {
    Part { at: s.at, topic: s.topic.clone(), model: s.model.clone(), pct, warm_pct }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(at: i64, used_pct: f64) -> Step {
        Step { at, used_pct, base: false }
    }

    fn slice(at: i64, topic: &str, weight: f64) -> Slice {
        Slice { at, topic: Some(topic.into()), model: "m".into(), weight: Some(weight), warm: false }
    }

    fn shares(split: &Split) -> Vec<(i64, Option<&str>, Option<f64>)> {
        split.parts.iter().map(|p| (p.at, p.topic.as_deref(), p.pct)).collect()
    }

    #[test]
    fn a_rise_is_shared_by_weight_over_the_work_between_two_readings_end_included() {
        let slices = [slice(10, "a", 3.0), slice(10, "b", 1.0), slice(11, "a", 5.0), slice(20, "b", 5.0), slice(21, "a", 9.0)];
        let split = split(0, &[step(10, 8.0), step(20, 10.0)], &slices);
        assert_eq!(shares(&split), [(10, Some("a"), Some(6.0)), (10, Some("b"), Some(2.0)), (11, Some("a"), Some(1.0)), (20, Some("b"), Some(1.0))], "work after the last reading gets nothing");
    }

    #[test]
    fn a_rise_without_work_is_outside_and_a_base_reading_gives_none() {
        let base = Step { at: 10, used_pct: 30.0, base: true };
        let split = split(0, &[base, step(20, 33.0)], &[slice(5, "a", 1.0)]);
        assert_eq!(shares(&split), [(20, None, Some(3.0))]);
    }

    #[test]
    fn a_warm_up_is_a_part_of_its_rise() {
        let warm = Slice { warm: true, ..slice(5, "a", 1.0) };
        let split = split(0, &[step(10, 4.0)], &[warm, slice(5, "a", 3.0)]);
        assert_eq!(split.parts.iter().map(|p| (p.pct, p.warm_pct)).collect::<Vec<_>>(), [(Some(1.0), Some(1.0)), (Some(3.0), Some(0.0))]);
    }

    #[test]
    fn a_span_with_a_model_of_unknown_price_is_not_shared_and_the_others_are() {
        let unknown = Slice { weight: None, ..slice(5, "a", 0.0) };
        let split = split(0, &[step(10, 4.0), step(20, 6.0)], &[unknown, slice(6, "b", 1.0), slice(15, "c", 1.0)]);
        assert_eq!(shares(&split), [(5, Some("a"), None), (6, Some("b"), None), (15, Some("c"), Some(2.0))]);
        assert_eq!(split.unsplit, [(10, 4.0)]);
    }

    #[test]
    fn the_parts_always_add_up_to_what_the_engine_reported() {
        let mut seed: u64 = 7;
        let mut next = |of: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % of
        };
        for _ in 0..200 {
            let (mut steps, mut at, mut used) = (Vec::new(), 0, 0.0);
            for _ in 0..1 + next(30) {
                at += 1 + next(5) as i64;
                used += next(40) as f64 / 10.0;
                steps.push(step(at, used));
            }
            let slices: Vec<Slice> = (0..next(60)).map(|_| Slice { weight: (next(20) > 0).then(|| next(100) as f64), ..slice(1 + next(160) as i64, "a", 0.0) }).collect();
            let split = split(0, &steps, &slices);
            let sum: f64 = split.parts.iter().filter_map(|p| p.pct).chain(split.unsplit.iter().map(|u| u.1)).sum();
            assert!((sum - used).abs() < 1e-9, "{sum} {used}");
        }
    }
}
