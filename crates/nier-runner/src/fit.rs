use crate::forecast::Forecast;

pub struct Machine {
    pub total: u64,
    pub available: u64,
    pub pressed: bool,
}

pub struct Running {
    pub forecast: Forecast,
    pub used: u64,
}

/// In the order the caller wants them to go.
pub struct Waiting {
    pub id: String,
    pub forecast: Forecast,
    pub waited_ms: u64,
}

pub struct Rules {
    pub reserve: u64,
    pub at_once: usize,
    pub pass_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Pressure,
    Place { running: usize },
    Memory { needs: u64, free: u64 },
    Behind { first: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Start { over_machine: bool },
    Wait(Why),
}

pub fn one_core(f: &Forecast) -> bool {
    f.cores.is_some_and(|cores| cores <= 1.0)
}

/// What one pass still has to give.
struct Left {
    room: u64,
    most: u64,
    places: usize,
    running: usize,
}

impl Left {
    fn new(machine: &Machine, running: &[Running], rules: &Rules) -> Left {
        let not_taken_yet = running.iter().fold(0u64, |sum, r| sum.saturating_add(r.forecast.memory.saturating_sub(r.used)));
        let heavy = running.iter().filter(|r| !one_core(&r.forecast)).count();
        Left {
            room: machine.available.saturating_sub(rules.reserve).saturating_sub(not_taken_yet),
            most: machine.total.saturating_sub(rules.reserve),
            places: rules.at_once.saturating_sub(heavy),
            running: running.len(),
        }
    }

    fn verdict(&self, f: &Forecast) -> Verdict {
        let place = Verdict::Wait(Why::Place { running: self.running });
        if f.memory > self.most {
            // No amount of waiting frees enough, so it goes when it has the PC to itself.
            if self.running == 0 { Verdict::Start { over_machine: true } } else { place }
        } else if f.memory > self.room {
            Verdict::Wait(Why::Memory { needs: f.memory, free: self.room })
        } else if !one_core(f) && self.places == 0 {
            place
        } else {
            Verdict::Start { over_machine: false }
        }
    }

    fn take(&mut self, f: &Forecast) {
        self.room = self.room.saturating_sub(f.memory);
        if !one_core(f) {
            self.places = self.places.saturating_sub(1);
        }
        self.running += 1;
    }
}

/// One verdict for each waiting command, in the same order.
pub fn decide(machine: &Machine, running: &[Running], waiting: &[Waiting], rules: &Rules) -> Vec<(String, Verdict)> {
    let mut left = Left::new(machine, running, rules);
    let mut none_waits_yet = true;
    let mut blocker: Option<&str> = None;
    let mut verdicts = Vec::with_capacity(waiting.len());
    for next in waiting {
        let verdict = match blocker {
            _ if machine.pressed => Verdict::Wait(Why::Pressure),
            Some(first) => Verdict::Wait(Why::Behind { first: first.to_string() }),
            None => left.verdict(&next.forecast),
        };
        match &verdict {
            Verdict::Start { .. } => left.take(&next.forecast),
            Verdict::Wait(why) if none_waits_yet => {
                none_waits_yet = false;
                if matches!(why, Why::Memory { .. }) && next.waited_ms >= rules.pass_ms {
                    blocker = Some(&next.id);
                }
            }
            Verdict::Wait(_) => {}
        }
        verdicts.push((next.id.clone(), verdict));
    }
    verdicts
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;
    const MINUTE: u64 = 60_000;
    const START: Verdict = Verdict::Start { over_machine: false };
    const ALONE: Verdict = Verdict::Start { over_machine: true };

    fn free(available: u64) -> Machine {
        Machine { total: 16 * GIB, available: available * GIB, pressed: false }
    }

    fn rules(at_once: usize) -> Rules {
        Rules { reserve: 3 * GIB, at_once, pass_ms: 5 * MINUTE }
    }

    fn heavy(gib: u64) -> Forecast {
        Forecast { memory: gib * GIB, cores: Some(4.0), known: true }
    }

    fn light(gib: u64) -> Forecast {
        Forecast { memory: gib * GIB, cores: Some(1.0), known: true }
    }

    fn running(forecast: Forecast, used: u64) -> Running {
        Running { forecast, used }
    }

    fn waiting(id: &str, forecast: Forecast, waited_ms: u64) -> Waiting {
        Waiting { id: id.to_string(), forecast, waited_ms }
    }

    fn verdicts(machine: &Machine, now: &[Running], queue: &[Waiting], at_once: usize) -> Vec<Verdict> {
        let decided = decide(machine, now, queue, &rules(at_once));
        let ids: Vec<&str> = decided.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, queue.iter().map(|w| w.id.as_str()).collect::<Vec<_>>());
        decided.into_iter().map(|(_, verdict)| verdict).collect()
    }

