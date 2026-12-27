//! One checker per application, not one per RDP connection/window.
pub(super) mod feed;
pub(super) mod install;
mod signing;
#[cfg(test)]
mod tests;
use crate::{App, Job, Message, Task};
use feed::{Failure, Release};
use serde::{Deserialize, Serialize};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tempfile::TempDir;

pub use crate::identity::VERSION;

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Beta,
}
impl Channel {
    fn id(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        }
    }
}
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub channel: Channel,
    pub automatic: bool,
    pub download: bool,
    pub on_exit: bool,
    pub github: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            channel: Channel::Stable,
            automatic: true,
            download: true,
            on_exit: true,
            github: true,
        }
    }
}
#[derive(Clone)]
pub enum Action {
    Open,
    Back,
    Auto,
    DownloadPref,
    OnExit,
    GitHub,
    Channel(Channel),
    Tick,
    Check,
    Download,
    Discard,
    #[cfg(target_os = "macos")]
    ManualDownload,
    Checked(u64, Result<Option<Release>, Failure>),
    Staged(u64, Result<(Release, Arc<TempDir>), Failure>),
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    Current,
    Available,
    Downloading,
    Ready,
    Error(Failure),
    PreviousFailed,
}
impl State {
    fn busy(self) -> bool {
        matches!(self, Self::Checking | Self::Downloading)
    }
}
#[derive(Default)]
pub struct Updates {
    pub open: bool,
    pub state: State,
    pub release: Option<Release>,
    pub last: Option<Instant>,
    generation: u64,
    package: Option<Arc<TempDir>>,
}
impl Updates {
    fn invalidate(&mut self) {
        self.generation += 1;
        self.state = State::Idle;
        self.release = None;
        self.package = None;
        self.last = None;
    }
    pub fn badge(&self) -> bool {
        matches!(
            self.state,
            State::Available
                | State::Downloading
                | State::Ready
                | State::PreviousFailed
                | State::Error(Failure::Signature)
        )
    }
}
impl App {
    pub fn start_updates(&mut self) -> Job {
        if !install::enabled() {
            return Task::none();
        }
        if install::failed() {
            self.updates.state = State::PreviousFailed;
            return Task::none();
        }
        self.update_action(Action::Tick)
    }
    pub fn update_action(&mut self, action: Action) -> Job {
        use Action::*;
        let cfg = self.prefs.updates;
        let u = &mut self.updates;
        match action {
            Open => {
                if !self.settings {
                    let _ = self.route(Message::Settings);
                }
                if self.settings {
                    self.updates.open = true
                }
            }
            Back => u.open = false,
            Auto | DownloadPref | OnExit | GitHub | Channel(_) => {
                let p = &mut self.prefs.updates;
                match action {
                    Auto => p.automatic = !p.automatic,
                    DownloadPref => p.download = !p.download,
                    OnExit => p.on_exit = !p.on_exit,
                    GitHub => {
                        p.github = !p.github;
                        u.invalidate()
                    }
                    Channel(value) if value != p.channel => {
                        p.channel = value;
                        u.invalidate()
                    }
                    _ => return Task::none(),
                }
                let p = *p;
                self.prefs_error = self.prefs.save().is_err();
                if self.prefs_error {
                    self.prefs.updates = cfg;
                    return Task::none();
                }
                for child in self.windows.values_mut() {
                    child.prefs.updates = p;
                }
                if (!cfg.automatic && p.automatic) || matches!(action, Channel(_) | GitHub) {
                    return self.update_action(Tick);
                }
            }
            Check | Tick => {
                if !install::enabled() || u.state.busy() || u.package.is_some() {
                    return Task::none();
                }
                if matches!(action, Tick)
                    && (!cfg.automatic
                        || matches!(u.state, State::Available | State::PreviousFailed)
                        || u.last
                            .is_some_and(|t| t.elapsed() < Duration::from_secs(6 * 3600)))
                {
                    return Task::none();
                }
                u.invalidate();
                let id = u.generation;
                u.state = State::Checking;
                return Task::perform(feed::check(cfg.channel, cfg.github), move |r| {
                    Message::Updates(Checked(id, r))
                });
            }
            Checked(id, result) if id == u.generation && u.state == State::Checking => {
                u.last = Some(Instant::now());
                match result {
                    Err(e) => u.state = State::Error(e),
                    Ok(None) => u.state = State::Current,
                    Ok(Some(r)) => {
                        u.state = State::Available;
                        u.release = Some(r);
                        if cfg.download {
                            return self.update_action(Download);
                        }
                    }
                }
            }
            Download if u.state == State::Available => {
                let Some(r) = u.release.clone() else {
                    return Task::none();
                };
                let id = u.generation;
                u.state = State::Downloading;
                return Task::perform(
                    async move {
                        let dir = tempfile::Builder::new()
                            .prefix("zrc-package-")
                            .tempdir()
                            .map_err(|_| Failure::Disk)?;
                        let release = feed::stage(r, cfg.github, dir.path()).await?;
                        Ok((release, Arc::new(dir)))
                    },
                    move |r| Message::Updates(Staged(id, r)),
                );
            }
            Staged(id, result) if id == u.generation && u.state == State::Downloading => {
                match result {
                    Err(e) => {
                        u.state = State::Error(e);
                        u.release = None
                    }
                    Ok((r, dir)) => {
                        u.release = Some(r);
                        u.state = State::Ready;
                        u.package = Some(dir)
                    }
                }
            }
            Discard => u.invalidate(),
            #[cfg(target_os = "macos")]
            ManualDownload if u.state == State::PreviousFailed => {
                // Only open a built-in distribution page after an explicit click.
                let url = if cfg.github && cfg.channel == self::Channel::Stable {
                    concat!(env!("CARGO_PKG_REPOSITORY"), "/releases")
                } else {
                    concat!("https://dizt.zro.li/p/", env!("ZRC_DIZT"))
                };
                if let Ok(mut child) = std::process::Command::new("/usr/bin/open").arg(url).spawn()
                {
                    std::thread::spawn(move || {
                        let _ = child.wait();
                    });
                } else {
                    u.state = State::Error(Failure::Disk);
                }
            }
            _ => {}
        }
        Task::none()
    }

    // Called only from the two normal main-window exit paths. No network
    // callback, timer, child window, or RDP event can request a shutdown.
    pub fn finish_updates(&mut self) {
        if self.detached
            || !self.prefs.updates.on_exit
            || self.all_tabs().any(|t| t.error.is_none())
        {
            return;
        }
        if let Some(r) = self.updates.release.as_ref()
            && let Some(dir) = self.updates.package.take()
            && let Some(dir) = Arc::into_inner(dir)
            && install::queue(dir, r).is_err()
        {
            install::record_failure()
        }
    }
}
