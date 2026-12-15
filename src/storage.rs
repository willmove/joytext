use crate::document::{Document, Encoding, Snapshot};
use encoding_rs::{GB18030, UTF_16BE, UTF_16LE};
use std::{
    borrow::Cow,
    fmt,
    fs::File,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub type Fingerprint = blake3::Hash;

pub struct Loaded {
    pub document: Document,
    pub path: PathBuf,
    pub fingerprint: Fingerprint,
}

#[derive(Clone, Copy)]
pub enum Expected {
    Original(Fingerprint),
    New,
    ConfirmedOverwrite,
}

pub fn resolve(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Ok(path) => Ok(path),
        Err(err) if err.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {
            let absolute = std::path::absolute(path)?;
            let parent = absolute.parent().ok_or(err)?;
            Ok(parent.canonicalize()?.join(
                absolute
                    .file_name()
                    .ok_or_else(|| invalid(StorageError::NeedFilename))?,
            ))
        }
        Err(err) => Err(err),
    }
}

#[derive(Debug)]
pub enum StorageError {
    NeedFilename,
    Utf32,
    InvalidUtf8Bom,
    InvalidUtf16Le,
    InvalidUtf16Be,
    Undecodable,
    LossyEncoding,
    BinaryFile,
    CharacterNotEncodable,
    MissingParent,
    ReadOnlyFile,
    ExternalChange,
    NotRegularFile,
    TooLarge,
    OutOfMemory,
}

/// The largest file JoyText opens. A document takes a few times its size in memory, so
/// 32-bit processes, which cannot address 4 GiB, get a quarter of the limit.
pub const MAX_FILE_BYTES: u64 = if usize::BITS == 32 {
    256 << 20
} else {
    1 << 30
};

/// A size limit for messages, such as `1 GiB` or `256 MiB`.
pub fn size_label(bytes: u64) -> String {
    if bytes.is_multiple_of(1 << 30) {
        format!("{} GiB", bytes >> 30)
    } else {
        format!("{} MiB", bytes >> 20)
    }
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NeedFilename => "需要文件名",
            Self::Utf32 => "此文件使用 UTF-32",
            Self::InvalidUtf8Bom => "UTF-8 BOM 后含有无效字节",
            Self::InvalidUtf16Le => "UTF-16 LE 内容损坏",
            Self::InvalidUtf16Be => "UTF-16 BE 内容损坏",
            Self::Undecodable => "无法按 UTF-8 或 GB18030 解码",
            Self::LossyEncoding => "旧编码无法无损往返",
            Self::BinaryFile => "含二进制控制字符，无法作为文本打开",
            Self::CharacterNotEncodable => "所选编码无法表示文档中的字符",
            Self::MissingParent => "缺少父目录",
            Self::ReadOnlyFile => "目标文件为只读",
            Self::ExternalChange => "磁盘文件已被其他程序修改，请另存为或重新打开",
            Self::NotRegularFile => "不是普通文件",
            Self::TooLarge => "文件超出 JoyText 可打开的大小",
            Self::OutOfMemory => "内存不足，无法打开文件",
        })
    }
}

impl std::error::Error for StorageError {}

fn invalid(message: StorageError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn decode(bytes: &[u8]) -> io::Result<(Cow<'_, str>, Encoding)> {
    let (text, encoding) =
        if bytes.starts_with(&[0xff, 0xfe, 0, 0]) || bytes.starts_with(&[0, 0, 0xfe, 0xff]) {
            return Err(invalid(StorageError::Utf32));
        } else if let Some(rest) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
            (
                Cow::Borrowed(
                    std::str::from_utf8(rest).map_err(|_| invalid(StorageError::InvalidUtf8Bom))?,
                ),
                Encoding::Utf8Bom,
            )
        } else if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
            (
                UTF_16LE
                    .decode_without_bom_handling_and_without_replacement(rest)
                    .ok_or_else(|| invalid(StorageError::InvalidUtf16Le))?,
                Encoding::Utf16Le,
            )
        } else if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
            (
                UTF_16BE
                    .decode_without_bom_handling_and_without_replacement(rest)
                    .ok_or_else(|| invalid(StorageError::InvalidUtf16Be))?,
                Encoding::Utf16Be,
            )
        } else if let Ok(text) = std::str::from_utf8(bytes) {
            (Cow::Borrowed(text), Encoding::Utf8)
        } else {
            let text = GB18030
                .decode_without_bom_handling_and_without_replacement(bytes)
                .ok_or_else(|| invalid(StorageError::Undecodable))?;
            // Some legacy byte sequences alias the same character. Open only lossless fallbacks.
            if GB18030.encode(&text).0.as_ref() != bytes {
                return Err(invalid(StorageError::LossyEncoding));
            }
            (text, Encoding::Gb18030)
        };
    if text
        .bytes()
        .any(|b| b < 0x20 && !matches!(b, b'\t' | b'\r' | b'\n' | 0x0b | 0x0c | 0x1b))
    {
        return Err(invalid(StorageError::BinaryFile));
    }
    Ok((text, encoding))
}

