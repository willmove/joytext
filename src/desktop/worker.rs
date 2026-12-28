use super::preview_image::{PreviewImage, RenderedImage};
use cpui::Waker;
use joytext::{
    directory::{self, DirectoryError, Hit, Results},
    document::Snapshot,
    markdown::{self, PreviewDocument},
    search::{Matches, Query, SearchError},
    storage::{self, Expected, Fingerprint, Loaded},
};
use ropey::Rope;
use std::{
    io,
    ops::Range,
    path::PathBuf,
    sync::{
        Arc, Weak,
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
        source: PreviewImage,
        width: u32,
        session: Weak<()>,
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
        source: PreviewImage,
        session: Weak<()>,
        bitmap: Option<RenderedImage>,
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
        Self::pool(waker, 1)
    }

    /// Workers share a FIFO. A busy connection does not hold up another thread.
    pub fn pool(waker: Waker, count: usize) -> Self {
        let (send, jobs) = mpsc::channel();
        let jobs = Arc::new(std::sync::Mutex::new(jobs));
        let (done, results) = mpsc::channel();
        let mut running = false;
        for _ in 0..count {
            let waker = waker.clone();
            let done = done.clone();
            let jobs = Arc::clone(&jobs);
            let thread = std::thread::Builder::new()
                .name("joytext-io".into())
                .spawn(move || {
                    loop {
                        // Release the queue lock before parsing, decoding or doing I/O.
                        let next = jobs.lock().unwrap().recv();
                        let Ok(job) = next else { break };
                        if let Some(outcome) = perform(job) {
                            if done.send(outcome).is_err() {
                                break;
                            }
                            waker.wake();
                        }
                    }
                });
            if thread.is_err() {
                break;
            }
            running = true;
        }
        Self {
            results,
            jobs: if running {
                Jobs::Thread(send)
            } else {
                Jobs::Inline { done, waker }
            },
        }
    }

    /// Queues `job`, or runs it to its end. `false` when the worker is gone.
    pub fn submit(&self, job: Job) -> bool {
        match &self.jobs {
            Jobs::Thread(send) => send.send(job).is_ok(),
            Jobs::Inline { done, waker } => {
                // Thread exhaustion must never turn previewing into blocking network I/O.
                let outcome = match job {
                    Job::LoadImage {
                        id,
                        session,
                        source: source @ PreviewImage::Remote(_),
                        ..
                    } => Some(Completion::ImageLoaded {
                        id,
                        session,
                        source,
                        bitmap: None,
                    }),
                    job => perform(job),
                };
                if let Some(outcome) = outcome {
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
        Job::LoadImage { session, .. } if session.strong_count() == 0 => return None,
        Job::LoadImage {
            id,
            source,
            session,
            width,
        } => Completion::ImageLoaded {
            session,
            id,
            bitmap: source.render(width),
            source,
        },
    })
}
