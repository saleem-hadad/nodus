//! Claude's guesses at what a rail could do, kept in memory (spec 23,
//! RAIL-181): for each board, keyed by the rail, `next`, and what the
//! prompt is made from, so they aren't asked for twice. An ask whose key
//! has an answer gets it at once; one whose run is under way waits for that
//! run; a failure is kept for 60 s. A run goes on when nobody waits for it
//! any more, and its answer is kept all the same (RAIL-179). On a server,
//! its core keeps them, so every member gets the same ones (RAIL-193).

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use indexmap::IndexMap;
use nodus_actions::RailGuess;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::nodus::lock;

/// RAIL-181: the most answers kept for a board; the oldest go first.
pub(crate) const KEPT_MAX: usize = 100;

/// RAIL-181: how long a failure is kept before the next ask runs again.
pub(crate) const FAILURE_KEPT: Duration = Duration::from_secs(60);

/// Why a run gave no answer when the core went away under it.
pub(crate) const STOPPED: &str = "Guessing stopped";

/// A run's answer: the guesses, or why there are none (RAIL-180).
pub(crate) type Answer = Result<Vec<RailGuess>, String>;

/// RAIL-181: what an answer is kept by, on its board.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct GuessKey {
    pub(crate) rail_id: String,
    pub(crate) next: bool,
    /// What the prompt is made from (`rails::setup::guess_key`).
    pub(crate) board: u64,
}

enum Kept {
    /// A run under way, for asks to wait on.
    Running(watch::Receiver<Option<Answer>>),
    /// Its answer, and when it came.
    Done(Answer, Instant),
}

/// RAIL-181: each board's kept answers, oldest first.
#[derive(Default)]
pub(crate) struct Guesses {
    boards: Mutex<HashMap<String, IndexMap<GuessKey, Kept>>>,
}

impl Guesses {
    /// RAIL-181: the answer kept for `key` on the board, or the one its run
    /// under way gives, or `run`'s, started on `runtime`. `run` is polled
    /// only when nothing is kept for the key, or a failure kept is older
    /// than 60 s.
    pub(crate) async fn ask<F>(self: &Arc<Self>, runtime: &Handle, project_id: &str, key: GuessKey, run: F) -> Answer
    where
        F: Future<Output = Answer> + Send + 'static,
    {
        let mut waiting = {
            let mut boards = lock(&self.boards);
            let board = boards.entry(project_id.to_owned()).or_default();
            match board.get(&key) {
                Some(Kept::Done(answer, at)) if answer.is_ok() || at.elapsed() < FAILURE_KEPT => {
                    return answer.clone();
                }
                Some(Kept::Running(running)) => running.clone(),
                _ => {
                    let (answered, running) = watch::channel(None);
                    keep(board, key.clone(), Kept::Running(running.clone()));
                    let (guesses, project_id) = (Arc::clone(self), project_id.to_owned());
                    runtime.spawn(async move {
                        let answer = run.await;
                        guesses.answered(&project_id, key, answer.clone());
                        answered.send_replace(Some(answer));
                    });
                    running
                }
            }
        };
        match waiting.wait_for(Option::is_some).await {
            Ok(answer) => answer.clone().unwrap_or_else(|| Err(STOPPED.to_owned())),
            Err(_) => Err(STOPPED.to_owned()),
        }
    }

    /// A run's answer, kept where its run was (as the newest, when more
    /// asks pushed it out meanwhile).
    fn answered(&self, project_id: &str, key: GuessKey, answer: Answer) {
        let mut boards = lock(&self.boards);
        let board = boards.entry(project_id.to_owned()).or_default();
        let done = Kept::Done(answer, Instant::now());
        match board.get_mut(&key) {
            Some(kept) => *kept = done,
            None => keep(board, key, done),
        }
    }
}

