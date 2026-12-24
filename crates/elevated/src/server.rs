//! The elevated process lives for one authenticated app session. It never
//! listens for incoming clients and exits on pipe closure or app exit.
#[cfg(test)]
mod protocol_tests;
use crate::{
    VERSION,
    controls::Controls,
    identity::{Identity, Peer},
    pipe::{Pipe, Stop, handshake},
    protected::Directory,
    task,
    trust::{Installed, Verified},
    wire::{self, Hello, MAX_MANIFEST, Welcome},
};
use anyhow::{Context, Result, ensure};
use crossbeam_channel::bounded;
use std::path::Path;
use winshot_update::{TrustedKeys, Version};

fn authorize(pipe: &Pipe, app: &Path, keys: &TrustedKeys) -> Result<Verified> {
    let until = handshake();
    let hello = pipe.read::<Hello>(until)?;
    ensure!(
        hello.version == wire::VERSION,
        "Incompatible administrator protocol"
    );
    let signed = pipe.read_frame(MAX_MANIFEST, until)?;
    Verified::using(app, std::str::from_utf8(&signed)?, None, keys)
}

fn require_newer(version: &Version, running: &Version) -> Result<()> {
    ensure!(
        version.cmp_precedence(running).is_gt(),
        "Refusing to replace the administrator helper with an older or different build of the same version"
    );
    Ok(())
}
fn upgrade(verified: &mut Verified) -> Result<Option<String>> {
    let dir = Directory::lock(false)?;
    let current = Version::parse(VERSION)?;
    let installed = Installed::read(&dir.exe)?;
    if installed.version != current {
        // Another session replaced the file after this process started.
        return Ok(None);
    }
    if installed.compatible(&verified.version, &verified.sha256) {
        return Ok(Some(installed.sha256));
    }
    require_newer(&verified.version, &current)?;
    // The destination is fixed. Only a newer, verified release bundled
    // beside the pinned Winshot executable can replace the running image.
    dir.install(verified, || Ok(()))?;
    Ok(None)
}

pub(crate) fn serve(me: &Identity, app: &Path) -> Result<()> {
    ensure!(
        me.session != 0 && task::installed(me, Some(app))?,
        "Missing or stale administrator task"
    );
    let stop = Stop::new()?;
    let mut pipe = Pipe::connect(me, stop.clone())?;
    let peer = Peer::app(pipe.peer_pid()?, app, me)?;
    let pid = peer.pid;
    pipe.peer = Some(peer);
    let (events, out) = bounded(128);
    let prepare = || -> Result<_> {
        let mut verified = authorize(&pipe, app, &TrustedKeys::embedded())?;
        let Some(sha256) = upgrade(&mut verified)? else {
            return Ok(None);
        };
        let controls = Controls::start(pid, events, stop)
            .context("Could not start administrator shortcuts")?;
        Ok(Some((verified, controls, sha256)))
    };
    let (verified, controls, sha256) = match prepare() {
        Ok(Some(pair)) => pair,
        Ok(None) => return pipe.write(&Welcome::Updated, handshake()),
        Err(error) => {
            let _ = pipe.write(
                &Welcome::Refused {
                    reason: error.to_string(),
                },
                handshake(),
            );
            return Err(error);
        }
    };
    pipe.write(
        &Welcome::Ready {
            version: wire::VERSION,
            sha256,
        },
        handshake(),
    )?;
    let result = pipe.run(out, |request| controls.submit(request));
    // Release the active hooks and verified file handles before exiting.
    drop(controls);
    drop(verified);
    // A broken pipe is the normal shutdown path, including app updates.
    match result {
        Err(err)
            if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe) =>
        {
            Ok(())
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_newer_signed_releases_may_change_the_protected_image() {
        let v = |text| Version::parse(text).unwrap();
        let current = v("1.2.0");
        require_newer(&v("1.3.0-beta.1"), &current).unwrap();
        for old in ["1.1.0", "1.2.0-rc.1", "1.2.0", "1.2.0+other"] {
            assert!(require_newer(&v(old), &current).is_err());
        }
    }
}
