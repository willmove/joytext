use pulldown_cmark::{Event, Options, Parser, Tag};
use std::{collections::BTreeMap, ops::Range, path::Path};

mod cache;
mod grammars;
pub use cache::SyntaxCache;
use grammars::GRAMMAR_LANGUAGES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Language {
    pub name: &'static str,
    pub extensions: &'static [&'static str],
    pub comment: &'static str,
    pub keywords: &'static str,
    grammar: Option<&'static str>,
    filenames: &'static [&'static str],
    aliases: &'static [&'static str],
}

pub const PLAIN: Language = Language {
    name: "纯文本",
    extensions: &[],
    comment: "",
    keywords: "",
    grammar: None,
    filenames: &[],
    aliases: &["text", "plaintext"],
};
pub const MARKDOWN: Language = Language {
    name: "Markdown",
    extensions: &["md", "markdown", "mdown", "mkd"],
    comment: "",
    keywords: "",
    aliases: &[],
    ..PLAIN
};
const BUILTIN_LANGUAGES: &[Language] = &[
    MARKDOWN,
    Language {
        name: "Rust",
        extensions: &["rs"],
        comment: "//",
        keywords: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while",
        aliases: &["rust"],
        ..PLAIN
    },
    Language {
        name: "Python",
        extensions: &["py", "pyw", "pyi"],
        comment: "#",
        keywords: "and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return True try while with yield",
        aliases: &["python", "python3"],
        filenames: &["SConstruct", "SConscript"],
        ..PLAIN
    },
    Language {
        name: "JavaScript / TypeScript",
        extensions: &["js", "ts", "mjs", "cjs", "mts", "cts"],
        comment: "//",
        keywords: "as async await break case catch class const continue default else enum export extends false for from function if implements import in interface let new null of return static switch this throw true try type typeof undefined var while yield",
        aliases: &["javascript", "typescript", "node"],
        filenames: &[".eslintrc.js", "Jakefile"],
        ..PLAIN
    },
    Language {
        name: "C / C++",
        extensions: &["c", "cc", "cpp", "cxx", "h", "hpp", "hxx"],
        comment: "//",
        keywords: "auto bool break case char class const constexpr continue default do double else enum extern false float for if include int long namespace new nullptr private public return short signed sizeof static struct switch template true typedef unsigned using virtual void while",
        aliases: &["c++"],
        ..PLAIN
    },
    Language {
        name: "JSON",
        extensions: &["json", "jsonl"],
        comment: "",
        keywords: "true false null",
        ..PLAIN
    },
    Language {
        name: "TOML",
        extensions: &["toml"],
        comment: "#",
        keywords: "true false",
        filenames: &["Pipfile", "Cargo.lock", "poetry.lock", "uv.lock"],
        ..PLAIN
    },
    Language {
        name: "YAML",
        extensions: &["yaml", "yml"],
        comment: "#",
        keywords: "true false null yes no",
        filenames: &[".clang-format", ".clang-tidy", ".pre-commit-config"],
        ..PLAIN
    },
    Language {
        name: "Shell",
        extensions: &["sh", "bash", "zsh"],
        comment: "#",
        keywords: "case do done echo elif else esac exit export fi for function if in local return then until while",
        filenames: &[
            ".bashrc",
            ".bash_profile",
            ".zshrc",
            ".zprofile",
            ".profile",
            "PKGBUILD",
        ],
        aliases: &["shell", "shell-script", "posix"],
        ..PLAIN
    },
];

pub const LANGUAGES: &[Language] = &{
    let mut result = [PLAIN; BUILTIN_LANGUAGES.len() + GRAMMAR_LANGUAGES.len()];
    let mut i = 0;
    while i < result.len() {
        result[i] = if i < BUILTIN_LANGUAGES.len() {
            BUILTIN_LANGUAGES[i]
        } else {
            GRAMMAR_LANGUAGES[i - BUILTIN_LANGUAGES.len()]
        };
        i += 1;
    }
    result
};

pub const COMMON_LANGUAGE_NAMES: &[&str] = &[
    "C / C++",
    "C#",
    "CSS",
    "Dockerfile",
    "Go",
    "HTML",
    "Java",
    "JavaScript / TypeScript",
    "JSON",
    "Kotlin",
    "PHP",
    "Python",
    "Ruby",
    "Rust",
    "Shell",
    "SQL",
    "Swift",
    "TOML",
    "XML",
    "YAML",
];

