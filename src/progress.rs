use std::io::{self, IsTerminal, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

/// Report elapsed time while a blocking Git operation runs on the calling thread.
pub fn report<T, E>(
    stage: &str,
    engine: &str,
    operation: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let started = Instant::now();
    let interval = if io::stderr().is_terminal() { 5 } else { 30 };
    let _ = writeln!(io::stderr(), "{stage} ({engine})...");
    thread::scope(|scope| {
        let (finished, waiting) = mpsc::channel::<()>();
        scope.spawn(move || {
            while let Err(RecvTimeoutError::Timeout) =
                waiting.recv_timeout(Duration::from_secs(interval))
            {
                let _ = writeln!(
                    io::stderr(),
                    "{stage} ({engine})... {}s elapsed",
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
            "{stage} completed in {:.1}s.",
            started.elapsed().as_secs_f32()
        );
    })
}
