use std::future::Future;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Local;
use cron::Schedule;

use crate::error::{FindeksError, Result};

const MAX_SLEEP_CHUNK: Duration = Duration::from_secs(60);

const DOW_NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

#[derive(Debug)]
pub struct RunningGuard {
    flag: Arc<AtomicBool>,
}

impl RunningGuard {
    pub fn try_acquire(flag: &Arc<AtomicBool>) -> Option<Self> {
        if flag
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            Some(Self {
                flag: Arc::clone(flag),
            })
        } else {
            None
        }
    }
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::Release);
    }
}

pub fn normalize_cron_expression(expr: &str) -> Result<String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Err(FindeksError::Cron(
            "Cron expression cannot be empty".to_string(),
        ));
    }

    if trimmed.starts_with('@') {
        return Ok(trimmed.to_string());
    }

    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    match parts.len() {
        5 => {
            let dow = normalize_posix_dow(parts[4])?;
            Ok(format!(
                "0 {} {} {} {} {}",
                parts[0], parts[1], parts[2], parts[3], dow
            ))
        }
        6 | 7 => Ok(parts.join(" ")),
        n => Err(FindeksError::Cron(format!(
            "Expected 5, 6, or 7 cron fields (got {n}): '{trimmed}'"
        ))),
    }
}

pub fn parse_schedule(expr: &str) -> Result<Schedule> {
    let normalized = normalize_cron_expression(expr)?;
    Schedule::from_str(&normalized).map_err(|e| {
        FindeksError::Cron(format!(
            "Invalid cron schedule '{expr}' (normalized '{normalized}'): {e}"
        ))
    })
}

async fn await_active_job(active_job: Option<tokio::task::JoinHandle<()>>) {
    if let Some(handle) = active_job {
        tracing::info!("[Scheduler] Waiting for in-flight scheduled job to complete...");
        if let Err(join_err) = handle.await {
            tracing::error!("[Scheduler] In-flight scheduled job panicked: {join_err}");
        }
    }
}

pub async fn run_scheduler<F, Fut, S>(schedule: Schedule, shutdown: S, mut job: F)
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
    S: Future<Output = ()> + Send,
{
    tokio::pin!(shutdown);
    let is_running = Arc::new(AtomicBool::new(false));
    let mut cursor = Local::now();
    let mut active_job: Option<tokio::task::JoinHandle<()>> = None;

    loop {
        let anchor = cursor.max(Local::now());
        let Some(next_dt) = schedule.after(&anchor).next() else {
            tracing::warn!("[Scheduler] Cron schedule has no upcoming occurrences; exiting.");
            await_active_job(active_job.take()).await;
            return;
        };

        loop {
            let now = Local::now();
            if now >= next_dt {
                break;
            }
            let remaining = (next_dt - now).to_std().unwrap_or(Duration::ZERO);
            if remaining.is_zero() {
                break;
            }
            let chunk = remaining.min(MAX_SLEEP_CHUNK);
            tokio::select! {
                biased;
                _ = &mut shutdown => {
                    tracing::info!("[Scheduler] Shutdown signal received; stopping scheduler.");
                    await_active_job(active_job.take()).await;
                    return;
                }
                _ = tokio::time::sleep(chunk) => {}
            }
        }

        let mut shutdown_pending = false;
        tokio::select! {
            biased;
            _ = &mut shutdown => {
                shutdown_pending = true;
            }
            _ = std::future::ready(()) => {}
        }
        if shutdown_pending {
            tracing::info!("[Scheduler] Shutdown signal received; stopping scheduler.");
            await_active_job(active_job.take()).await;
            return;
        }

        cursor = next_dt;

        match RunningGuard::try_acquire(&is_running) {
            Some(guard) => {
                if let Some(prev) = active_job.take() {
                    if let Err(join_err) = prev.await {
                        tracing::error!("[Scheduler] Previous scheduled job panicked: {join_err}");
                    }
                }
                tracing::info!("[Scheduler] Triggering scheduled run at {next_dt}.");
                let fut = job();
                active_job = Some(tokio::spawn(async move {
                    let _guard = guard;
                    fut.await;
                }));
            }
            None => {
                tracing::warn!(
                    "[Scheduler] Previous run is still in progress – skipping this trigger."
                );
            }
        }
    }
}

