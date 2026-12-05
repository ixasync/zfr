use std::io::{self, IsTerminal, Write};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

static MODEL_TOKENS: AtomicU64 = AtomicU64::new(0);
static MODEL_NANOS: AtomicU64 = AtomicU64::new(0);
static MODEL_PHASE: AtomicU8 = AtomicU8::new(0);
static PREFILL_DONE: AtomicU64 = AtomicU64::new(0);
static PREFILL_TOTAL: AtomicU64 = AtomicU64::new(0);
static PREFILL_NANOS: AtomicU64 = AtomicU64::new(0);

pub fn model_loading(blas: &str, quantized_simd: &str, max_tokens: usize) {
    MODEL_PHASE.store(1, Ordering::Relaxed);
    let _ = writeln!(
        io::stderr(),
        "Model compute: BLAS={blas}; quantized SIMD={quantized_simd}; max_tokens={max_tokens}"
    );
}

pub fn begin_prefill(tokens: usize) {
    PREFILL_DONE.store(0, Ordering::Relaxed);
    PREFILL_TOTAL.store(tokens as u64, Ordering::Relaxed);
    PREFILL_NANOS.store(0, Ordering::Relaxed);
    MODEL_PHASE.store(2, Ordering::Relaxed);
}

pub fn record_prefill_chunk(tokens: usize, elapsed: Duration) {
    let nanos = elapsed.as_nanos().min(u128::from(u64::MAX)) as u64;
    PREFILL_NANOS.fetch_add(nanos, Ordering::Relaxed);
    PREFILL_DONE.fetch_add(tokens as u64, Ordering::Relaxed);
}

pub fn begin_generation() {
    MODEL_PHASE.store(3, Ordering::Relaxed);
}

pub fn record_model_tokens(tokens: u64, elapsed: Duration) {
    let nanos = elapsed.as_nanos().min(u128::from(u64::MAX)) as u64;
    MODEL_NANOS.fetch_add(nanos, Ordering::Relaxed);
    MODEL_TOKENS.fetch_add(tokens, Ordering::Relaxed);
}

fn model_status(activity: Activity) -> String {
    if !matches!(activity, Activity::Thinking) {
        return String::new();
    }
    match MODEL_PHASE.load(Ordering::Relaxed) {
        1 => " (loading model)".to_owned(),
        2 => {
            let done = PREFILL_DONE.load(Ordering::Relaxed);
            let total = PREFILL_TOTAL.load(Ordering::Relaxed);
            let nanos = PREFILL_NANOS.load(Ordering::Relaxed);
            if nanos == 0 {
                format!(" (prefill {done}/{total} tokens)")
            } else {
                let rate = done as f64 * 1_000_000_000.0 / nanos as f64;
                format!(" (prefill {done}/{total} tokens, {rate:.1} input tokens/s)")
            }
        }
        3 => {
            let nanos = MODEL_NANOS.load(Ordering::Relaxed);
            let tokens = MODEL_TOKENS.load(Ordering::Relaxed);
            if nanos == 0 {
                " (generating; output rate pending)".to_owned()
            } else {
                let rate = tokens as f64 * 1_000_000_000.0 / nanos as f64;
                format!(" (generating at {rate:.1} output tokens/s)")
            }
        }
        _ => " (preparing)".to_owned(),
    }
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
        MODEL_PHASE.store(0, Ordering::Relaxed);
    }
    let _ = writeln!(
        io::stderr(),
        "{stage}: {}{}...",
        activity.label(),
        model_status(activity)
    );
    thread::scope(|scope| {
        let (finished, waiting) = mpsc::channel::<()>();
        scope.spawn(move || {
            while let Err(RecvTimeoutError::Timeout) =
                waiting.recv_timeout(Duration::from_secs(interval))
            {
                let _ = writeln!(
                    io::stderr(),
                    "{stage}: {}{}... {}s elapsed",
                    activity.label(),
                    model_status(activity),
                    started.elapsed().as_secs()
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
            model_status(activity)
        );
    })
}