    fn memory(needs: u64, free: u64) -> Verdict {
        Verdict::Wait(Why::Memory { needs, free })
    }

    fn place(running: usize) -> Verdict {
        Verdict::Wait(Why::Place { running })
    }

    fn behind(first: &str) -> Verdict {
        Verdict::Wait(Why::Behind { first: first.to_string() })
    }

    #[test]
    fn alone_and_fitting_starts() {
        assert_eq!(verdicts(&free(12), &[], &[waiting("a", heavy(6), 0)], 1), [START]);
    }

    #[test]
    fn being_alone_is_not_enough() {
        let queue = [waiting("a", heavy(6), 0)];
        assert_eq!(verdicts(&free(5), &[], &queue, 1), [memory(6 * GIB, 2 * GIB)]);
    }

    #[test]
    fn more_than_the_machine_starts_when_alone() {
        assert_eq!(verdicts(&free(12), &[], &[waiting("a", heavy(20), 0)], 1), [ALONE]);
    }

    #[test]
    fn more_than_the_machine_waits_for_the_others() {
        let now = [running(light(1), GIB)];
        assert_eq!(verdicts(&free(12), &now, &[waiting("a", heavy(20), 0)], 1), [place(1)]);
    }

    #[test]
    fn more_than_the_machine_waits_for_what_starts_in_the_same_pass() {
        let queue = [waiting("a", light(1), 0), waiting("b", heavy(20), 0)];
        assert_eq!(verdicts(&free(12), &[], &queue, 1), [START, place(1)]);
    }

    #[test]
    fn nothing_starts_beside_a_command_larger_than_the_machine() {
        let queue = [waiting("a", heavy(20), 0), waiting("b", light(1), 0)];
        assert_eq!(verdicts(&free(12), &[], &queue, 2), [ALONE, memory(GIB, 0)]);
    }

    #[test]
    fn a_command_larger_than_the_machine_is_passed_while_anything_runs() {
        let queue = [waiting("huge", heavy(20), 40 * MINUTE), waiting("small", light(1), 0)];
        let now = [running(light(1), GIB)];
        assert_eq!(verdicts(&free(12), &now, &queue, 1), [place(1), START]);
        assert_eq!(verdicts(&free(12), &[], &queue, 1), [ALONE, memory(GIB, 0)]);
    }

    #[test]
    fn two_heavy_and_one_place() {
        let queue = [waiting("a", heavy(2), 0), waiting("b", heavy(2), 0)];
        assert_eq!(verdicts(&free(12), &[], &queue, 1), [START, place(1)]);
    }

    #[test]
    fn two_heavy_and_memory_for_one() {
        let queue = [waiting("a", heavy(6), 0), waiting("b", heavy(6), 0)];
        assert_eq!(verdicts(&free(12), &[], &queue, 2), [START, memory(6 * GIB, 3 * GIB)]);
    }

    #[test]
    fn a_one_core_command_takes_no_place() {
        let now = [running(light(1), GIB)];
        let queue = [waiting("a", light(1), 0), waiting("b", heavy(1), 0), waiting("c", light(1), 0)];
        assert_eq!(verdicts(&free(12), &now, &queue, 1), [START, START, START]);
    }

