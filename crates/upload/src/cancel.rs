use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate::{Error, Result};

const POLL: Duration = Duration::from_millis(20);

/// Cancels a running operation from another thread. Clones share the same state.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// What can stop one operation: its caller, and for Drive the account it started with.
#[derive(Clone, Default)]
pub(crate) struct Scope {
    pub user: CancelToken,
    pub account: Option<CancelToken>,
}

impl Scope {
    pub fn check(&self) -> Result<()> {
        if self.user.is_cancelled() {
            return Err(Error::Cancelled);
        }
        match &self.account {
            Some(account) if account.is_cancelled() => Err(Error::AccountChanged),
            _ => Ok(()),
        }
    }

    pub fn sleep(&self, duration: Duration) -> Result<()> {
        let end = Instant::now() + duration;
        loop {
            self.check()?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            std::thread::sleep(left.min(POLL));
        }
    }
}

enum Message<T> {
    Progress(f64),
    Done(Result<T>),
}

pub(crate) type Reporter = Arc<dyn Fn(f64) + Send + Sync>;

/// Runs blocking work on its own thread, so cancelling returns at once even while a server is silent.
/// Progress is delivered on the calling thread and never after this returns.
pub(crate) fn run<T: Send + 'static>(
    scope: &Scope,
    progress: &mut dyn FnMut(f64),
    work: impl FnOnce(Reporter) -> Result<T> + Send + 'static,
) -> Result<T> {
    scope.check()?;
    let (sender, receiver) = mpsc::channel();
    let reports: Sender<Message<T>> = sender.clone();
    std::thread::Builder::new()
        .name("winshot-upload".into())
        .spawn(move || {
            let reporter: Reporter = Arc::new(move |value| {
                let _ = reports.send(Message::Progress(value));
            });
            let _ = sender.send(Message::Done(work(reporter)));
        })
        .map_err(Error::System)?;
    loop {
        match receiver.recv_timeout(POLL) {
            Ok(Message::Done(result)) => return result,
            Ok(Message::Progress(value)) => {
                scope.check()?;
                progress(value);
            }
            Err(RecvTimeoutError::Timeout) => scope.check()?,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Error::System(io::Error::other(
                    "The upload stopped unexpectedly",
                )));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_arrives_on_the_calling_thread_before_the_result() {
        let caller = std::thread::current().id();
        let mut seen = Vec::new();
        let result = run(
            &Scope::default(),
            &mut |value| {
                assert_eq!(std::thread::current().id(), caller);
                seen.push(value);
            },
            |report| {
                report(0.5);
                report(1.0);
                Ok(7)
            },
        );
        assert_eq!(result.unwrap(), 7);
        assert_eq!(seen, [0.5, 1.0]);
    }

    #[test]
    fn cancelling_returns_while_the_work_is_still_blocked() {
        let scope = Scope::default();
        let (release, blocked) = mpsc::channel::<()>();
        let user = scope.user.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            user.cancel();
        });
        let result = run(&scope, &mut |_| {}, move |_| {
            let _ = blocked.recv();
            Ok(())
        });
        assert!(matches!(result, Err(Error::Cancelled)));
        canceller.join().unwrap();
        drop(release);
    }

    #[test]
    fn a_panicking_worker_is_an_error() {
        let result: Result<()> = run(&Scope::default(), &mut |_| {}, |_| panic!("fixture"));
        assert!(matches!(result, Err(Error::System(_))));
    }

    #[test]
    fn sleeping_stops_when_the_account_changes() {
        let scope = Scope {
            account: Some(CancelToken::new()),
            ..Scope::default()
        };
        scope.account.as_ref().unwrap().cancel();
        assert!(matches!(
            scope.sleep(Duration::from_secs(60)),
            Err(Error::AccountChanged)
        ));
    }
}
