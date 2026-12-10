use crate::{
    document::line_body,
    search::{Query, SearchError},
    storage::{self, Fingerprint},
};
use regex::{Regex, RegexSet};
use ropey::Rope;
use std::{
    fmt,
    fs::{self, File},
    io::{self, Read},
    ops::Range,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

pub const HIT_LIMIT: usize = 1000;
const CONTEXT_CHARS: usize = 24;

#[derive(Debug)]
pub enum DirectoryError {
    Search(SearchError),
    InvalidFilter(regex::Error),
    OpenFolder(io::Error),
    ReadFolder(io::Error),
    Cancelled,
}

impl From<SearchError> for DirectoryError {
    fn from(error: SearchError) -> Self {
        Self::Search(error)
    }
}

impl fmt::Display for DirectoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Search(error) => error.fmt(f),
            Self::InvalidFilter(error) => write!(f, "文件筛选无效：{error}"),
            Self::OpenFolder(error) => write!(f, "无法打开目录：{error}"),
            Self::ReadFolder(error) => write!(f, "无法读取目录：{error}"),
            Self::Cancelled => f.write_str("目录搜索已取消"),
        }
    }
}

impl std::error::Error for DirectoryError {}

#[derive(Clone)]
pub struct Hit {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
    pub preview: String,
    pub range: Range<usize>,
    pub file_hash: Fingerprint,
    matched: Fingerprint,
    line_hash: Fingerprint,
    before: String,
    after: String,
}

pub struct Results {
    pub root: PathBuf,
    pub hits: Vec<Hit>,
    pub skipped: usize,
    pub truncated: bool,
}

struct Filter {
    names: RegexSet,
    paths: RegexSet,
}