pub fn load(path: &Path) -> io::Result<Loaded> {
    let path = resolve(path)?;
    let file = match File::open(&path) {
        Ok(file) => file,
        // Windows refuses to open a folder for reading at all.
        Err(_) if path.is_dir() => return Err(invalid(StorageError::NotRegularFile)),
        Err(error) => return Err(error),
    };
    // Pipes and devices never end, and a folder is not a document.
    if !file.metadata()?.is_file() {
        return Err(invalid(StorageError::NotRegularFile));
    }
    let bytes = read_within(&file, MAX_FILE_BYTES)?;
    let (text, encoding) = decode(&bytes)?;
    Ok(Loaded {
        document: Document::new(&text, encoding),
        path,
        fingerprint: blake3::hash(&bytes),
    })
}

/// The bytes of the open `file`, and an error once they pass `limit`, however large the file is
/// or grows. The room is reserved up front, so that a lack of memory is an error rather than the
/// end of the process.
pub fn read_within(file: &File, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(file.metadata()?.len().min(limit) as usize)
        .map_err(|_| invalid(StorageError::OutOfMemory))?;
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid(StorageError::TooLarge));
    }
    Ok(bytes)
}

pub fn encode(snapshot: &Snapshot, mut write: impl Write) -> io::Result<()> {
    use Encoding::*;
    match snapshot.encoding {
        Utf8Bom => write.write_all(&[0xef, 0xbb, 0xbf])?,
        Utf16Le => write.write_all(&[0xff, 0xfe])?,
        Utf16Be => write.write_all(&[0xfe, 0xff])?,
        _ => {}
    }
    let mut buffer = Vec::new();
    for chunk in snapshot.text.chunks() {
        match snapshot.encoding {
            Utf8 | Utf8Bom => write.write_all(chunk.as_bytes())?,
            Utf16Le | Utf16Be => {
                buffer.clear();
                for unit in chunk.encode_utf16() {
                    buffer.extend(if snapshot.encoding == Utf16Le {
                        unit.to_le_bytes()
                    } else {
                        unit.to_be_bytes()
                    });
                }
                write.write_all(&buffer)?;
            }
            Gb18030 => {
                let (bytes, _, failed) = GB18030.encode(chunk);
                if failed {
                    return Err(invalid(StorageError::CharacterNotEncodable));
                }
                write.write_all(&bytes)?;
            }
        }
    }
    Ok(())
}

fn fingerprint(mut reader: impl Read) -> io::Result<Fingerprint> {
    let mut hash = blake3::Hasher::new();
    io::copy(&mut reader, &mut hash)?;
    Ok(hash.finalize())
}

pub fn save(path: &Path, expected: Expected, snapshot: &Snapshot) -> io::Result<Fingerprint> {
    let path = resolve(path)?;
    let expected = match expected {
        Expected::ConfirmedOverwrite => match File::open(&path) {
            Ok(file) => Expected::Original(fingerprint(file)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Expected::New,
            Err(e) => return Err(e),
        },
        other => other,
    };
    let mut temp = NamedTempFile::new_in(
        path.parent()
            .ok_or_else(|| invalid(StorageError::MissingParent))?,
    )?;
    if let Ok(metadata) = path.metadata() {
        if metadata.permissions().readonly() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                StorageError::ReadOnlyFile,
            ));
        }
        temp.as_file().set_permissions(metadata.permissions())?;
    }
    let mut hash = blake3::Hasher::new();
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        struct HashWriter<'a, W>(&'a mut W, &'a mut blake3::Hasher);
        impl<W: Write> Write for HashWriter<'_, W> {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                let n = self.0.write(bytes)?;
                self.1.update(&bytes[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> io::Result<()> {
                self.0.flush()
            }
        }
        encode(snapshot, HashWriter(&mut writer, &mut hash))?;
        writer.flush()?;
    }
    temp.as_file().sync_all()?;
    match expected {
        Expected::Original(previous) => {
            if fingerprint(File::open(&path)?)? != previous {
                return Err(io::Error::other(StorageError::ExternalChange));
            }
            temp.persist(path)?;
        }
        Expected::New => {
            temp.persist_noclobber(path)?;
        }
        Expected::ConfirmedOverwrite => unreachable!("resolved before writing"),
    }
    Ok(hash.finalize())
}
