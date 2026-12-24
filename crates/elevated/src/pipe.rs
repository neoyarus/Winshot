//! A local-only, single-instance pipe owned by the desktop app. All I/O is
//! cancellable, including a stalled handshake or a peer that stops reading.
use crate::{
    identity::{Identity, Peer, check, wide},
    wire::MAX_FRAME,
};
use anyhow::{Context, Result, bail, ensure};
use crossbeam_channel::{Receiver, bounded, select};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::*,
    System::{IO::*, Pipes::*, Threading::*},
};

pub(crate) type Deadline = Option<Instant>;
pub(crate) fn handshake() -> Deadline {
    Some(Instant::now() + Duration::from_secs(20))
}
fn event() -> Result<OwnedHandle> {
    let handle = unsafe { CreateEventW(null(), 1, 0, null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

#[derive(Clone)]
pub(crate) struct Stop(Arc<OwnedHandle>);
impl Stop {
    pub fn new() -> Result<Self> {
        Ok(Self(Arc::new(event()?)))
    }
    pub fn cancel(&self) {
        unsafe {
            SetEvent(self.0.as_raw_handle());
        }
    }
    pub fn cancelled(&self) -> bool {
        self.wait(0)
    }
    pub fn wait(&self, ms: u32) -> bool {
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), ms) != WAIT_TIMEOUT }
    }
}

