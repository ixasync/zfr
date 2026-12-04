use std::io::{self, IsTerminal, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

static MODEL_TOKENS: AtomicU64 = AtomicU64::new(0);
static MODEL_NANOS: AtomicU64 = AtomicU64::new(0);

pub fn record_model_tokens(tokens: u64, elapsed: Duration) {
    let nanos = elapsed.as_nanos().min(u128::from(u64::MAX)) as u64;
    MODEL_NANOS.fetch_add(nanos, Ordering::Relaxed);
    MODEL_TOKENS.fetch_add(tokens, Ordering::Relaxed);
}

fn token_speed(activity: Activity) -> String {
    if !matches!(activity, Activity::Thinking) {
        return String::new();
    }
    let nanos = MODEL_NANOS.load(Ordering::Relaxed);
    let tokens = MODEL_TOKENS.load(Ordering::Relaxed);
    if nanos == 0 {
        return "; tokens/s: pending".to_owned();
    }
    let rate = tokens as f64 * 1_000_000_000.0 / nanos as f64;
    format!("; {rate:.1} tokens/s")
}

#[derive(Clone, Copy)]
pub enum Activity {
    Thinking,
    Running,
}

impl Activity {
    fn label(self) -> &'static str {
        match self {
            Self::Thinking => "Thinking",
            Self::Running => "Running",
        }
    }
}

/// Report elapsed time while an operation runs on the calling thread.
pub fn report<T, E>(
    stage: &str,
    activity: Activity,
    operation: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let started = Instant::now();
    let interval = if io::stderr().is_terminal() { 5 } else { 30 };
    if matches!(activity, Activity::Thinking) {
        MODEL_TOKENS.store(0, Ordering::Relaxed);
        MODEL_NANOS.store(0, Ordering::Relaxed);
    }
    let _ = writeln!(
        io::stderr(),
        "{stage}: {}...{}",
        activity.label(),
        token_speed(activity)
    );
    thread::scope(|scope| {
        let (finished, waiting) = mpsc::channel::<()>();
        scope.spawn(move || {
            while let Err(RecvTimeoutError::Timeout) =
                waiting.recv_timeout(Duration::from_secs(interval))
            {
                let _ = writeln!(
                    io::stderr(),
                    "{stage}: {}... {}s elapsed{}",
                    activity.label(),
                    started.elapsed().as_secs(),
                    token_speed(activity)
                );
            }
        });
        let result = operation();
        drop(finished);
        result
    })
    .inspect(|_| {
        let _ = writeln!(
            io::stderr(),
            "{stage} completed in {:.1}s{}.",
            started.elapsed().as_secs_f32(),
            token_speed(activity)
        );
    })
}
