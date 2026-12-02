//! WIRE-15, HTTP-34: after an unexpected close, probe `/health` (first after 1.5 s, then every
//! 2 s, counted from the moment the previous probe settled) until the server answers.

use std::future::Future;
use std::time::Duration;

/// When to probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealthSchedule {
    /// Delay before the first probe.
    pub first: Duration,
    /// Delay between a probe settling and the next.
    pub every: Duration,
}

impl Default for HealthSchedule {
    fn default() -> Self {
        HealthSchedule {
            first: Duration::from_millis(1500),
            every: Duration::from_millis(2000),
        }
    }
}

/// Runs `probe` on the schedule until it answers `true`; returns how many probes it took. There
/// is no give-up and no backoff: a healthy `/health` is the only exit (HTTP-34), besides the
/// caller dropping this future.
pub async fn poll<F, Fut>(schedule: HealthSchedule, mut probe: F) -> u32
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    tokio::time::sleep(schedule.first).await;
    let mut n = 0;
    loop {
        n += 1;
        if probe().await {
            return n;
        }
        tokio::time::sleep(schedule.every).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn wire_15_first_probe_at_1500_ms_then_every_2000_ms() {
        let t0 = Instant::now();
        let mut at = Vec::new();
        let n = poll(HealthSchedule::default(), || {
            at.push(t0.elapsed().as_millis());
            let up = at.len() == 4;
            async move { up }
        })
        .await;
        assert_eq!(n, 4);
        assert_eq!(at, [1500, 3500, 5500, 7500]);
    }

    #[tokio::test(start_paused = true)]
    async fn http_34_the_interval_runs_from_when_a_probe_settles() {
        let t0 = Instant::now();
        let mut at = Vec::new();
        poll(HealthSchedule::default(), || {
            at.push(t0.elapsed().as_millis());
            let up = at.len() == 3;
            async move {
                tokio::time::sleep(Duration::from_millis(700)).await; // a slow probe
                up
            }
        })
        .await;
        assert_eq!(at, [1500, 4200, 6900]);
    }
}
