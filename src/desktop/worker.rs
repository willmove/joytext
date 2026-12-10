use cpui::Waker;
use joytext::{
    directory::{self, DirectoryError, Hit, Results},
    document::Snapshot,
    search::{Matches, Query, SearchError},
    storage::{self, Expected, Fingerprint, Loaded},
};
use ropey::Rope;
use std::{
    io,
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
};

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum SearchOp {
    Find(bool),
    ReplaceOne,
    ReplaceAll,
}
pub struct SearchTask {
    pub id: u64,
    pub serial: u64,
    pub generation: Arc<AtomicU64>,
    pub snapshot: Snapshot,
    pub query: Query,
    pub replacement: String,
    pub op: SearchOp,
    pub cached: Option<Arc<Matches>>,
}

pub enum Job {
    Open(PathBuf),
    Save {
        id: u64,
        path: PathBuf,
        expected: Expected,
        snapshot: Snapshot,
    },
    Search(Box<SearchTask>),
    Directory(Box<DirectoryTask>),
}

pub struct DirectoryTask {
    pub serial: u64,
    pub generation: Arc<AtomicU64>,
    pub query: Query,
    pub action: DirectoryAction,
}

pub enum DirectoryAction {
    Scan {
        root: PathBuf,
        filter: String,
    },
    Jump {
        id: u64,
        snapshot: Snapshot,
        hit: Box<Hit>,
    },
}

pub enum DirectoryOutcome {
    Scan(Result<Results, DirectoryError>),
    Jump {
        id: u64,
        revision: u64,
        result: Result<Option<Range<usize>>, DirectoryError>,
    },
}

pub enum Completion {
    Opened(PathBuf, io::Result<Box<Loaded>>),
    Saved {
        id: u64,
        path: PathBuf,
        revision: u64,
        result: io::Result<Fingerprint>,
    },
    Searched {
        task: Box<SearchTask>,
        result: Result<Arc<Matches>, SearchError>,
        updated: Option<Rope>,
    },
    Directory {
        serial: u64,
        outcome: DirectoryOutcome,
    },
}
pub struct Worker {
    pub send: Sender<Job>,
    pub results: Receiver<Completion>,
}
impl Worker {
    pub fn start(waker: Waker) -> Self {
        let (send, jobs) = mpsc::channel();
        let (done, results) = mpsc::channel();
        std::thread::spawn(move || {
            for job in jobs {
                let outcome = match job {
                    Job::Open(path) => {
                        let result = storage::load(&path).map(Box::new);
                        Completion::Opened(path, result)
                    }
                    Job::Save {
                        id,
                        path,
                        expected,
                        snapshot,
                    } => {
                        let result = storage::save(&path, expected, &snapshot);
                        Completion::Saved {
                            id,
                            path,
                            revision: snapshot.revision,
                            result,
                        }
                    }
                    Job::Search(mut task) => {
                        let stale = || task.serial != task.generation.load(Ordering::Relaxed);
                        if stale() {
                            continue;
                        }
                        let result = match task.cached.take() {
                            Some(cached) => Ok(cached),
                            None => Matches::from_rope(&task.snapshot.text, &task.query, stale)
                                .map(Arc::new),
                        };
                        if stale() {
                            continue;
                        }
                        let updated = if task.op == SearchOp::ReplaceAll {
                            result
                                .as_ref()
                                .ok()
                                .and_then(|m| m.replaced_text(task.snapshot.eol, &task.replacement))
                        } else {
                            None
                        };
                        Completion::Searched {
                            task,
                            result,
                            updated,
                        }
                    }
                    Job::Directory(task) => {
                        let cancelled = || task.serial != task.generation.load(Ordering::Relaxed);
                        if cancelled() {
                            continue;
                        }
                        let outcome = match task.action {
                            DirectoryAction::Scan { root, filter } => DirectoryOutcome::Scan(
                                directory::scan(&root, &task.query, &filter, cancelled),
                            ),
                            DirectoryAction::Jump { id, snapshot, hit } => DirectoryOutcome::Jump {
                                id,
                                revision: snapshot.revision,
                                result: hit.revalidate(&snapshot.text, &task.query, cancelled),
                            },
                        };
                        if cancelled() {
                            continue;
                        }
                        Completion::Directory {
                            serial: task.serial,
                            outcome,
                        }
                    }
                };
                if done.send(outcome).is_err() {
                    break;
                }
                waker.wake();
            }
        });
        Self { send, results }
    }
}