pub const ALPHABET_GROUPS: &[(&str, char, char)] = &[
    ("A – B", 'A', 'B'),
    ("C", 'C', 'C'),
    ("D – F", 'D', 'F'),
    ("G – H", 'G', 'H'),
    ("I – L", 'I', 'L'),
    ("M – P", 'M', 'P'),
    ("Q – S", 'Q', 'S'),
    ("T – Z", 'T', 'Z'),
];

pub fn by_name(name: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|language| language.name == name)
}

pub fn sorted_languages() -> Vec<&'static Language> {
    let mut languages: Vec<_> = LANGUAGES.iter().collect();
    languages.sort_unstable_by_key(|language| language.name.to_ascii_lowercase());
    languages
}

pub fn languages_in_group(start: char, end: char) -> Vec<&'static Language> {
    sorted_languages()
        .into_iter()
        .filter(|language| {
            language
                .name
                .chars()
                .next()
                .map(|c| c.to_ascii_uppercase())
                .is_some_and(|first| first >= start && first <= end)
        })
        .collect()
}

impl Language {
    fn is_stateful(&self) -> bool {
        self.grammar.is_some()
            || self == &MARKDOWN
            || ["rs", "cpp", "js", "py", "toml"]
                .iter()
                .any(|extension| self.extensions.contains(extension))
    }

    pub fn matches_query(&self, query: &str) -> bool {
        let query = query.strip_prefix('.').unwrap_or(query);
        std::iter::once(self.name)
            .chain(
                self.extensions
                    .iter()
                    .chain(self.filenames)
                    .chain(self.aliases)
                    .copied(),
            )
            .any(|value| value.to_ascii_lowercase().contains(query))
    }
}

pub fn detect(path: Option<&Path>) -> &'static Language {
    let name = path
        .and_then(Path::file_name)
        .and_then(|name| name.to_str());
    let ext = path
        .and_then(Path::extension)
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    let matches = |choices: &[&str], value| choices.iter().any(|s| s.eq_ignore_ascii_case(value));
    name.and_then(|name| {
        LANGUAGES
            .iter()
            .find(|language| matches(language.filenames, name))
            .or_else(|| {
                let name = name.to_ascii_lowercase();
                if name.starts_with("dockerfile.") || name.starts_with("containerfile.") {
                    Some(fence_language("dockerfile"))
                } else if name.starts_with(".env.") {
                    Some(fence_language("dotenv"))
                } else {
                    None
                }
            })
    })
    .or_else(|| {
        LANGUAGES
            .iter()
            .find(|language| matches(language.extensions, ext))
    })
    .unwrap_or(&PLAIN)
}

pub fn for_fence(info: &str) -> &'static Language {
    fence_language(info)
}

fn fence_language(info: &str) -> &'static Language {
    let name = info.split_ascii_whitespace().next().unwrap_or("");
    LANGUAGES
        .iter()
        .find(|language| {
            language != &&MARKDOWN
                && (language.name.eq_ignore_ascii_case(name)
                    || language
                        .extensions
                        .iter()
                        .chain(language.aliases)
                        .any(|alias| alias.eq_ignore_ascii_case(name)))
        })
        .unwrap_or(&PLAIN)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Token {
    Heading,
    Marker,
    Emphasis,
    Link,
    Keyword,
    String,
    Number,
    Comment,
    Code,
}

type Spans = Vec<(Range<usize>, Token)>;

