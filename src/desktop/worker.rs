use cpui::{Bitmap, Waker};
use joytext::{
    directory::{self, DirectoryError, Hit, Results},
    document::Snapshot,
    markdown::{self, PreviewDocument},
    search::{Matches, Query, SearchError},
    storage::{self, Expected, Fingerprint, Loaded},
};
use ropey::Rope;
use std::{
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
};

const MAX_IMAGE_FILE_BYTES: u64 = 16 * 1024 * 1024;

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

pub struct PreviewTask {
    pub id: u64,
    pub serial: u64,
    pub generation: Arc<AtomicU64>,
    pub snapshot: Snapshot,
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
    Preview(Box<PreviewTask>),
    LoadImage {
        id: u64,
        path: PathBuf,
    },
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
    Preview {
        id: u64,
        revision: u64,
        serial: u64,
        document: Arc<PreviewDocument>,
    },
    ImageLoaded {
        id: u64,
        path: PathBuf,
        bitmap: Option<Bitmap>,
    },
}
/// Where jobs go: a thread of their own, or the caller's when the system refuses a new one, so
/// that files still open and save.
enum Jobs {
    Thread(Sender<Job>),
    Inline {
        done: Sender<Completion>,
        waker: Waker,
    },
}

pub struct Worker {
    jobs: Jobs,
    pub results: Receiver<Completion>,
}
impl Worker {
    pub fn start(waker: Waker) -> Self {
        let (send, jobs) = mpsc::channel();
        let (done, results) = mpsc::channel();
        let running = std::thread::Builder::new()
            .name("joytext-io".into())
            .spawn({
                let waker = waker.clone();
                let done = done.clone();
                move || {
                    for job in jobs {
                        // A dropped receiver ends the app's interest in the results.
                        if perform(job).is_some_and(|outcome| done.send(outcome).is_err()) {
                            break;
                        }
                        waker.wake();
                    }
                }
            });
        Self {
            results,
            jobs: running.map_or(Jobs::Inline { done, waker }, |_| Jobs::Thread(send)),
        }
    }

    /// Queues `job`, or runs it to its end. `false` when the worker is gone.
    pub fn submit(&self, job: Job) -> bool {
        match &self.jobs {
            Jobs::Thread(send) => send.send(job).is_ok(),
            Jobs::Inline { done, waker } => {
                // Nothing answers while the caller waits, so the outcome is final.
                if let Some(outcome) = perform(job) {
                    let _ = done.send(outcome);
                }
                waker.wake();
                true
            }
        }
    }

    /// A worker without a thread: each job runs on the caller, to its end, as while the system
    /// refuses a new thread.
    #[cfg(test)]
    pub(super) fn inline(waker: Waker) -> Self {
        let (done, results) = mpsc::channel();
        Self {
            jobs: Jobs::Inline { done, waker },
            results,
        }
    }

    /// A worker that takes no job and delivers what is sent to `results`; for tests.
    #[cfg(test)]
    pub(super) fn scripted(results: Receiver<Completion>) -> Self {
        Self {
            jobs: Jobs::Thread(mpsc::channel().0),
            results,
        }
    }
}

/// Runs `job`; `None` for a search that a newer one superseded.
fn perform(job: Job) -> Option<Completion> {
    Some(match job {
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
                return None;
            }
            let result = match task.cached.take() {
                Some(cached) => Ok(cached),
                None => Matches::from_rope(&task.snapshot.text, &task.query, stale).map(Arc::new),
            };
            if stale() {
                return None;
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
                return None;
            }
            let outcome = match task.action {
                DirectoryAction::Scan { root, filter } => {
                    DirectoryOutcome::Scan(directory::scan(&root, &task.query, &filter, cancelled))
                }
                DirectoryAction::Jump { id, snapshot, hit } => DirectoryOutcome::Jump {
                    id,
                    revision: snapshot.revision,
                    result: hit.revalidate(&snapshot.text, &task.query, cancelled),
                },
            };
            if cancelled() {
                return None;
            }
            Completion::Directory {
                serial: task.serial,
                outcome,
            }
        }
        Job::Preview(task) => {
            let cancelled = || task.serial != task.generation.load(Ordering::Relaxed);
            if cancelled() {
                return None;
            }
            let document = markdown::parse_rope(&task.snapshot.text, cancelled)?;
            if cancelled() {
                return None;
            }
            Completion::Preview {
                id: task.id,
                revision: task.snapshot.revision,
                serial: task.serial,
                document: Arc::new(document),
            }
        }
        Job::LoadImage { id, path } => Completion::ImageLoaded {
            id,
            bitmap: load_png(&path),
            path,
        },
    })
}

fn load_png(path: &Path) -> Option<Bitmap> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_IMAGE_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Bitmap::from_png(&bytes).ok()
}
