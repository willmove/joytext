use cpui::Waker;
use joytext::{
    document::{Document, Encoding, Eol, Selection, Snapshot},
    storage::{self, Fingerprint},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
};

type Original = (PathBuf, Fingerprint);

#[derive(Serialize, Deserialize)]
struct Record {
    name: String,
    original: Option<(OsString, String)>,
    encoding: Encoding,
    eol: Eol,
    selection: Selection,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    extra_selections: Vec<Selection>,
    text: String,
}

pub(super) struct Restored {
    pub path: PathBuf,
    pub name: String,
    pub original: Option<Original>,
    pub document: Document,
}

impl Record {
    fn read(path: &Path) -> io::Result<Option<Restored>> {
        let record: Self = serde_json::from_reader(BufReader::new(File::open(path)?))?;
        let original = record
            .original
            .map(|(name, hash)| Fingerprint::from_hex(hash).map(|hash| (PathBuf::from(name), hash)))
            .transpose()
            .map_err(io::Error::other)?;
        let mut document =
            Document::recovered(&record.text, record.encoding, record.eol, record.selection);
        if !record.extra_selections.is_empty() {
            document.set_selections(
                std::iter::once(record.selection)
                    .chain(record.extra_selections)
                    .collect(),
            );
        }
        if let Some((original, _)) = &original
            && original.is_file()
            && let Ok(mut file) = File::open(original)
        {
            let mut disk = blake3::Hasher::new();
            let mut draft = blake3::Hasher::new();
            if storage::encode(&document.snapshot(), &mut draft).is_ok()
                && io::copy(&mut file, &mut disk).is_ok()
                && disk.finalize() == draft.finalize()
            {
                return Ok(None);
            }
        }
        Ok(Some(Restored {
            path: path.to_owned(),
            name: record.name,
            original,
            document,
        }))
    }
}

pub(super) struct Draft {
    pub name: String,
    pub original: Option<Original>,
    pub snapshot: Snapshot,
}

impl Draft {
    fn write(self, path: &Path) -> io::Result<()> {
        let record = Record {
            name: self.name,
            original: self
                .original
                .map(|(path, hash)| (path.into_os_string(), hash.to_hex().to_string())),
            encoding: self.snapshot.encoding,
            eol: self.snapshot.eol,
            selection: self.snapshot.selection,
            extra_selections: self.snapshot.extra_selections.to_vec(),
            text: self.snapshot.text.to_string(),
        };
        let mut temp = tempfile::Builder::new()
            .prefix("writing-")
            .tempfile_in(path.parent().expect("recovery session directory"))?;
        {
            let mut writer = BufWriter::new(temp.as_file_mut());
            serde_json::to_writer(&mut writer, &record)?;
            writer.flush()?;
        }
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

// The UI queues at most the latest pending version per tab. The worker serializes
// writes and deletions, and regular process exit waits for the last batch.
type Pending = Arc<Mutex<HashMap<PathBuf, Option<Draft>>>>;

struct Writer {
    pending: Pending,
    notify: Option<mpsc::SyncSender<()>>,
    errors: mpsc::Receiver<io::Error>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    fn start(waker: Waker) -> io::Result<Self> {
        let pending = Pending::default();
        let (notify, ready) = mpsc::sync_channel(1);
        let (error, errors) = mpsc::channel();
        let work = pending.clone();
        let thread = thread::Builder::new()
            .name("joytext-recovery".into())
            .spawn(move || {
                while ready.recv().is_ok() {
                    let batch = std::mem::take(&mut *work.lock().unwrap());
                    for (path, draft) in batch {
                        let result = match draft {
                            Some(draft) => draft.write(&path),
                            None => remove(&path),
                        };
                        if let Err(e) = result {
                            let _ = error.send(e);
                            waker.wake();
                        }
                    }
                }
            })?;
        Ok(Self {
            pending,
            notify: Some(notify),
            errors,
            thread: Some(thread),
        })
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.notify.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(super) struct Recovery {
    writer: Option<Writer>,
    /// Why a copy could not be written without a writer thread.
    failure: Option<io::Error>,
    _locks: Vec<File>,
    session: PathBuf,
    next: u64,
}

impl Recovery {
    pub fn open(config: &Path) -> io::Result<(Self, Vec<Restored>, usize)> {
        let root = config.join("recovery");
        fs::create_dir_all(&root)?;
        let mut directories = fs::read_dir(&root)?
            .collect::<io::Result<Vec<_>>>()?
            .into_iter()
            .filter_map(|entry| {
                (entry.file_name().to_str()?.parse::<u64>().is_ok()
                    && entry.file_type().ok()?.is_dir())
                .then(|| entry.path())
            })
            .collect::<Vec<_>>();
        directories.sort_unstable();
        let mut locks = Vec::new();
        let mut session = None;
        let mut drafts = Vec::new();
        let mut errors = 0;
        for dir in directories {
            let Some(lock) = Self::lock(&dir)? else {
                continue;
            };
            let mut files = fs::read_dir(&dir)?
                .collect::<io::Result<Vec<_>>>()?
                .into_iter()
                .map(|entry| entry.path())
                .collect::<Vec<_>>();
            files.sort_unstable();
            for path in files {
                if path.extension().is_some_and(|ext| ext == "json") {
                    let result = Record::read(&path);
                    match result {
                        Ok(Some(draft)) => drafts.push(draft),
                        Ok(None) => errors += usize::from(remove(&path).is_err()),
                        Err(_) => errors += 1,
                    }
                } else if path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("writing-"))
                {
                    errors += usize::from(remove(&path).is_err());
                }
            }
            locks.push(lock);
            session.get_or_insert(dir);
        }
        let session = match session {
            Some(dir) => dir,
            None => {
                let mut slots = 0..;
                loop {
                    let dir = root.join(slots.next().unwrap().to_string());
                    match fs::create_dir(&dir) {
                        Ok(()) => {}
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                        Err(e) => return Err(e),
                    }
                    if let Some(lock) = Self::lock(&dir)? {
                        locks.push(lock);
                        break dir;
                    }
                }
            }
        };
        Ok((
            Self {
                writer: None,
                failure: None,
                _locks: locks,
                session,
                next: 0,
            },
            drafts,
            errors,
        ))
    }

    fn lock(dir: &Path) -> io::Result<Option<File>> {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(lock)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }

    pub fn allocate(&mut self) -> PathBuf {
        loop {
            let path = self.session.join(format!("{:020}.json", self.next));
            self.next += 1;
            if !path.exists() {
                return path;
            }
        }
    }

    pub fn queue(&mut self, waker: &Waker, path: PathBuf, draft: Option<Draft>) {
        if self.writer.is_none() {
            self.writer = Writer::start(waker.clone()).ok();
        }
        let Some(writer) = &mut self.writer else {
            // Without a thread the copy is still written, before the frame returns.
            self.write_now(path, draft);
            return;
        };
        writer.pending.lock().unwrap().insert(path, draft);
        let _ = writer.notify.as_ref().unwrap().try_send(());
    }

    /// Writes or removes a copy on the caller, as while there is no writer thread.
    pub(super) fn write_now(&mut self, path: PathBuf, draft: Option<Draft>) {
        if let Err(error) = match draft {
            Some(draft) => draft.write(&path),
            None => remove(&path),
        } {
            self.failure = Some(error);
        }
    }

    pub fn error(&mut self) -> Option<io::Error> {
        self.failure
            .take()
            .or_else(|| self.writer.as_ref()?.errors.try_iter().last())
    }
}
