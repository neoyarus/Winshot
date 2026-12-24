//! The tray keeps local shortcuts until the helper authenticates. Only a
//! direct click in Settings can request installation or repair through UAC.
use super::{Host, VERSION};
use crate::preferences::Prefs;
use winshot_elevated::{Client, Status};

const ENABLED: &str = "rustAdminHelperEnabled";

pub struct Admin {
    supported: bool,
    enabled: bool,
    busy: bool,
    connected: bool,
    generation: u64,
    client: Option<Client>,
}

impl Admin {
    pub(super) fn new(prefs: &Prefs, isolated: bool) -> Self {
        let supported = !isolated && winshot_elevated::supported();
        Self {
            supported,
            // A previous WPF installation has a different task and different
            // executable. Its opt-in alone must never authorize the Rust copy.
            enabled: supported && prefs.flag(ENABLED, false),
            busy: false,
            connected: false,
            generation: 0,
            client: None,
        }
    }
    pub fn supported(&self) -> bool {
        self.supported
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn busy(&self) -> bool {
        self.busy
    }
    pub fn connected(&self) -> bool {
        self.connected
    }

    pub(super) fn stop(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.client = None;
        self.busy = false;
        self.connected = false;
    }

    fn finish(&mut self, generation: u64, status: Status) -> Option<Result<(), String>> {
        if generation != self.generation {
            return None;
        }
        self.busy = false;
        self.connected = matches!(status, Status::Connected);
        Some(match status {
            Status::Connected => {
                self.enabled = true;
                Ok(())
            }
            Status::Reconnecting => {
                self.busy = true;
                return None;
            }
            Status::Disconnected(why) => {
                self.client = None;
                Err(why)
            }
        })
    }
}

impl Host {
    pub(super) fn start_administrator_if_enabled(&mut self) {
        if self.admin.enabled() {
            self.connect_administrator(false);
        }
    }

    pub fn set_administrator(&mut self, enabled: bool) {
        if !self.admin.supported() || self.isolated || self.is_quitting() {
            return;
        }
        if enabled {
            if !self.admin.busy() && !self.admin.connected() {
                self.connect_administrator(true);
            }
        } else {
            self.admin.stop();
            self.admin.enabled = false;
            self.prefs.set(ENABLED, false);
            self.refresh();
        }
    }

    fn connect_administrator(&mut self, prompt: bool) {
        self.admin.stop();
        self.admin.busy = true;
        let generation = self.admin.generation;
        let bus = self.bus.clone();
        let work = self.paths.data.join("RustUpdates");
        let launch = Client::begin(work, VERSION, prompt, move |status| {
            bus.send(move |app| {
                if generation == app.admin.generation {
                    let outcome = app.admin.finish(generation, status);
                    app.refresh();
                    if !app.is_quitting()
                        && let Some(outcome) = outcome
                    {
                        match outcome {
                            Ok(()) => app.prefs.set(ENABLED, true),
                            Err(why) if prompt => app.show_error(anyhow::anyhow!(why)),
                            Err(why) => eprintln!("Administrator helper: {why}"),
                        }
                    }
                }
                Ok(())
            });
        });
        match launch {
            Ok(client) => self.admin.client = Some(client),
            Err(error) => {
                self.admin.busy = false;
                if prompt {
                    self.show_error(error);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_sessions_ignore_queued_confirmations() {
        let mut admin = Admin::new(&Prefs::default(), true);
        admin.busy = true;
        let request = admin.generation;
        admin.stop();
        assert!(admin.finish(request, Status::Connected).is_none());
        assert!(!admin.connected() && !admin.enabled() && !admin.busy());
    }

    #[test]
    fn connection_failure_does_not_opt_in_or_forget_previously_granted_consent() {
        let mut admin = Admin::new(&Prefs::default(), true);
        let failed = || Status::Disconnected("declined".into());
        assert!(admin.finish(0, failed()).unwrap().is_err());
        assert!(!admin.enabled() && !admin.busy());
        admin.finish(0, Status::Connected).unwrap().unwrap();
        assert!(admin.connected() && admin.enabled());
        assert!(admin.finish(0, failed()).unwrap().is_err());
        assert!(!admin.connected() && admin.enabled());
    }

    #[test]
    fn a_disabled_reconnecting_session_cannot_enable_itself_again() {
        let mut admin = Admin::new(&Prefs::default(), true);
        let connection = admin.generation;
        admin
            .finish(connection, Status::Connected)
            .unwrap()
            .unwrap();
        assert!(admin.finish(connection, Status::Reconnecting).is_none());
        assert!(admin.busy() && admin.enabled() && !admin.connected());
        admin.stop();
        admin.enabled = false;
        assert!(admin.finish(connection, Status::Connected).is_none());
        assert!(!admin.busy() && !admin.enabled() && !admin.connected());
    }

    #[test]
    fn isolated_sessions_cannot_install_or_connect() {
        let mut prefs = Prefs::default();
        prefs.set(ENABLED, true);
        prefs.set("runAsAdministrator", true);
        let admin = Admin::new(&prefs, true);
        assert!(!admin.supported() && !admin.enabled());
    }
}