/// `kept` as the board's newest, the oldest dropped past 100.
fn keep(board: &mut IndexMap<GuessKey, Kept>, key: GuessKey, kept: Kept) {
    board.shift_remove(&key);
    board.insert(key, kept);
    while board.len() > KEPT_MAX {
        board.shift_remove_index(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn key(rail_id: &str, next: bool, board: u64) -> GuessKey {
        GuessKey {
            rail_id: rail_id.into(),
            next,
            board,
        }
    }

    fn guess(label: &str) -> RailGuess {
        RailGuess {
            label: label.into(),
            sentence: format!("{label} each ticket."),
        }
    }

    /// Runs that count themselves, each answering `answer`.
    #[derive(Clone, Default)]
    struct Runs(Arc<AtomicUsize>);

    impl Runs {
        fn run(&self, answer: Answer) -> impl Future<Output = Answer> + Send + 'static {
            let runs = Arc::clone(&self.0);
            async move {
                runs.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_secs(1)).await;
                answer
            }
        }

        fn count(&self) -> usize {
            self.0.load(Ordering::SeqCst)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn rail_181_an_answer_is_given_at_once_with_no_run() {
        let (guesses, runs, rt) = (Arc::new(Guesses::default()), Runs::default(), Handle::current());
        let review = Ok(vec![guess("Review")]);
        let k = key("r", false, 1);
        assert_eq!(guesses.ask(&rt, "p", k.clone(), runs.run(review.clone())).await, review);
        assert_eq!(runs.count(), 1);
        let started = Instant::now();
        let again = guesses.ask(&rt, "p", k.clone(), runs.run(Ok(Vec::new()))).await;
        assert_eq!(
            (again, runs.count(), started.elapsed()),
            (review.clone(), 1, Duration::ZERO)
        );
        // Answers stay: an hour on, still no run.
        tokio::time::advance(Duration::from_secs(3600)).await;
        assert_eq!(guesses.ask(&rt, "p", k, runs.run(Ok(Vec::new()))).await, review);
        assert_eq!(runs.count(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn rail_181_two_asks_never_start_two_runs() {
        let (guesses, runs, rt) = (Arc::new(Guesses::default()), Runs::default(), Handle::current());
        let review = Ok(vec![guess("Review")]);
        let k = key("r", true, 1);
        let (one, two) = tokio::join!(
            guesses.ask(&rt, "p", k.clone(), runs.run(review.clone())),
            guesses.ask(&rt, "p", k.clone(), runs.run(Ok(vec![guess("Other")]))),
        );
        assert_eq!((one, two, runs.count()), (review.clone(), review, 1));
    }

    #[tokio::test(start_paused = true)]
    async fn rail_181_keys_by_rail_next_board_and_project() {
        let (guesses, runs, rt) = (Arc::new(Guesses::default()), Runs::default(), Handle::current());
        let first = Ok(vec![guess("Review")]);
        guesses
            .ask(&rt, "p", key("r", false, 1), runs.run(first.clone()))
            .await
            .unwrap();
        // Another rail, the rail after it, the board's rails changed, or
        // another board: each runs again.
        for (project, k) in [
            ("p", key("s", false, 1)),
            ("p", key("r", true, 1)),
            ("p", key("r", false, 2)),
            ("q", key("r", false, 1)),
        ] {
            let other = Ok(vec![guess(&format!("{project} {k:?}"))]);
            assert_eq!(guesses.ask(&rt, project, k, runs.run(other.clone())).await, other);
        }
        assert_eq!(runs.count(), 5);
        // The first is kept still.
        assert_eq!(
            guesses
                .ask(&rt, "p", key("r", false, 1), runs.run(Ok(Vec::new())))
                .await,
            first
        );
        assert_eq!(runs.count(), 5);
    }

    #[tokio::test(start_paused = true)]
    async fn rail_181_keeps_a_failure_for_60_seconds() {
        let (guesses, runs, rt) = (Arc::new(Guesses::default()), Runs::default(), Handle::current());
        let k = key("r", false, 1);
        let failed: Answer = Err("Guessing took too long".into());
        assert_eq!(guesses.ask(&rt, "p", k.clone(), runs.run(failed.clone())).await, failed);
        tokio::time::advance(Duration::from_secs(59)).await;
        let review = Ok(vec![guess("Review")]);
        assert_eq!(guesses.ask(&rt, "p", k.clone(), runs.run(review.clone())).await, failed);
        assert_eq!(runs.count(), 1);
        // 60 s after it came, the next ask runs again.
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(guesses.ask(&rt, "p", k.clone(), runs.run(review.clone())).await, review);
        assert_eq!(runs.count(), 2);
        tokio::time::advance(Duration::from_secs(120)).await;
        assert_eq!(guesses.ask(&rt, "p", k, runs.run(Ok(Vec::new()))).await, review);
        assert_eq!(runs.count(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn rail_181_keeps_100_a_board_the_oldest_dropped_first() {
        let (guesses, runs, rt) = (Arc::new(Guesses::default()), Runs::default(), Handle::current());
        let answer = |i: u64| Ok(vec![guess(&format!("Guess {i}"))]);
        for i in 0..=100 {
            guesses
                .ask(&rt, "p", key("r", false, i), runs.run(answer(i)))
                .await
                .unwrap();
        }
        assert_eq!(runs.count(), 101);
        // The first went; the second is kept.
        assert_eq!(
            guesses.ask(&rt, "p", key("r", false, 1), runs.run(answer(0))).await,
            answer(1)
        );
        assert_eq!(runs.count(), 101);
        assert_eq!(
            guesses.ask(&rt, "p", key("r", false, 0), runs.run(answer(0))).await,
            answer(0)
        );
        assert_eq!(runs.count(), 102);
        // Another board's are its own.
        guesses
            .ask(&rt, "q", key("r", false, 1), runs.run(answer(7)))
            .await
            .unwrap();
        assert_eq!(runs.count(), 103);
    }

    #[tokio::test(start_paused = true)]
    async fn rail_179_an_answer_nobody_waits_for_is_kept() {
        let (guesses, runs, rt) = (Arc::new(Guesses::default()), Runs::default(), Handle::current());
        let review = Ok(vec![guess("Review")]);
        let k = key("r", true, 1);
        // The menu that asked goes before the answer comes.
        let asked = tokio::spawn({
            let (guesses, run, rt, k) = (Arc::clone(&guesses), runs.run(review.clone()), rt.clone(), k.clone());
            async move { guesses.ask(&rt, "p", k, run).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        asked.abort();
        assert!(asked.await.unwrap_err().is_cancelled());
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(guesses.ask(&rt, "p", k, runs.run(Ok(Vec::new()))).await, review);
        assert_eq!(runs.count(), 1);
    }
}
