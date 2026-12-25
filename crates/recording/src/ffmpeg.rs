//! FFmpeg as a child process.
//!
//! Commands are built from argument lists, never through a shell.

use anyhow::{Context, Result, anyhow, bail};
use std::{
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Finds a tool in `WINSHOT_FFMPEG_DIR`, then beside the app, then on the PATH.
fn tool(name: &str) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let app = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let places = [
        std::env::var_os("WINSHOT_FFMPEG_DIR").map(PathBuf::from),
        app.clone(),
        app.map(|p| p.join("ffmpeg")),
    ];
    places
        .into_iter()
        .flatten()
        .map(|directory| directory.join(&file))
        .find(|path| path.is_file())
        .unwrap_or_else(|| name.into())
}

pub fn command(name: &str) -> Command {
    let mut command = Command::new(tool(name));
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

pub fn ffmpeg() -> Command {
    let mut command = command("ffmpeg");
    command.args(["-hide_banner", "-nostdin", "-nostats", "-v", "error"]);
    command
}

/// A running tool. Dropping it ends the process.
pub struct Process {
    child: Child,
    errors: Arc<Mutex<String>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Process {
    pub fn spawn(mut command: Command) -> Result<Self> {
        let name = command.get_program().to_string_lossy().into_owned();
        let mut child = command.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                anyhow!("FFmpeg was not found. Install FFmpeg and make sure {name} is on the PATH.")
            }
            _ => anyhow!("Could not start {name}: {e}"),
        })?;
        let errors = Arc::new(Mutex::new(String::new()));
        let mut pipe = child.stderr.take().context("no error pipe")?;
        let sink = errors.clone();
        // The pipe must be drained, or a chatty process would block on it.
        let reader = std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(count @ 1..) = pipe.read(&mut buffer) {
                let mut text = sink.lock().unwrap();
                if text.len() < 16_384 {
                    text.push_str(&String::from_utf8_lossy(&buffer[..count]));
                }
            }
        });
        Ok(Self {
            child,
            errors,
            reader: Some(reader),
        })
    }

    pub fn stdin(&mut self) -> Result<ChildStdin> {
        self.child.stdin.take().context("no input pipe")
    }

    pub fn stdout(&mut self) -> Result<ChildStdout> {
        self.child.stdout.take().context("no output pipe")
    }

    /// Waits for the process to end, or ends it when `cancel` is set.
    pub fn finish(mut self, cancel: &AtomicBool) -> Result<()> {
        let status = loop {
            if let Some(status) = self.child.try_wait()? {
                break status;
            }
            check(cancel)?;
            std::thread::sleep(Duration::from_millis(8));
        };
        if !status.success() {
            bail!("FFmpeg failed: {}", self.message());
        }
        Ok(())
    }

    /// Ends the process as a crash would and returns its ID. The FFmpeg on the PATH can be a small program that
    /// starts the real one, so this includes child processes.
    #[cfg(test)]
    pub(crate) fn kill(&mut self) -> u32 {
        let id = self.child.id();
        let mut kill = Command::new("taskkill");
        kill.args(["/F", "/T", "/PID", &id.to_string()]);
        assert!(kill.output().unwrap().status.success());
        id
    }

    /// The last thing the process complained about. Waits for it to end.
    pub fn message(&mut self) -> String {
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        let errors = self.errors.lock().unwrap();
        errors
            .trim()
            .lines()
            .last()
            .unwrap_or("no details were given")
            .trim()
            .to_owned()
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The error a cancelled job ends with.
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Cancelled")
    }
}

impl std::error::Error for Cancelled {}

pub fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(Cancelled.into())
    } else {
        Ok(())
    }
}
