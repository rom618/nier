mod common;
use nier::db::limits;

const WEEK: i64 = 7 * 86_400_000;
const END: i64 = 1_800_000_000_000;

async fn steps(env: &common::Env) -> Vec<(i64, f64, bool)> {
    limits::since(&env.state.pool, "claude", 0).await.unwrap().into_iter().map(|s| (s.window_end, s.used_pct, s.base)).collect()
}

async fn step(env: &common::Env, end: i64, used: f64, at: i64) {
    limits::step(&env.state.pool, "claude", end, used, at).await.unwrap();
}

#[tokio::test]
async fn a_week_keeps_its_rises_and_ignores_an_older_lower_figure() {
    let env = common::env().await;
    step(&env, END - 1000, 4.0, END - 500_000).await;
    step(&env, END + 1000, 9.0, END - 400_000).await;
    step(&env, END, 7.0, END - 300_000).await;
    step(&env, END, 9.0, END - 200_000).await;
    assert_eq!(steps(&env).await, [(END, 4.0, false), (END, 9.0, false)]);
    assert_eq!(limits::first_start(&env.state.pool, "claude").await.unwrap(), Some(END - WEEK));
}

#[tokio::test]
async fn the_next_week_counts_from_zero_and_one_opening_while_another_runs_from_its_first_figure() {
    let env = common::env().await;
    step(&env, END, 40.0, END - 86_400_000).await;
    step(&env, END + WEEK, 3.0, END + 600_000).await;
    step(&env, END + WEEK + 86_400_000, 55.0, END + 700_000).await;
    step(&env, END + WEEK + 86_400_000, 56.0, END + 800_000).await;
    step(&env, END + WEEK, 5.0, END + 900_000).await;
    assert_eq!(steps(&env).await, [(END, 40.0, false), (END + WEEK, 3.0, false), (END + WEEK, 5.0, false), (END + WEEK + 86_400_000, 55.0, true), (END + WEEK + 86_400_000, 56.0, false)]);
}

#[tokio::test]
async fn a_new_week_drops_the_steps_older_than_40_days() {
    let env = common::env().await;
    step(&env, END, 4.0, END - 1000).await;
    step(&env, END + 6 * WEEK, 1.0, END + 41 * 86_400_000).await;
    assert_eq!(steps(&env).await, [(END + 6 * WEEK, 1.0, false)]);
}

#[tokio::test]
async fn the_header_does_not_go_back_within_a_window() {
    let env = common::env().await;
    let pool = &env.state.pool;
    let held = async || limits::read(pool, "claude").await.unwrap()[0].used_pct;
    limits::save(pool, "claude", "7d", 30.0, Some(END), 1).await.unwrap();
    limits::save(pool, "claude", "7d", 20.0, Some(END), 2).await.unwrap();
    assert_eq!(held().await, 30.0);
    limits::save(pool, "claude", "7d", 2.0, Some(END + WEEK), 3).await.unwrap();
    assert_eq!(held().await, 2.0);
}
