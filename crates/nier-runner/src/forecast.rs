pub const PEAKS: usize = 5;
pub const MARGIN_PERCENT: u64 = 15;
pub const UNKNOWN_MEMORY: u64 = 2 << 30;

/// One finished command, newest first in every list.
#[derive(Clone, Copy, Debug)]
pub struct Past {
    pub ok: bool,
    pub peak: Option<u64>,
    pub cores: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Forecast {
    pub memory: u64,
    pub cores: Option<f64>,
    pub known: bool,
}

/// What a command is expected to take, from the same command in this folder, else anywhere.
pub fn forecast(same_folder: &[Past], same_words: &[Past]) -> Forecast {
    let history = if same_folder.iter().any(|p| p.peak.is_some()) { same_folder } else { same_words };
    let peak = highest(history, |p| p.peak);
    Forecast {
        memory: peak.map_or(UNKNOWN_MEMORY, with_margin),
        cores: highest(history, |p| p.cores),
        known: peak.is_some(),
    }
}

// The successes are listed apart: a run of quick failures must not hide what a full run takes.
fn highest<T: Copy + PartialOrd>(history: &[Past], measure: impl Fn(&Past) -> Option<T>) -> Option<T> {
    let succeeded = history.iter().filter(|p| p.ok).filter_map(&measure).take(PEAKS);
    let any = history.iter().filter_map(&measure).take(PEAKS);
    succeeded.chain(any).fold(None, |best, value| match best {
        Some(best) if best >= value => Some(best),
        _ => Some(value),
    })
}

fn with_margin(peak: u64) -> u64 {
    peak.saturating_add(peak.saturating_mul(MARGIN_PERCENT) / 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    fn ok(mib: u64) -> Past {
        Past { ok: true, peak: Some(mib * MIB), cores: None }
    }

    fn failed(mib: u64) -> Past {
        Past { ok: false, peak: Some(mib * MIB), cores: None }
    }

    fn memory_of(history: &[Past]) -> u64 {
        forecast(history, &[]).memory
    }

    fn plus_margin(mib: u64) -> u64 {
        mib * MIB + mib * MIB * 15 / 100
    }

    #[test]
    fn no_history_gives_the_unknown_size() {
        assert_eq!(forecast(&[], &[]), Forecast { memory: 2 << 30, cores: None, known: false });
    }

    #[test]
    fn five_peaks_give_the_highest_and_a_margin() {
        let found = forecast(&[ok(100), ok(400), ok(200), ok(300), ok(50)], &[]);
        assert_eq!(found, Forecast { memory: plus_margin(400), cores: None, known: true });
    }

    #[test]
    fn the_sixth_is_ignored() {
        assert_eq!(memory_of(&[ok(100), ok(100), ok(100), ok(100), ok(100), ok(900)]), plus_margin(100));
    }

    #[test]
    fn quick_failures_do_not_lower_the_last_success() {
        let history = [failed(10), failed(10), failed(10), failed(10), failed(10), ok(800)];
        assert_eq!(memory_of(&history), plus_margin(800));
    }

    #[test]
    fn a_failure_above_the_successes_counts() {
        assert_eq!(memory_of(&[ok(100), failed(700), ok(200)]), plus_margin(700));
    }

    #[test]
    fn runs_without_a_peak_do_not_use_up_the_five() {
        let unmeasured = Past { ok: true, peak: None, cores: None };
        let history = [unmeasured, unmeasured, unmeasured, unmeasured, unmeasured, ok(300)];
        assert_eq!(memory_of(&history), plus_margin(300));
    }

    #[test]
    fn a_folder_without_a_peak_falls_back_to_the_same_words() {
        let unmeasured = Past { ok: true, peak: None, cores: Some(7.0) };
        let elsewhere = Past { ok: true, peak: Some(600 * MIB), cores: Some(2.0) };
        let found = forecast(&[unmeasured], &[elsewhere]);
        assert_eq!(found, Forecast { memory: plus_margin(600), cores: Some(2.0), known: true });
    }

    #[test]
    fn this_folder_wins_over_the_same_words() {
        assert_eq!(forecast(&[ok(100)], &[ok(900)]).memory, plus_margin(100));
    }

    #[test]
    fn cores_are_the_highest_without_margin() {
        let with = |ok, cores| Past { ok, peak: Some(MIB), cores: Some(cores) };
        let found = forecast(&[with(true, 0.5), with(false, 3.5), with(true, 1.5)], &[]);
        assert_eq!(found.cores, Some(3.5));
    }

    #[test]
    fn the_largest_peak_does_not_overflow() {
        let huge = Past { ok: true, peak: Some(u64::MAX), cores: None };
        assert_eq!(forecast(&[huge], &[]).memory, u64::MAX);
    }
}
