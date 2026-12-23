//! The waiting time before a scan (see `Profile::scan_wait_secs`): the seconds count down before
//! the scanner is asked for anything, so its panel stays free meanwhile. Pressing Scan again
//! starts at once.

use std::sync::Mutex;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::Instant;

/// A press this soon after the one before belongs to it: a double click, or a key held down.
const SAME_PRESS: Duration = Duration::from_millis(700);

/// How a countdown ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The time is over or Scan was pressed again: scan now.
    Scan,
    /// Cancelled, or another scan took over.
    Cancelled,
}

struct Running {
    end: oneshot::Sender<End>,
    /// The last press of Scan.
    pressed: Instant,
}

/// At most one countdown at a time.
#[derive(Default)]
pub struct Countdown(Mutex<Option<Running>>);

impl Countdown {
    fn running(&self) -> std::sync::MutexGuard<'_, Option<Running>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Counts down from `secs`, telling `show` the seconds left. A countdown that runs already
    /// goes on; the new one is cancelled.
    pub async fn run(&self, secs: u16, show: impl Fn(u16)) -> End {
        let (end, mut ended) = oneshot::channel();
        {
            let mut r = self.running();
            if r.is_some() {
                return End::Cancelled;
            }
            *r = Some(Running {
                end,
                pressed: Instant::now(),
            });
        }
        for left in (1..=secs).rev() {
            show(left);
            if let Ok(end) = tokio::time::timeout(Duration::from_secs(1), &mut ended).await {
                return end.unwrap_or(End::Cancelled);
            }
        }
        // cancelled just as the time ran out: `end` took the entry already
        match self.running().take() {
            Some(_) => End::Scan,
            None => ended.try_recv().unwrap_or(End::Cancelled),
        }
    }

    /// Scan was pressed: `true` when a countdown runs, which this press ends (unless it belongs
    /// to the press before, see [`SAME_PRESS`]).
    pub fn press(&self) -> bool {
        let mut r = self.running();
        let Some(running) = r.as_mut() else {
            return false;
        };
        let before = std::mem::replace(&mut running.pressed, Instant::now());
        if before.elapsed() >= SAME_PRESS
            && let Some(running) = r.take()
        {
            let _ = running.end.send(End::Scan);
        }
        true
    }

    /// Ends the countdown without a scan; nothing when none runs.
    pub fn cancel(&self) {
        if let Some(running) = self.running().take() {
            let _ = running.end.send(End::Cancelled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Starts a countdown of ten seconds; the seconds shown come with its end.
    fn start(c: &Arc<Countdown>) -> tokio::task::JoinHandle<(End, Vec<u16>)> {
        let c = c.clone();
        tokio::spawn(async move {
            let shown = Mutex::new(Vec::new());
            let end = c.run(10, |left| shown.lock().unwrap().push(left)).await;
            (end, shown.into_inner().unwrap())
        })
    }

    async fn after(ms: u64) {
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn it_counts_down_and_then_scans() {
        let c = Arc::new(Countdown::default());
        let began = Instant::now();
        let (end, shown) = start(&c).await.unwrap();
        assert_eq!(end, End::Scan);
        assert_eq!(shown, (1..=10).rev().collect::<Vec<_>>());
        assert_eq!(began.elapsed().as_secs(), 10);
        assert!(!c.press(), "over: the next press is a new scan");
    }

    #[tokio::test(start_paused = true)]
    async fn pressing_again_starts_at_once() {
        let c = Arc::new(Countdown::default());
        let began = Instant::now();
        let run = start(&c);
        after(2500).await;
        assert!(c.press());
        assert_eq!(run.await.unwrap(), (End::Scan, vec![10, 9, 8]));
        assert!(began.elapsed() < Duration::from_secs(3));
    }

    #[tokio::test(start_paused = true)]
    async fn a_double_click_or_a_key_held_down_does_not_skip_the_wait() {
        let c = Arc::new(Countdown::default());
        let run = start(&c);
        for _ in 0..30 {
            after(100).await;
            assert!(c.press(), "it belongs to the countdown");
        }
        assert!(!run.is_finished());
        after(800).await;
        assert!(c.press());
        assert_eq!(run.await.unwrap().0, End::Scan);
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_starts_nothing_and_leaves_room_for_the_next() {
        let c = Arc::new(Countdown::default());
        let run = start(&c);
        after(1500).await;
        assert_eq!(c.run(5, |_| {}).await, End::Cancelled, "only one at a time");
        assert!(!run.is_finished());
        c.cancel();
        assert_eq!(run.await.unwrap(), (End::Cancelled, vec![10, 9]));
        c.cancel();
        assert_eq!(start(&c).await.unwrap().0, End::Scan);
    }
}