pub(crate) struct Pipe {
    handle: OwnedHandle,
    stop: Stop,
    pub peer: Option<Peer>,
    server: bool,
}
impl Pipe {
    pub fn listen(me: &Identity, stop: Stop) -> Result<Self> {
        Self::create(&me.pipe_name(), &me.sid, stop)
    }
    fn create(name: &str, sid: &str, stop: Stop) -> Result<Self> {
        let security = wide(format!("D:P(A;;GA;;;SY)(A;;GA;;;{sid})"));
        let name = wide(name);
        unsafe {
            let mut descriptor = null_mut();
            check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
                security.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            ))?;
            let attrs = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let raw = CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                65536,
                65536,
                0,
                &attrs,
            );
            let error = io::Error::last_os_error();
            LocalFree(descriptor);
            if raw == INVALID_HANDLE_VALUE {
                return Err(error).context("Cannot create the Winshot administrator pipe");
            }
            Ok(Self {
                handle: OwnedHandle::from_raw_handle(raw),
                stop,
                peer: None,
                server: true,
            })
        }
    }
    pub fn connect(me: &Identity, stop: Stop) -> Result<Self> {
        Self::open(&me.pipe_name(), stop)
    }
    fn open(name: &str, stop: Stop) -> Result<Self> {
        // The high-integrity client never lends its token to a pipe server.
        unsafe {
            let raw = CreateFileW(
                wide(name).as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS | FILE_FLAG_OVERLAPPED,
                null_mut(),
            );
            if raw == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error()).context("Cannot connect to Winshot");
            }
            Ok(Self {
                handle: OwnedHandle::from_raw_handle(raw),
                stop,
                peer: None,
                server: false,
            })
        }
    }
    pub fn accept(&self, until: Deadline) -> Result<()> {
        match self.io(until, |file, op| unsafe { ConnectNamedPipe(file, op) }) {
            // The peer may have opened the pipe before ConnectNamedPipe.
            // In this case Windows did not start an overlapped operation.
            Err(err)
                if err
                    .downcast_ref::<io::Error>()
                    .and_then(io::Error::raw_os_error)
                    == Some(ERROR_PIPE_CONNECTED as i32) =>
            {
                Ok(())
            }
            result => result.map(|_| ()),
        }
    }
    pub fn peer_pid(&self) -> Result<u32> {
        let mut pid = 0;
        unsafe {
            check(if self.server {
                GetNamedPipeClientProcessId(self.handle.as_raw_handle(), &mut pid)
            } else {
                GetNamedPipeServerProcessId(self.handle.as_raw_handle(), &mut pid)
            })?;
        }
        ensure!(pid != 0, "Missing peer process ID");
        Ok(pid)
    }
    // The initiating call and the completion wait share the same stack
    // frame. Never release the OVERLAPPED or the buffer until the kernel
    // has finished with both, even after CancelIoEx.
    fn io(
        &self,
        until: Deadline,
        operation: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
    ) -> Result<usize> {
        ensure!(!self.stop.cancelled(), "Administrator connection stopped");
        let done = event()?;
        let mut op = OVERLAPPED {
            hEvent: done.as_raw_handle(),
            ..Default::default()
        };
        let file = self.handle.as_raw_handle();
        let mut count = 0;
        let mut events = [
            self.stop.0.as_raw_handle(),
            done.as_raw_handle(),
            null_mut(),
        ];
        let mut len = 2;
        if !self.server
            && let Some(app) = &self.peer
        {
            events[2] = app.handle();
            len += 1;
        }
        let timeout = until.map_or(INFINITE, |d| {
            d.saturating_duration_since(Instant::now())
                .as_millis()
                .min((INFINITE - 1) as u128) as u32
        });
        ensure!(timeout != 0, "Administrator connection timed out");
        unsafe {
            if operation(file, &mut op) == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                    return Err(error.into());
                }
                let wait = WaitForMultipleObjects(len, events.as_ptr(), 0, timeout);
                if wait != WAIT_OBJECT_0 + 1 {
                    CancelIoEx(file, &op);
                    GetOverlappedResult(file, &op, &mut count, 1);
                    if wait == WAIT_TIMEOUT {
                        bail!("Administrator connection timed out")
                    }
                    bail!("Administrator connection closed");
                }
            }
            check(GetOverlappedResult(file, &op, &mut count, 0))?;
        }
        Ok(count as usize)
    }
    fn read_exact(&self, mut data: &mut [u8], until: Deadline) -> Result<()> {
        while !data.is_empty() {
            let n = self.io(until, |file, op| unsafe {
                ReadFile(file, data.as_mut_ptr(), data.len() as u32, null_mut(), op)
            })?;
            ensure!(n > 0, "Administrator connection ended unexpectedly");
            data = &mut data[n..];
        }
        Ok(())
    }
    fn write_all(&self, mut data: &[u8], until: Deadline) -> Result<()> {
        while !data.is_empty() {
            let n = self.io(until, |file, op| unsafe {
                WriteFile(file, data.as_ptr(), data.len() as u32, null_mut(), op)
            })?;
            ensure!(n > 0, "Administrator connection ended unexpectedly");
            data = &data[n..];
        }
        Ok(())
    }
    pub fn read_frame(&self, limit: usize, until: Deadline) -> Result<Vec<u8>> {
        let mut header = [0; 4];
        self.read_exact(&mut header, until)?;
        let len = u32::from_le_bytes(header) as usize;
        ensure!(
            len > 0 && len <= limit,
            "Invalid administrator frame length"
        );
        let mut bytes = vec![0; len];
        self.read_exact(&mut bytes, until)?;
        Ok(bytes)
    }
    pub fn write_frame(&self, bytes: &[u8], limit: usize, until: Deadline) -> Result<()> {
        ensure!(
            !bytes.is_empty() && bytes.len() <= limit,
            "Invalid administrator frame length"
        );
        self.write_all(&(bytes.len() as u32).to_le_bytes(), until)?;
        self.write_all(bytes, until)
    }
    pub fn read<T: DeserializeOwned>(&self, until: Deadline) -> Result<T> {
        Ok(serde_json::from_slice(&self.read_frame(MAX_FRAME, until)?)?)
    }
    pub fn write<T: Serialize>(&self, message: &T, until: Deadline) -> Result<()> {
        self.write_frame(&serde_json::to_vec(message)?, MAX_FRAME, until)
    }
    /// Keep writes, hook callbacks, and reads off one another's threads.
    /// Idle sessions block on kernel events and have no polling timer.
    pub fn run<In: DeserializeOwned, Out: Serialize + Send>(
        &self,
        out: Receiver<Out>,
        mut receive: impl FnMut(In) -> Result<()>,
    ) -> Result<()> {
        std::thread::scope(|scope| {
            let (end, ended) = bounded::<()>(1);
            let writer = scope.spawn(move || {
                loop {
                    select! {
                        recv(ended) -> _ => return,
                        recv(out) -> msg => {
                            let until = Some(Instant::now() + Duration::from_secs(3));
                            if let Ok(msg) = msg && self.write(&msg, until).is_ok() {
                                continue;
                            }
                            self.stop.cancel();
                            return;
                        }
                    }
                }
            });
            let result = loop {
                if let Err(e) = self.read(None).and_then(&mut receive) {
                    break Err(e);
                }
            };
            self.stop.cancel();
            drop(end);
            let _ = writer.join();
            result
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::wire::{Hello, MAX_MANIFEST, VERSION};
    use std::{
        sync::atomic::{AtomicU32, Ordering},
        thread,
    };
    fn listening() -> (String, Pipe) {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let name = format!(
            r"\\.\pipe\WinshotRust.test.{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let user = Identity::current().unwrap();
        let server = Pipe::create(&name, &user.sid, Stop::new().unwrap()).unwrap();
        assert!(Pipe::create(&name, &user.sid, Stop::new().unwrap()).is_err());
        (name, server)
    }
    pub(crate) fn pair() -> (Pipe, Pipe) {
        let (name, server) = listening();
        let peer = Pipe::open(&name, Stop::new().unwrap()).unwrap();
        server.accept(handshake()).unwrap();
        (server, peer)
    }
    #[test]
    fn waiting_for_the_helper_can_complete_or_be_cancelled() {
        let (name, server) = listening();
        thread::scope(|s| {
            let accept = s.spawn(|| server.accept(handshake()));
            thread::sleep(Duration::from_millis(15));
            let _peer = Pipe::open(&name, Stop::new().unwrap()).unwrap();
            accept.join().unwrap().unwrap();
            assert_eq!(server.peer_pid().unwrap(), std::process::id());
        });
        let (_, server) = listening();
        thread::scope(|s| {
            let accept = s.spawn(|| server.accept(handshake()));
            thread::sleep(Duration::from_millis(15));
            server.stop.cancel();
            assert!(accept.join().unwrap().is_err());
        });
    }
    #[test]
    fn local_framing_checks_pid_and_transfers_larger_than_a_pipe_buffer() {
        let (server, peer) = pair();
        assert_eq!(server.peer_pid().unwrap(), std::process::id());
        assert_eq!(peer.peer_pid().unwrap(), std::process::id());
        thread::scope(|s| {
            s.spawn(|| {
                server
                    .write(&Hello { version: VERSION }, handshake())
                    .unwrap();
                server
                    .write_frame(&vec![0x4a; MAX_MANIFEST], MAX_MANIFEST, handshake())
                    .unwrap();
                assert_eq!(server.read::<u32>(handshake()).unwrap(), 42);
            });
            assert_eq!(peer.read::<Hello>(handshake()).unwrap().version, VERSION);
            let bytes = peer.read_frame(MAX_MANIFEST, handshake()).unwrap();
            assert_eq!(bytes.len(), MAX_MANIFEST);
            assert!(bytes.iter().all(|x| *x == 0x4a));
            peer.write(&42, handshake()).unwrap();
        });
    }
    #[test]
    fn rejects_empty_oversized_truncated_or_malformed_frames() {
        for header in [0u32, MAX_FRAME as u32 + 1, u32::MAX] {
            let (server, peer) = pair();
            peer.write_all(&header.to_le_bytes(), handshake()).unwrap();
            assert!(server.read::<Hello>(handshake()).is_err());
        }
        let (server, peer) = pair();
        peer.write_frame(&[255, 254], MAX_FRAME, handshake())
            .unwrap();
        assert!(server.read::<Hello>(handshake()).is_err());
        peer.write_all(&[2, 0, 0, 0, 1], handshake()).unwrap();
        drop(peer);
        assert!(server.read::<Hello>(handshake()).is_err());
    }
    #[test]
    fn timeout_and_cancellation_drain_pending_io() {
        let (server, _peer) = pair();
        let soon = Some(Instant::now() + Duration::from_millis(15));
        assert!(server.read::<Hello>(soon).is_err());
        thread::scope(|s| {
            let pending = s.spawn(|| server.read::<Hello>(handshake()));
            std::thread::sleep(Duration::from_millis(15));
            server.stop.cancel();
            assert!(pending.join().unwrap().is_err());
        });
    }
}
