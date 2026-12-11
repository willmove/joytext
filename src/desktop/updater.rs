use super::{Editor, Target, i18n::Message as M};
use crate::update::{self, Installation, Prepared, Update};
use cpui::Ui;
use std::{sync::mpsc, thread};

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Update),
    Downloading,
    Prepared(Prepared),
    Failed(String),
}

#[derive(Default)]
pub(super) struct Updater {
    installation: Option<Installation>,
    state: State,
    task: Option<mpsc::Receiver<State>>,
    show_install_error: bool,
}

impl Updater {
    pub(super) fn startup(installation: Option<Installation>, error: Option<String>) -> Self {
        Self {
            installation,
            show_install_error: error.is_some(),
            state: error.map_or(State::Idle, State::Failed),
            task: None,
        }
    }

    fn start(
        &mut self,
        ui: &Ui<'_>,
        busy: State,
        operation: impl FnOnce() -> State + Send + 'static,
    ) {
        let (send, receive) = mpsc::channel();
        let waker = ui.waker();
        match thread::Builder::new()
            .name("joytext-update".into())
            .spawn(move || {
                let _ = send.send(operation());
                waker.wake();
            }) {
            Ok(_) => {
                self.task = Some(receive);
                self.state = busy;
            }
            Err(error) => self.state = State::Failed(error.to_string()),
        }
    }

    fn check(&mut self, ui: &Ui<'_>) {
        if let Some(installation) = self.installation.clone() {
            self.start(ui, State::Checking, move || match installation.check() {
                Ok(Some(update)) => State::Available(update),
                Ok(None) => State::Current,
                Err(error) => State::Failed(error.to_string()),
            });
        }
    }

    pub(super) fn poll(&mut self, ui: &mut Ui<'_>) {
        if std::mem::take(&mut self.show_install_error) {
            ui.open_dialog("updates");
        }
        if matches!(self.state, State::Idle) {
            self.check(ui);
        }
        if let Some(task) = &self.task {
            self.state = match task.try_recv() {
                Ok(state) => state,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    State::Failed("The update task stopped unexpectedly".into())
                }
            };
            self.task = None;
        }
    }

    pub(super) fn pending(&self) -> bool {
        matches!(self.state, State::Available(_) | State::Prepared(_))
    }
}

#[derive(Clone, Copy)]
enum Choice {
    Close,
    Download,
    Restart,
    Releases,
    Retry,
}

impl Editor {
    pub(super) fn show_updates(&mut self, ui: &mut Ui<'_>) {
        if matches!(self.updater.state, State::Idle | State::Current) {
            self.updater.check(ui);
        }
        ui.open_dialog("updates");
    }

    pub(super) fn update_dialog(&mut self, ui: &mut Ui<'_>) {
        if !ui.is_dialog_open("updates") {
            return;
        }
        let t = |key| self.locale.text(key);
        let choice = ui
            .dialog("updates")
            .title(t(M::Updates))
            .children(|ui| {
                let action = match &self.updater.state {
                    State::Idle => {
                        ui.text(t(M::UpdateManual)).w_fill();
                        Some((M::UpdateReleases, Choice::Releases))
                    }
                    State::Checking => {
                        ui.text(t(M::UpdateChecking)).w_fill();
                        None
                    }
                    State::Current => {
                        ui.text(t(M::UpdateCurrent)).w_fill();
                        None
                    }
                    State::Available(update) => {
                        ui.text(self.locale.format(M::UpdateFound, &[&update.version]))
                            .w_fill();
                        Some((M::UpdateDownload, Choice::Download))
                    }
                    State::Downloading => {
                        ui.text(t(M::UpdateDownloading)).w_fill();
                        None
                    }
                    State::Prepared(update) => {
                        ui.text(self.locale.format(M::UpdatePrepared, &[&update.version]))
                            .w_fill();
                        Some((M::UpdateRestart, Choice::Restart))
                    }
                    State::Failed(error) => {
                        ui.text(t(M::UpdateFailed)).w_fill();
                        ui.text(error).w_fill().muted().text_sm();
                        Some((M::UpdateRetry, Choice::Retry))
                    }
                };
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(t(M::Close)).clicked() {
                        return Some(Choice::Close);
                    }
                    action
                        .filter(|(label, _)| ui.button(t(*label)).primary().clicked())
                        .map(|(_, choice)| choice)
                })
            })
            .flatten();
        match choice {
            Some(Choice::Close) => ui.close_dialog("updates"),
            Some(Choice::Download) => {
                if let State::Available(update) = &self.updater.state
                    && let Some(installation) = self.updater.installation.clone()
                {
                    let update = update.clone();
                    self.updater.start(ui, State::Downloading, move || {
                        match installation.prepare(&update) {
                            Ok(prepared) => State::Prepared(prepared),
                            Err(error) => State::Failed(error.to_string()),
                        }
                    });
                }
            }
            Some(Choice::Restart) => {
                ui.close_dialog("updates");
                self.closing = Some(Target::Update);
            }
            Some(Choice::Releases) => {
                if let Err(error) = open::that_detached(update::RELEASES) {
                    self.notice = self
                        .locale
                        .format(M::OpenFailed, &[&update::RELEASES, &error])
                        .to_string();
                }
                ui.close_dialog("updates");
            }
            Some(Choice::Retry) => self.updater.check(ui),
            None => {}
        }
    }

    pub(super) fn install_update(&mut self, ui: &mut Ui<'_>) -> bool {
        let State::Prepared(update) = std::mem::take(&mut self.updater.state) else {
            return false;
        };
        let files = self
            .tabs
            .iter()
            .filter_map(|tab| tab.file.as_ref().map(|(path, _)| path.clone()))
            .collect();
        match update.install(files) {
            Ok(restart) => {
                self.restart.set(restart);
                true
            }
            Err(error) => {
                self.updater.state = State::Failed(error.to_string());
                ui.open_dialog("updates");
                false
            }
        }
    }
}