    #[test]
    fn unknown_cores_take_a_place() {
        let unknown = Forecast { memory: GIB, cores: None, known: false };
        assert!(!one_core(&unknown));
        let queue = [waiting("a", unknown, 0), waiting("b", unknown, 0)];
        assert_eq!(verdicts(&free(12), &[], &queue, 1), [START, place(1)]);
    }

    #[test]
    fn what_a_started_command_has_not_taken_is_kept_for_it() {
        let now = [running(heavy(4), GIB / 2)];
        let room = 7 * GIB / 2;
        let queue = [waiting("a", heavy(4), 0)];
        assert_eq!(verdicts(&free(10), &now, &queue, 2), [memory(4 * GIB, room)]);
    }

    #[test]
    fn a_command_over_its_forecast_gives_nothing_back() {
        let now = [running(heavy(4), 6 * GIB)];
        let queue = [waiting("a", heavy(8), 0)];
        assert_eq!(verdicts(&free(10), &now, &queue, 2), [memory(8 * GIB, 7 * GIB)]);
    }

    #[test]
    fn a_small_one_passes_before_five_minutes() {
        let queue = [waiting("big", heavy(10), 4 * MINUTE + 59_000), waiting("small", heavy(1), 0)];
        assert_eq!(verdicts(&free(8), &[], &queue, 2), [memory(10 * GIB, 5 * GIB), START]);
    }

    #[test]
    fn at_five_minutes_the_first_blocks_the_line() {
        let queue = [waiting("big", heavy(10), 5 * MINUTE), waiting("small", heavy(1), 0), waiting("tiny", light(1), 0)];
        assert_eq!(verdicts(&free(8), &[], &queue, 2), [memory(10 * GIB, 5 * GIB), behind("big"), behind("big")]);
    }

    #[test]
    fn only_the_first_to_wait_can_block() {
        let now = [running(heavy(1), GIB)];
        let queue = [waiting("a", heavy(1), 0), waiting("b", light(10), 40 * MINUTE), waiting("c", light(1), 0)];
        assert_eq!(verdicts(&free(8), &now, &queue, 1), [place(1), memory(10 * GIB, 5 * GIB), START]);
    }

    #[test]
    fn waiting_for_a_place_blocks_nothing() {
        let now = [running(heavy(1), GIB)];
        let queue = [waiting("a", heavy(1), 40 * MINUTE), waiting("b", light(1), 0)];
        assert_eq!(verdicts(&free(12), &now, &queue, 1), [place(1), START]);
    }

    #[test]
    fn one_core_still_needs_memory() {
        let queue = [waiting("a", light(6), 0)];
        assert_eq!(verdicts(&free(5), &[], &queue, 1), [memory(6 * GIB, 2 * GIB)]);
    }

    #[test]
    fn pressure_holds_everything() {
        let machine = Machine { pressed: true, ..free(12) };
        let queue = [waiting("a", heavy(1), 40 * MINUTE), waiting("b", light(1), 0), waiting("c", heavy(20), 0)];
        let held = Verdict::Wait(Why::Pressure);
        assert_eq!(verdicts(&machine, &[], &queue, 1), [held.clone(), held.clone(), held]);
    }

    #[test]
    fn an_empty_list_and_a_reserve_over_the_total() {
        assert!(verdicts(&free(12), &[], &[], 1).is_empty());
        let rules = Rules { reserve: 32 * GIB, at_once: 0, pass_ms: 0 };
        let now = [running(heavy(20), 0), running(Forecast { memory: u64::MAX, cores: None, known: true }, 0)];
        let queue = [waiting("a", light(1), 0)];
        assert_eq!(decide(&free(12), &now, &queue, &rules), [("a".to_string(), place(2))]);
        assert_eq!(decide(&free(12), &[], &queue, &rules), [("a".to_string(), ALONE)]);
    }
}
