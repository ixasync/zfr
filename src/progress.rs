use std::io::{self, IsTerminal, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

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
    let _ = writeln!(io::stderr(), "{stage}: {}...", activity.label());
    thread::scope(|scope| {
        let (finished, waiting) = mpsc::channel::<()>();
        scope.spawn(move || {
            while let Err(RecvTimeoutError::Timeout) =
                waiting.recv_timeout(Duration::from_secs(interval))
            {
                let _ = writeln!(
                    io::stderr(),
                    "{stage}: {}... {}s elapsed",
                    activity.label(),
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
