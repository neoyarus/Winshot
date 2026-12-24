//! Client lifetime belongs to the tray host. Network requests, UAC and
//! Scheduler calls never run on a UI thread. Background retries cannot ask
//! for elevation or repair a task.
use crate::{
    HELPER,
    bridge::{Connection, next},
    identity::{Identity, Peer, installed_path},
    pipe::{Pipe, Stop, handshake},
    setup, task,
    trust::{Installed, Verified},
    wire::{self, Hello, MAX_MANIFEST, Welcome},
};
use anyhow::{Context, Result, bail, ensure};
use crossbeam_channel::bounded;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use winshot_update::{installed_manifest, installed_manifest_path};

#[derive(Debug)]
pub enum Status {
    Connected,
    Reconnecting,
    Disconnected(String),
}

struct Life {
    stopped: Stop,
    attempt: Mutex<Option<Stop>>,
}
impl Life {
    fn prepare(&self) -> Result<Stop> {
        let mut current = self.attempt.lock().unwrap();
        ensure!(
            !self.stopped.cancelled(),
            "Administrator connection cancelled"
        );
        let stop = Stop::new()?;
        if let Some(old) = current.replace(stop.clone()) {
            old.cancel();
        }
        Ok(stop)
    }
    fn cancel(&self) {
        self.stopped.cancel();
        if let Some(stop) = self.attempt.lock().unwrap().take() {
            stop.cancel();
        }
    }
}
pub struct Client(Arc<Life>);
impl Client {
    pub fn begin(
        work: PathBuf,
        version: &'static str,
        prompt: bool,
        notify: impl Fn(Status) + Send + 'static,
    ) -> Result<Self> {
        let life = Arc::new(Life {
            stopped: Stop::new()?,
            attempt: Mutex::new(None),
        });
        let worker = life.clone();
        std::thread::Builder::new()
            .name("winshot administrator".into())
            .spawn(move || {
                if let Err(error) = run(&worker, &work, version, prompt, &notify)
                    && !worker.stopped.cancelled()
                {
                    notify(Status::Disconnected(format!("{error:#}")));
                }
            })?;
        Ok(Self(life))
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

fn run(
    life: &Life,
    work: &Path,
    version: &str,
    prompt: bool,
    notify: &impl Fn(Status),
) -> Result<()> {
    ensure!(
        crate::supported(),
        "This account does not have an administrator token"
    );
    let me = Identity::current()?;
    let app = std::env::current_exe()?;
    ensure!(
        app.with_file_name(HELPER).is_file(),
        "Winshot's administrator helper is missing. Reinstall a signed Rust release."
    );
    let installed = if task::installed(&me, Some(&app))? {
        Installed::read(&installed_path()?).ok()
    } else {
        None
    };
    ensure!(
        installed.is_some() || prompt,
        "The administrator task or its signed helper is missing. Use Retry in Settings to reinstall it."
    );
    let signed = installed_manifest(work, version, true).context(
        "Administrator mode needs the signed manifest for this exact Winshot Rust release. Check the network connection or install a published release.",
    )?;
    let verified = Verified::verify(&app, &signed, Some(version))?;
    if needs_consent(installed.as_ref(), &verified) {
        ensure!(
            prompt,
            "Use Retry in Settings to repair the administrator helper."
        );
        if life.stopped.cancelled() {
            return Ok(());
        }
        setup::install(&me, &app, &installed_manifest_path(work, version)?)?;
    }
    let expected = Installed {
        version: verified.version.clone(),
        sha256: verified.sha256.clone(),
    };
    drop(verified);

    let mut failures = 0;
    let mut updated = false;
    loop {
        let stop = life.prepare()?;
        let started = Instant::now();
        let result = once(&me, &app, &signed, &expected, stop, notify);
        if life.stopped.cancelled() {
            return Ok(());
        }
        match result {
            Ok(Outcome::Replaced) if !updated => {
                updated = true;
                if life.stopped.wait(150) {
                    return Ok(());
                }
                continue;
            }
            Ok(Outcome::Replaced) => bail!("The protected administrator helper did not update"),
            Ok(Outcome::Refused(reason)) => {
                bail!("Winshot's administrator helper refused the connection. {reason}")
            }
            Err(error) => {
                if started.elapsed() >= Duration::from_secs(60) {
                    failures = 0;
                }
                if failures >= 2 {
                    return Err(error);
                }
                notify(Status::Reconnecting);
                failures += 1;
                if life.stopped.wait(if failures == 1 { 1000 } else { 3000 }) {
                    return Ok(());
                }
            }
        }
    }
}

fn needs_consent(installed: Option<&Installed>, bundled: &Verified) -> bool {
    // Automatic upgrades must advance the version. Replacing the same
    // version with different signed bytes is a user-approved repair.
    installed.is_none_or(|installed| {
        installed.version.cmp_precedence(&bundled.version).is_eq()
            && installed.sha256 != bundled.sha256
    })
}

enum Outcome {
    Replaced,
    Refused(String),
}
fn once(
    me: &Identity,
    app: &Path,
    signed: &str,
    expected: &Installed,
    stop: Stop,
    notify: &impl Fn(Status),
) -> Result<Outcome> {
    let mut pipe = Pipe::listen(me, stop.clone())?;
    let protected = Installed::read(&installed_path()?)?;
    task::launch(me, app)?;
    let until = handshake();
    pipe.accept(until)?;
    pipe.peer = Some(Peer::helper(pipe.peer_pid()?, me)?);
    match exchange(&pipe, signed)? {
        Welcome::Updated => return Ok(Outcome::Replaced),
        Welcome::Refused { reason } => return Ok(Outcome::Refused(reason)),
        Welcome::Ready { version, sha256 } => {
            ensure!(
                version == wire::VERSION
                    && sha256 == protected.sha256
                    && protected.compatible(&expected.version, &expected.sha256),
                "The protected administrator helper does not match this release"
            );
        }
    }
    let (out, requests) = bounded(128);
    let connection =
        Connection::publish(next(), stop, out).context("Administrator connection was cancelled")?;
    notify(Status::Connected);
    pipe.run(requests, |event| {
        connection.dispatch(event);
        Ok(())
    })?;
    bail!("Administrator helper closed the connection");
}

pub(crate) fn exchange(pipe: &Pipe, signed: &str) -> Result<Welcome> {
    let until = handshake();
    pipe.write(
        &Hello {
            version: wire::VERSION,
        },
        until,
    )?;
    pipe.write_frame(signed.as_bytes(), MAX_MANIFEST, until)?;
    pipe.read(until)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_missing_or_mismatched_same_version_installs_need_consent() {
        let f = crate::trust::tests::Fixture::new();
        let bundled = f.verified().unwrap();
        assert!(needs_consent(None, &bundled));
        let mut installed = Installed {
            version: bundled.version.clone(),
            sha256: bundled.sha256.clone(),
        };
        assert!(!needs_consent(Some(&installed), &bundled));
        installed.sha256 = "a different signed build".into();
        assert!(needs_consent(Some(&installed), &bundled));
        for other in ["1.1.0", "1.3.0"] {
            installed.version = winshot_update::Version::parse(other).unwrap();
            assert!(!needs_consent(Some(&installed), &bundled));
        }
    }
    #[test]
    fn cancelling_during_retry_prevents_a_late_connection() {
        let life = Arc::new(Life {
            stopped: Stop::new().unwrap(),
            attempt: Mutex::new(None),
        });
        let client = Client(life.clone());
        let previous = life.prepare().unwrap();
        let latest = life.prepare().unwrap();
        assert!(previous.cancelled() && !latest.cancelled());
        drop(client);
        assert!(latest.cancelled() && life.stopped.cancelled());
        assert!(life.prepare().is_err());
    }
}