fn normalize_posix_dow(dow: &str) -> Result<String> {
    let mut out = Vec::new();
    for segment in dow.split(',') {
        if segment.is_empty() {
            return Err(FindeksError::Cron(format!(
                "Empty segment in day-of-week field '{dow}'"
            )));
        }

        let (base, step) = if let Some((lhs, rhs)) = segment.split_once('/') {
            if rhs.contains('/') || rhs.is_empty() {
                return Err(FindeksError::Cron(format!(
                    "Invalid step syntax in day-of-week '{segment}'"
                )));
            }
            let step_val = rhs.parse::<usize>().map_err(|_| {
                FindeksError::Cron(format!("Invalid step value '{rhs}' in '{segment}'"))
            })?;
            if step_val == 0 {
                return Err(FindeksError::Cron(format!(
                    "Step value must be > 0 in '{segment}'"
                )));
            }
            (lhs, Some(step_val))
        } else {
            (segment, None)
        };

        if base == "*" {
            match step {
                Some(s) => out.push(format!("*/{s}")),
                None => out.push("*".to_string()),
            }
            continue;
        }

        if base == "?" {
            if step.is_some() {
                return Err(FindeksError::Cron(format!(
                    "Wildcard '?' cannot have a step in '{segment}'"
                )));
            }
            out.push("?".to_string());
            continue;
        }

        if let Some((start_raw, end_raw)) = base.split_once('-') {
            let a = parse_posix_dow_raw(start_raw)?;
            let b = parse_posix_dow_raw(end_raw)?;
            let start = a % 7;

            if a == 7 && b == 7 {
                out.push(DOW_NAMES[0].to_string());
            } else if b <= 6 && start <= b {
                let range_str = format!("{}-{}", DOW_NAMES[start as usize], DOW_NAMES[b as usize]);
                match step {
                    Some(s) => out.push(format!("{range_str}/{s}")),
                    None => out.push(range_str),
                }
            } else {
                let mut days = Vec::new();
                if b == 7 {
                    let upper = if start == 0 { 6 } else { 7 };
                    for d in start..=upper {
                        days.push(d % 7);
                    }
                } else {
                    let mut cur = start;
                    loop {
                        days.push(cur);
                        if cur == b {
                            break;
                        }
                        cur = (cur + 1) % 7;
                    }
                }
                let step_by = step.unwrap_or(1);
                for d in days.into_iter().step_by(step_by) {
                    out.push(DOW_NAMES[d as usize].to_string());
                }
            }
            continue;
        }

        let single = parse_posix_dow_raw(base)? % 7;
        match step {
            None => out.push(DOW_NAMES[single as usize].to_string()),
            Some(s) => {
                for d in (single..=6).step_by(s) {
                    out.push(DOW_NAMES[d as usize].to_string());
                }
            }
        }
    }

    Ok(out.join(","))
}

