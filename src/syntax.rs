use std::{ops::Range, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Language {
    pub name: &'static str,
    pub extensions: &'static [&'static str],
    pub comment: &'static str,
    pub keywords: &'static str,
}

pub const PLAIN: Language = Language {
    name: "纯文本",
    extensions: &[],
    comment: "",
    keywords: "",
};
pub const LANGUAGES: &[Language] = &[
    Language {
        name: "Rust",
        extensions: &["rs"],
        comment: "//",
        keywords: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while",
    },
    Language {
        name: "Python",
        extensions: &["py", "pyw"],
        comment: "#",
        keywords: "and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return True try while with yield",
    },
    Language {
        name: "JavaScript / TypeScript",
        extensions: &["js", "ts", "jsx", "tsx", "mjs", "cjs"],
        comment: "//",
        keywords: "as async await break case catch class const continue default else enum export extends false for from function if implements import in interface let new null of return static switch this throw true try type typeof undefined var while yield",
    },
    Language {
        name: "C / C++",
        extensions: &["c", "cc", "cpp", "h", "hpp"],
        comment: "//",
        keywords: "auto bool break case char class const constexpr continue default do double else enum extern false float for if include int long namespace new nullptr private public return short signed sizeof static struct switch template true typedef unsigned using virtual void while",
    },
    Language {
        name: "JSON",
        extensions: &["json", "jsonl"],
        comment: "",
        keywords: "true false null",
    },
    Language {
        name: "TOML",
        extensions: &["toml"],
        comment: "#",
        keywords: "true false",
    },
    Language {
        name: "YAML",
        extensions: &["yaml", "yml"],
        comment: "#",
        keywords: "true false null yes no",
    },
    Language {
        name: "Shell",
        extensions: &["sh", "bash", "zsh"],
        comment: "#",
        keywords: "case do done echo elif else esac exit export fi for function if in local return then until while",
    },
];

pub fn detect(path: Option<&Path>) -> &'static Language {
    let ext = path
        .and_then(Path::extension)
        .and_then(|s| s.to_str())
        .unwrap_or("");
    LANGUAGES
        .iter()
        .find(|l| l.extensions.iter().any(|e| e.eq_ignore_ascii_case(ext)))
        .unwrap_or(&PLAIN)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Keyword,
    String,
    Number,
    Comment,
}

// Token ranges are bytes. Only ASCII punctuation and identifiers change the lexer state.
pub fn tokens(text: &str, language: &Language) -> Vec<(Range<usize>, Token)> {
    let mut spans = Vec::new();
    if language == &PLAIN {
        return spans;
    }
    let bytes = text.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        let start = pos;
        let c = bytes[pos];
        pos += 1;
        let kind = if !language.comment.is_empty()
            && bytes[start..].starts_with(language.comment.as_bytes())
        {
            pos = bytes.len();
            Token::Comment
        } else if matches!(c, b'\'' | b'"' | 96) {
            while pos < bytes.len() {
                let ch = bytes[pos];
                pos += 1;
                if ch == c {
                    break;
                }
                if ch == b'\\' && pos < bytes.len() {
                    pos += 1;
                }
            }
            Token::String
        } else if c.is_ascii_digit() {
            while pos < bytes.len()
                && (bytes[pos].is_ascii_alphanumeric() || matches!(bytes[pos], b'.' | b'_'))
            {
                pos += 1;
            }
            Token::Number
        } else if c.is_ascii_alphabetic() || c == b'_' {
            while pos < bytes.len() && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_') {
                pos += 1;
            }
            if !language
                .keywords
                .split_ascii_whitespace()
                .any(|k| k == &text[start..pos])
            {
                continue;
            }
            Token::Keyword
        } else {
            continue;
        };
        spans.push((start..pos, kind));
    }
    spans
}
