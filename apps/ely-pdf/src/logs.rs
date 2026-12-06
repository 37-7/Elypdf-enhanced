//! A detailed log of what the reader does, for finding out what went wrong.
//!
//! It is off until asked for, and writes beside the app's own log. Nothing
//! here touches the log every Ely app shares.

use std::{
    fs::{File, OpenOptions},
    io::Write as _,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

use ely_gpui_component::primitives::Severity;
use ely_office::{Closing as _, Tabs as _};
use ely_platform::AppId;
use gpui::TaskExt as _;

struct State {
    on: bool,
    file: Option<File>,
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(State { on: false, file: None }))
}

/// Where the detailed log is written.
pub fn path() -> Option<PathBuf> {
    ely_platform::data_dir(AppId::Pdf).ok().map(|dir| dir.join("ely-pdf-verbose.log"))
}

/// Whether the detailed log is on.
pub fn on() -> bool {
    state().lock().map(|state| state.on).unwrap_or(false)
}

/// Turns the detailed log on or off; `Err` says why it could not start.
pub fn set(on: bool) -> std::io::Result<()> {
    let mut state = state().lock().map_err(|_| std::io::Error::other("the log lock is poisoned"))?;
    if !on {
        state.on = false;
        state.file = None;
        return Ok(());
    }
    if state.file.is_some() {
        state.on = true;
        return Ok(());
    }
    let path = path().ok_or_else(|| std::io::Error::other("no data folder"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    writeln!(file, "===== detailed log, {} =====", stamp())?;
    state.on = true;
    state.file = Some(file);
    Ok(())
}

/// Writes one line, when the detailed log is on.
pub fn note(what: &str) {
    let Ok(mut state) = state().lock() else {
        return;
    };
    if !state.on {
        return;
    }
    let Some(file) = state.file.as_mut() else {
        return;
    };
    let _ = writeln!(file, "{} {what}", stamp());
}

/// A local time to the millisecond.
fn stamp() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let seconds = i64::try_from(now.as_secs()).unwrap_or_default();
    let local = jiff::Timestamp::from_second(seconds)
        .map(|at| at.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|_| seconds.to_string());
    format!("{local}.{:03}", now.subsec_millis())
}

impl crate::viewer::Viewer {
    /// Turns the detailed log on or off, and says which.
    pub fn toggle_verbose_log(&mut self, cx: &mut gpui::Context<Self>) {
        let now = !on();
        match set(now) {
            Ok(()) => {
                note(if now { "log: turned on" } else { "log: turned off" });
                let text = Self::text(cx, if now { "pdf.log.started" } else { "pdf.log.stopped" }, &[]);
                self.toast(text, Severity::Info, cx);
            }
            Err(error) => {
                log::error!("pdf: the detailed log did not start ({:?})", error.kind());
                let text = Self::text(cx, "pdf.log.failed", &[("error", &crate::reason::reason(cx, &error))]);
                self.toast(text, Severity::Danger, cx);
            }
        }
        cx.notify();
    }

    /// Writes a copy of the detailed log where the reader asks.
    pub fn export_verbose_log(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(from) = path() else {
            let text = Self::text(cx, "pdf.log.failed", &[("error", "no data folder")]);
            return self.toast(text, Severity::Danger, cx);
        };
        let dir = from.parent().map(PathBuf::from).unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&dir, Some("ely-pdf-verbose.log"));
        cx.spawn(async move |this, cx| {
            let chosen = match chosen.await {
                Ok(Ok(path)) => Ok(path),
                Ok(Err(error)) => Err(error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            ely_office::in_window(&this, cx, |viewer, _, cx| match chosen {
                Ok(Some(to)) => match std::fs::copy(&from, &to) {
                    Ok(_) => {
                        let text = Self::text(cx, "pdf.log.saved", &[("path", &to.display().to_string())]);
                        viewer.toast(text, Severity::Info, cx);
                    }
                    Err(error) => {
                        log::error!("pdf: the detailed log was not copied ({:?})", error.kind());
                        let text = Self::text(cx, "pdf.log.failed", &[("error", &crate::reason::reason(cx, &error))]);
                        viewer.toast(text, Severity::Danger, cx);
                    }
                },
                Ok(None) => log::info!("pdf: the log panel was cancelled"),
                Err(error) => viewer.panel_failed(&error, cx),
            })
        })
        .detach_and_log_err(cx);
    }
}