impl Filter {
    fn new(input: &str) -> Result<Self, regex::Error> {
        let mut names = Vec::new();
        let mut paths = Vec::new();
        for glob in input.split(',').map(str::trim).filter(|g| !g.is_empty()) {
            let mut pattern = String::from(r"\A");
            let mut chars = glob.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '*' if chars.next_if_eq(&'*').is_some() => {
                        if chars.next_if_eq(&'/').is_some() {
                            pattern.push_str("(?s:.*/)?");
                        } else {
                            pattern.push_str("(?s:.*)");
                        }
                    }
                    '*' => pattern.push_str("[^/]*"),
                    '?' => pattern.push_str("[^/]"),
                    c => pattern.push_str(&regex::escape(&c.to_string())),
                }
            }
            pattern.push_str(r"\z");
            if glob.contains('/') {
                paths.push(pattern);
            } else {
                names.push(pattern);
            }
        }
        Ok(Self {
            names: RegexSet::new(names)?,
            paths: RegexSet::new(paths)?,
        })
    }

    fn includes(&self, path: &Path) -> bool {
        if self.names.is_empty() && self.paths.is_empty() {
            return true;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.names.is_match(&name)
            || (!self.paths.is_empty()
                && self.paths.is_match(
                    &path
                        .iter()
                        .map(|part| part.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/"),
                ))
    }
}

fn read(path: &Path, cancelled: &impl Fn() -> bool) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut bytes = Vec::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        match file.read(&mut buffer) {
            Ok(0) => return Ok(bytes),
            Ok(size) => bytes.extend_from_slice(&buffer[..size]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

pub fn scan(
    root: &Path,
    query: &Query,
    filter: &str,
    cancelled: impl Fn() -> bool,
) -> Result<Results, DirectoryError> {
    let regex = query.compile()?;
    let filter = Filter::new(filter).map_err(DirectoryError::InvalidFilter)?;
    let root = root.canonicalize().map_err(DirectoryError::OpenFolder)?;
    // Surface root enumeration errors even if no entries can be searched.
    fs::read_dir(&root).map_err(DirectoryError::ReadFolder)?;
    let mut results = Results {
        root: root.clone(),
        hits: Vec::new(),
        skipped: 0,
        truncated: false,
    };
    let entries = WalkDir::new(&root).sort_by_file_name().into_iter();
    for entry in entries.filter_entry(|entry| entry.depth() == 0 || entry.file_name() != ".git") {
        if cancelled() {
            return Err(DirectoryError::Cancelled);
        }
        let Ok(entry) = entry else {
            results.skipped += 1;
            continue;
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry
            .path()
            .strip_prefix(&root)
            .expect("child of search root");
        if !filter.includes(path) {
            continue;
        }
        let bytes = match read(entry.path(), &cancelled) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                return Err(DirectoryError::Cancelled);
            }
            Err(_) => {
                results.skipped += 1;
                continue;
            }
        };
        let Ok((text, _)) = storage::decode(&bytes) else {
            results.skipped += 1;
            continue;
        };
        if append_hits(&mut results, path, &bytes, &text, &regex, &cancelled)? {
            results.truncated = true;
            return Ok(results);
        }
    }
    if cancelled() {
        return Err(DirectoryError::Cancelled);
    }
    Ok(results)
}

fn append_hits(
    results: &mut Results,
    path: &Path,
    bytes: &[u8],
    text: &str,
    regex: &Regex,
    cancelled: &impl Fn() -> bool,
) -> Result<bool, DirectoryError> {
    let mut matches = regex.find_iter(text).peekable();
    if matches.peek().is_none() {
        return Ok(false);
    }
    let rope = Rope::from_str(text);
    let file_hash = blake3::hash(bytes);
    let mut last_line = None;
    for found in matches {
        if cancelled() {
            return Err(DirectoryError::Cancelled);
        }
        if results.hits.len() == HIT_LIMIT {
            return Ok(true);
        }
        let range = rope.byte_to_char(found.start())..rope.byte_to_char(found.end());
        let line = rope.char_to_line(range.start);
        let line_start = rope.line_to_char(line);
        let column = range.start - line_start;
        let body = line_body(&rope, line);
        if last_line
            .as_ref()
            .is_none_or(|(previous, _)| *previous != line)
        {
            last_line = Some((line, hash_line(body)));
        }
        let start = column.saturating_sub(30).min(body.len_chars());
        let end = (start + 110).min(body.len_chars());
        let snippet = body.slice(start..end).to_string();
        let preview = format!(
            "{}{}{}",
            if start > 0 { "…" } else { "" },
            snippet,
            if end < body.len_chars() { "…" } else { "" }
        );
        results.hits.push(Hit {
            path: path.to_owned(),
            line,
            column,
            preview,
            file_hash,
            matched: blake3::hash(found.as_str().as_bytes()),
            line_hash: last_line.unwrap().1,
            before: rope
                .slice(range.start.saturating_sub(CONTEXT_CHARS).max(line_start)..range.start)
                .to_string(),
            after: rope
                .slice(
                    range.end
                        ..(range.end + CONTEXT_CHARS)
                            .min(line_start + body.len_chars())
                            .max(range.end),
                )
                .to_string(),
            range,
        });
    }
    Ok(false)
}

fn hash_line(line: ropey::RopeSlice<'_>) -> Fingerprint {
    let mut hash = blake3::Hasher::new();
    for chunk in line.chunks() {
        hash.update(chunk.as_bytes());
    }
    hash.finalize()
}

impl Hit {
    pub fn revalidate(
        &self,
        rope: &Rope,
        query: &Query,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<Range<usize>>, DirectoryError> {
        let regex = query.compile()?;
        let text = rope.to_string();
        let mut same_context = None;
        let mut same_line = None;
        let mut context_count = 0;
        let mut line_count = 0;
        let mut last_line = None;
        let before = self.before.chars().count();
        let after = self.after.chars().count();
        for found in regex.find_iter(&text) {
            if cancelled() {
                return Err(DirectoryError::Cancelled);
            }
            if blake3::hash(found.as_str().as_bytes()) != self.matched {
                continue;
            }
            let range = rope.byte_to_char(found.start())..rope.byte_to_char(found.end());
            let line = rope.char_to_line(range.start);
            let column = range.start - rope.line_to_char(line);
            if column == self.column {
                if last_line
                    .as_ref()
                    .is_none_or(|(previous, _)| *previous != line)
                {
                    last_line = Some((line, hash_line(line_body(rope, line))));
                }
                if last_line.unwrap().1 == self.line_hash {
                    line_count += 1;
                    same_line = Some(range.clone());
                    if line == self.line && range == self.range {
                        return Ok(Some(range));
                    }
                }
            }
            if (before > 0
                && column >= before
                && rope.slice(range.start - before..range.start) == self.before.as_str())
                || (after > 0
                    && range.end + after <= rope.len_chars()
                    && rope.slice(range.end..range.end + after) == self.after.as_str())
            {
                context_count += 1;
                same_context = Some(range);
            }
        }
        if cancelled() {
            return Err(DirectoryError::Cancelled);
        }
        Ok(if line_count == 1 {
            same_line
        } else if line_count == 0 && context_count == 1 {
            same_context
        } else {
            None
        })
    }
}