#[derive(Clone, Default)]
struct State {
    code: CodeState,
    fence: Option<Fence>,
    grammar: Option<Box<grammars::GrammarState>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CodeState {
    #[default]
    Normal,
    Comment(usize),
    Quoted(&'static [u8]),
    RawRust(usize),
    RawCpp {
        delimiter: [u8; 16],
        len: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fence {
    marker: u8,
    count: usize,
    language: &'static Language,
}

pub fn tokens(text: &str, language: &Language) -> Vec<(Range<usize>, Token)> {
    let mut spans = Vec::new();
    lex_line(text, language, &mut State::default(), Some(&mut spans));
    spans
}

pub fn highlight_lines(code: &str, language: &Language) -> Vec<Vec<(Range<usize>, Token)>> {
    let mut state = State::default();
    let mut lines = Vec::new();
    for raw in code.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let mut spans = Vec::new();
        lex_line(line, language, &mut state, Some(&mut spans));
        lines.push(spans);
    }
    lines
}

fn lex_line(text: &str, language: &Language, state: &mut State, spans: Option<&mut Spans>) {
    if language == &PLAIN {
        return;
    }
    if language != &MARKDOWN {
        highlight_code(text, language, state, spans);
        return;
    }

    let trimmed = text.trim_start_matches(' ');
    let marker = trimmed.as_bytes().first().copied().unwrap_or_default();
    let count = trimmed.bytes().take_while(|&b| b == marker).count();
    let is_fence = text.len() - trimmed.len() <= 3 && matches!(marker, b'`' | b'~') && count >= 3;
    let rest = if is_fence { &trimmed[count..] } else { "" };
    if let Some(fence) = state.fence {
        if is_fence && marker == fence.marker && count >= fence.count && rest.trim().is_empty() {
            *state = State::default();
        } else {
            if fence.language == &PLAIN {
                if let Some(spans) = spans
                    && !text.is_empty()
                {
                    spans.push((0..text.len(), Token::Code));
                }
            } else {
                highlight_code(text, fence.language, state, spans);
            }
            return;
        }
    } else if is_fence && (marker == b'~' || !rest.contains('`')) {
        state.fence = Some(Fence {
            marker,
            count,
            language: fence_language(rest),
        });
    } else {
        if let Some(spans) = spans {
            markdown_inline(text, spans);
        }
        return;
    }
    if let Some(spans) = spans {
        spans.push((0..text.len(), Token::Marker));
    }
}

fn highlight_code(text: &str, language: &Language, state: &mut State, spans: Option<&mut Spans>) {
    if let Some(grammar) = language.grammar {
        grammars::highlight(text, grammar, &mut state.grammar, spans);
    } else {
        code_line(text, language, &mut state.code, spans);
    }
}

fn markdown_inline(text: &str, spans: &mut Spans) {
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut edges = Vec::new();
    for (event, mut range) in Parser::new_ext(text, options).into_offset_iter() {
        let kind = match event {
            Event::Start(Tag::Heading { .. }) => Token::Heading,
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough) => Token::Emphasis,
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => Token::Link,
            Event::Start(Tag::Item | Tag::BlockQuote(_)) => {
                let source = &text[range.clone()];
                let prefix = source.trim_start();
                let digits = prefix.bytes().take_while(u8::is_ascii_digit).count();
                range.end = range.start + source.len() - prefix.len() + digits + 1;
                Token::Marker
            }
            Event::Rule | Event::TaskListMarker(_) => Token::Marker,
            Event::Code(_) | Event::Start(Tag::CodeBlock(_)) => Token::Code,
            Event::Html(_) | Event::InlineHtml(_) => Token::Comment,
            _ => continue,
        };
        if !range.is_empty() && range.end <= text.len() {
            edges.extend([(range.start, true, kind), (range.end, false, kind)]);
        }
    }
    edges.sort_unstable();
    let mut active = BTreeMap::<Token, usize>::new();
    let mut start = 0;
    for (end, open, kind) in edges {
        if start < end
            && let Some((&kind, _)) = active.last_key_value()
        {
            spans.push((start..end, kind));
        }
        if open {
            *active.entry(kind).or_default() += 1;
        } else {
            let count = active.get_mut(&kind).unwrap();
            *count -= 1;
            if *count == 0 {
                active.remove(&kind);
            }
        }
        start = end;
    }
}

fn code_line(
    text: &str,
    language: &Language,
    state: &mut CodeState,
    mut spans: Option<&mut Spans>,
) {
    if language == &PLAIN {
        return;
    }
    let rust = language.extensions.contains(&"rs");
    let cpp = language.extensions.contains(&"cpp");
    let js = language.extensions.contains(&"js");
    let triple = language.extensions.contains(&"py") || language.extensions.contains(&"toml");
    let bytes = text.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        let start = pos;
        let tail = &bytes[pos..];
        let c = tail[0];
        let kind = if *state != CodeState::Normal {
            consume_state(bytes, &mut pos, state, rust)
        } else if !language.comment.is_empty() && tail.starts_with(language.comment.as_bytes()) {
            pos = bytes.len();
            Token::Comment
        } else if (rust || cpp || js) && tail.starts_with(b"/*") {
            *state = CodeState::Comment(1);
            pos += 2;
            consume_state(bytes, &mut pos, state, rust)
        } else if matches!(c, b'\'' | b'"' | b'`' | b'r' | b'b' | b'R')
            && let Some((open, next)) = multiline_string(tail, rust, cpp, js, triple)
        {
            *state = next;
            pos += open;
            consume_state(bytes, &mut pos, state, rust)
        } else if c == b'"' || c == b'\'' && (!rust || is_rust_char(tail)) {
            pos += 1;
            if !quoted_end(bytes, &mut pos, &[c], true) && rust && c == b'"' {
                *state = CodeState::Quoted(b"\"");
            }
            Token::String
        } else if c.is_ascii_digit() {
            pos += 1 + tail[1..]
                .iter()
                .take_while(|&&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
                .count();
            Token::Number
        } else if c.is_ascii_alphabetic() || c == b'_' {
            pos += 1 + tail[1..]
                .iter()
                .take_while(|&&b| b.is_ascii_alphanumeric() || b == b'_')
                .count();
            if spans.is_none()
                || !language
                    .keywords
                    .split_ascii_whitespace()
                    .any(|k| k == &text[start..pos])
            {
                continue;
            }
            Token::Keyword
        } else {
            pos += 1;
            continue;
        };
        if let Some(spans) = spans.as_mut() {
            spans.push((start..pos, kind));
        }
    }
}

fn is_rust_char(bytes: &[u8]) -> bool {
    let rest = &bytes[1..];
    if rest.starts_with(b"\\") {
        return true;
    }
    let len = rest.first().map_or(0, |&lead| {
        if lead.is_ascii() {
            1
        } else {
            lead.leading_ones() as usize
        }
    });
    len > 0 && rest.get(len) == Some(&b'\'')
}

fn multiline_string(
    tail: &[u8],
    rust: bool,
    cpp: bool,
    js: bool,
    triple: bool,
) -> Option<(usize, CodeState)> {
    if triple {
        for marker in [b"\"\"\"".as_slice(), b"'''".as_slice()] {
            if tail.starts_with(marker) {
                return Some((3, CodeState::Quoted(marker)));
            }
        }
    }
    if js && tail.starts_with(b"`") {
        return Some((1, CodeState::Quoted(b"`")));
    }
    if rust && let Some(rest) = tail.strip_prefix(b"br").or_else(|| tail.strip_prefix(b"r")) {
        let hashes = rest.iter().take_while(|&&b| b == b'#').count();
        if rest.get(hashes) == Some(&b'"') {
            return Some((
                tail.len() - rest.len() + hashes + 1,
                CodeState::RawRust(hashes),
            ));
        }
    }
    if cpp && let Some(rest) = tail.strip_prefix(b"R\"") {
        let len = rest
            .iter()
            .take(17)
            .take_while(|&&b| b.is_ascii_graphic() && !matches!(b, b'(' | b')' | b'\\'))
            .count();
        if len <= 16 && rest.get(len) == Some(&b'(') {
            let mut delimiter = [0; 16];
            delimiter[..len].copy_from_slice(&rest[..len]);
            return Some((3 + len, CodeState::RawCpp { delimiter, len }));
        }
    }
    None
}

fn quoted_end(bytes: &[u8], pos: &mut usize, marker: &[u8], escapes: bool) -> bool {
    while *pos < bytes.len() {
        if bytes[*pos..].starts_with(marker) {
            *pos += marker.len();
            return true;
        }
        *pos += if escapes && bytes[*pos] == b'\\' && *pos + 1 < bytes.len() {
            2
        } else {
            1
        };
    }
    false
}

fn consume_state(
    bytes: &[u8],
    pos: &mut usize,
    state: &mut CodeState,
    nested_comments: bool,
) -> Token {
    match *state {
        CodeState::Comment(mut depth) => {
            while *pos < bytes.len() {
                let tail = &bytes[*pos..];
                if tail.starts_with(b"*/") {
                    *pos += 2;
                    depth -= 1;
                    if depth == 0 {
                        *state = CodeState::Normal;
                        return Token::Comment;
                    }
                } else if nested_comments && tail.starts_with(b"/*") {
                    depth += 1;
                    *pos += 2;
                } else {
                    *pos += 1;
                }
            }
            *state = CodeState::Comment(depth);
            Token::Comment
        }
        CodeState::Quoted(marker) => {
            if quoted_end(bytes, pos, marker, true) {
                *state = CodeState::Normal;
            }
            Token::String
        }
        CodeState::RawRust(hashes) => {
            while quoted_end(bytes, pos, b"\"", false) {
                if bytes[*pos..]
                    .get(..hashes)
                    .is_some_and(|tail| tail.iter().all(|&b| b == b'#'))
                {
                    *pos += hashes;
                    *state = CodeState::Normal;
                    break;
                }
            }
            Token::String
        }
        CodeState::RawCpp { delimiter, len } => {
            let mut close = [0; 18];
            close[0] = b')';
            close[1..=len].copy_from_slice(&delimiter[..len]);
            close[len + 1] = b'"';
            if quoted_end(bytes, pos, &close[..len + 2], false) {
                *state = CodeState::Normal;
            }
            Token::String
        }
        CodeState::Normal => unreachable!(),
    }
}