fn parse_posix_dow_raw(tok: &str) -> Result<u8> {
    if tok.is_empty() {
        return Err(FindeksError::Cron(
            "Empty day-of-week token in cron expression".to_string(),
        ));
    }

    if tok.chars().all(|c| c.is_ascii_digit()) {
        let num = tok.parse::<u8>().map_err(|_| {
            FindeksError::Cron(format!("Invalid numeric day-of-week '{tok}'"))
        })?;
        if num > 7 {
            return Err(FindeksError::Cron(format!(
                "Numeric day-of-week out of range 0..=7: '{tok}'"
            )));
        }
        return Ok(num);
    }

    match tok.to_ascii_lowercase().as_str() {
        "sun" => Ok(0),
        "mon" => Ok(1),
        "tue" => Ok(2),
        "wed" => Ok(3),
        "thu" => Ok(4),
        "fri" => Ok(5),
        "sat" => Ok(6),
        _ => Err(FindeksError::Cron(format!(
            "Unrecognized day-of-week token '{tok}'"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use chrono::{Datelike, TimeZone, Timelike, Weekday};
    use tokio::sync::Notify;

    use super::*;

    #[test]
    fn normalizes_5_field_posix_cron_expressions() {
        assert_eq!(
            normalize_cron_expression("0 9 * * 2").unwrap(),
            "0 0 9 * * Tue"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 0").unwrap(),
            "0 0 9 * * Sun"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 7").unwrap(),
            "0 0 9 * * Sun"
        );
        assert_eq!(
            normalize_cron_expression("15 10 * * 1,3,5").unwrap(),
            "0 15 10 * * Mon,Wed,Fri"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 1-5").unwrap(),
            "0 0 9 * * Mon-Fri"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * */2").unwrap(),
            "0 0 9 * * */2"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 1-5/2").unwrap(),
            "0 0 9 * * Mon-Fri/2"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 1/2").unwrap(),
            "0 0 9 * * Mon,Wed,Fri"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 5-7").unwrap(),
            "0 0 9 * * Fri,Sat,Sun"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 5-1").unwrap(),
            "0 0 9 * * Fri,Sat,Sun,Mon"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * Mon,Tue").unwrap(),
            "0 0 9 * * Mon,Tue"
        );

        for expr in [
            "0 9 * * 2",
            "0 9 * * 0",
            "0 9 * * 7",
            "15 10 * * 1,3,5",
            "0 9 * * 1-5",
            "0 9 * * */2",
            "0 9 * * 1-5/2",
            "0 9 * * 1/2",
            "0 9 * * 5-7",
            "0 9 * * 5-1",
            "0 9 * * Fri-Sun",
            "0 9 * * Mon,Tue",
        ] {
            parse_schedule(expr).unwrap_or_else(|e| panic!("failed to parse '{expr}': {e}"));
        }
    }

    #[test]
    fn passes_through_6_and_7_field_and_macros() {
        assert_eq!(
            normalize_cron_expression("0 0 9 * * Tue").unwrap(),
            "0 0 9 * * Tue"
        );
        assert_eq!(
            normalize_cron_expression("0 0 9 * * Tue 2026").unwrap(),
            "0 0 9 * * Tue 2026"
        );
        assert_eq!(normalize_cron_expression("@weekly").unwrap(), "@weekly");

        parse_schedule("0 0 9 * * Tue").expect("6-field default");
        parse_schedule("0 0 9 * * Tue 2026").expect("7-field schedule");
        parse_schedule("@weekly").expect("@weekly macro");
        parse_schedule("@daily").expect("@daily macro");
    }

    #[test]
    fn rejects_invalid_cron_expressions() {
        for bad in [
            "",
            "   ",
            "* * *",
            "0 9 * * 8",
            "0 9 * * 1/0",
            "0 9 * * ?/2",
            "0 9 * * Foo",
            "99 9 * * 2",
        ] {
            assert!(
                parse_schedule(bad).is_err(),
                "expected invalid cron error for '{bad}'"
            );
        }
    }

    #[test]
    fn tuesday_9am_schedule_yields_local_tuesday_0900() {
        let sched = parse_schedule("0 9 * * 2").expect("0 9 * * 2");
        let after = Local.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap(); // Tuesday 10:00
        let next = sched.after(&after).next().expect("next occurrence");
        assert_eq!(next.weekday(), Weekday::Tue);
        assert_eq!(next.hour(), 9);
        assert_eq!(next.minute(), 0);
        assert_eq!(next.second(), 0);
        assert_eq!(next.date_naive().to_string(), "2026-12-08");
    }

    #[tokio::test]
    async fn running_guard_prevents_overlap_and_resets_on_panic() {
        let flag = Arc::new(AtomicBool::new(false));
        {
            let g1 = RunningGuard::try_acquire(&flag).expect("first acquire");
            assert!(RunningGuard::try_acquire(&flag).is_none());
            drop(g1);
        }
        assert!(!flag.load(Ordering::Acquire));

        let flag_panic = Arc::clone(&flag);
        let handle = tokio::spawn(async move {
            let _guard = RunningGuard::try_acquire(&flag_panic).expect("acquire before panic");
            panic!("simulated panic inside job");
        });
        assert!(handle.await.is_err());
        assert!(!flag.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn run_scheduler_skips_overlapping_ticks_and_stops_on_shutdown() {
        let sched = parse_schedule("* * * * * *").expect("every-second cron");
        let started = Arc::new(AtomicUsize::new(0));
        let release_first = Arc::new(Notify::new());
        let shutdown = Arc::new(Notify::new());

        let started_job = Arc::clone(&started);
        let release_job = Arc::clone(&release_first);
        let shutdown_rx = Arc::clone(&shutdown);

        let handle = tokio::spawn(async move {
            run_scheduler(
                sched,
                async move { shutdown_rx.notified().await },
                move || {
                    let s = Arc::clone(&started_job);
                    let r = Arc::clone(&release_job);
                    async move {
                        let count = s.fetch_add(1, Ordering::SeqCst);
                        if count == 0 {
                            r.notified().await;
                        }
                    }
                },
            )
            .await;
        });

        // Wait up to 3.5s for the 1st tick to start, then sleep across >=1 more second tick while holding the lock.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
        while started.load(Ordering::SeqCst) == 0 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "first tick did not fire"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Sleep > 1.2s while first job is still blocked; second tick must be skipped.
        tokio::time::sleep(Duration::from_millis(1_300)).await;
        assert_eq!(
            started.load(Ordering::SeqCst),
            1,
            "overlapping tick must be skipped while first run holds guard"
        );

        release_first.notify_waiters();
        shutdown.notify_waiters();
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("scheduler must stop promptly on shutdown")
            .expect("scheduler join ok");
    }

    #[test]
    fn posix_dow_edge_ranges_7_7_and_steps() {
        assert_eq!(
            normalize_cron_expression("0 9 * * 7-7").unwrap(),
            "0 0 9 * * Sun"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 0-0").unwrap(),
            "0 0 9 * * Sun-Sun"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 7-0").unwrap(),
            "0 0 9 * * Sun-Sun"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 0-7").unwrap(),
            "0 0 9 * * Sun,Mon,Tue,Wed,Thu,Fri,Sat"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 6-7").unwrap(),
            "0 0 9 * * Sat,Sun"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 7-5").unwrap(),
            "0 0 9 * * Sun-Fri"
        );
        assert_eq!(
            normalize_cron_expression("0 9 * * 5-1/2").unwrap(),
            "0 0 9 * * Fri,Sun"
        );

        let anchor = Local.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
        for sunday_only in ["0 9 * * 7-7", "0 9 * * 0-0", "0 9 * * 7-0"] {
            let sched = parse_schedule(sunday_only).unwrap();
            let next_two: Vec<_> = sched.after(&anchor).take(2).collect();
            assert_eq!(next_two.len(), 2);
            assert!(next_two.iter().all(|dt| dt.weekday() == Weekday::Sun));
        }

        let every_day = parse_schedule("0 9 * * 0-7").unwrap();
        let next_two: Vec<_> = every_day.after(&anchor).take(2).collect();
        assert_eq!(next_two[0].weekday(), Weekday::Tue);
        assert_eq!(next_two[1].weekday(), Weekday::Wed);

        let weekend = parse_schedule("0 9 * * 6-7").unwrap();
        let wk_two: Vec<_> = weekend.after(&anchor).take(2).collect();
        assert_eq!(wk_two[0].weekday(), Weekday::Sat);
        assert_eq!(wk_two[1].weekday(), Weekday::Sun);

        let fri_sun = parse_schedule("0 9 * * 5-1/2").unwrap();
        let fs_two: Vec<_> = fri_sun.after(&anchor).take(2).collect();
        assert_eq!(fs_two[0].weekday(), Weekday::Fri);
        assert_eq!(fs_two[1].weekday(), Weekday::Sun);
    }

    #[tokio::test]
    async fn run_scheduler_awaits_in_flight_job_before_returning_on_shutdown() {
        let sched = parse_schedule("* * * * * *").expect("every-second cron");
        let job_started = Arc::new(Notify::new());
        let allow_finish = Arc::new(Notify::new());
        let job_completed = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(Notify::new());

        let started_tx = Arc::clone(&job_started);
        let finish_rx = Arc::clone(&allow_finish);
        let completed_flag = Arc::clone(&job_completed);
        let shutdown_rx = Arc::clone(&shutdown);

        let mut sched_handle = tokio::spawn(async move {
            run_scheduler(
                sched,
                async move { shutdown_rx.notified().await },
                move || {
                    let s = Arc::clone(&started_tx);
                    let f = Arc::clone(&finish_rx);
                    let c = Arc::clone(&completed_flag);
                    async move {
                        s.notify_waiters();
                        f.notified().await;
                        c.store(true, Ordering::SeqCst);
                    }
                },
            )
            .await;
        });

        tokio::time::timeout(Duration::from_secs(3), job_started.notified())
            .await
            .expect("scheduled job must start");

        // Trigger shutdown while the spawned job is still in-flight
        shutdown.notify_waiters();

        // Scheduler must NOT return before the in-flight job completes
        assert!(
            tokio::time::timeout(Duration::from_millis(100), &mut sched_handle)
                .await
                .is_err(),
            "run_scheduler must wait for active job instead of orphaning it"
        );
        assert!(!job_completed.load(Ordering::SeqCst));

        allow_finish.notify_waiters();
        tokio::time::timeout(Duration::from_secs(2), sched_handle)
            .await
            .expect("scheduler must finish once active job completes")
            .expect("scheduler join ok");
        assert!(job_completed.load(Ordering::SeqCst));
    }
}
