use super::{LATEST, MAX_METADATA, Release, Result, Update, proxy};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Seek, Write},
    thread,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use ureq::{Body, Error, http::Response};

const CHECK_LIMIT: Duration = Duration::from_secs(60);
const DOWNLOAD_LIMIT: Duration = Duration::from_secs(15 * 60);
const IO_TIMEOUT: Duration = Duration::from_secs(25);

fn transient(error: &Error) -> bool {
    match error {
        Error::Timeout(_)
        | Error::HostNotFound
        | Error::ConnectionFailed
        | Error::StatusCode(408 | 500 | 502 | 503 | 504) => true,
        Error::Io(e) => matches!(
            e.kind(),
            io::ErrorKind::TimedOut
                | io::ErrorKind::UnexpectedEof
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::ConnectionRefused
                | io::ErrorKind::NetworkUnreachable
                | io::ErrorKind::HostUnreachable
        ),
        _ => false,
    }
}

// Only retry transport errors. File I/O, TLS verification, malformed metadata
// and integrity failures must never be treated as transient network problems.
fn retry<T>(limit: Duration, mut attempt: impl FnMut(Duration) -> Result<T>) -> Result<T> {
    let start = Instant::now();
    let mut delays = [Duration::from_millis(300), Duration::from_secs(1)].into_iter();
    loop {
        let remaining = limit
            .checked_sub(start.elapsed())
            .ok_or(Error::Timeout(ureq::Timeout::Global))?;
        match attempt(remaining) {
            Err(e) if e.downcast_ref::<Error>().is_some_and(transient) => {
                let Some(delay) = delays.next().filter(|d| start.elapsed() + *d < limit) else {
                    return Err(e);
                };
                thread::sleep(delay);
            }
            result => return result,
        }
    }
}

fn get(url: &str, accept: &str, offset: u64, remaining: Duration) -> Result<Response<Body>> {
    let agent = crate::http::config(Duration::from_secs(12), remaining, 5).new_agent();
    let mut request = agent
        .get(url)
        .config()
        .proxy(proxy::current())
        .timeout_per_read(Some(IO_TIMEOUT))
        .timeout_per_write(Some(IO_TIMEOUT))
        .timeout_resolve(Some(Duration::from_secs(10)))
        .build()
        .header("Accept", accept);
    if offset != 0 {
        request = request.header("Range", format!("bytes={offset}-"));
    }
    Ok(request.call()?)
}

pub(super) fn latest() -> Result<Release> {
    retry(CHECK_LIMIT, |remaining| {
        let response = get(LATEST, "application/vnd.github+json", 0, remaining)?;
        let mut json = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_METADATA + 1)
            .read_to_end(&mut json)
            .map_err(Error::from)?;
        if json.len() as u64 > MAX_METADATA {
            return Err("Release metadata exceeds the size limit".into());
        }
        Ok(serde_json::from_slice(&json)?)
    })
}

pub(super) fn download(release: &Update) -> Result<NamedTempFile> {
    download_with(release, |offset, remaining| {
        get(&release.url, "application/octet-stream", offset, remaining)
    })
}

pub(super) fn download_with(
    release: &Update,
    mut fetch: impl FnMut(u64, Duration) -> Result<Response<Body>>,
) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new()?;
    let mut hash = Sha256::new();
    retry(DOWNLOAD_LIMIT, |remaining| {
        let offset = file.stream_position()?;
        let offset = if offset < release.size { offset } else { 0 };
        let response = fetch(offset, remaining)?;
        append(response, &mut file, &mut hash, offset, release.size)
    })?;
    if <[u8; 32]>::from(hash.finalize()) != release.sha256 {
        return Err("The update package failed its SHA-256 check".into());
    }
    file.flush()?;
    Ok(file)
}

// Re-open the release URL on each attempt so a redirected, expiring asset URL
// is never cached. A server ignoring Range sends 200 and a complete new body.
fn append(
    response: Response<Body>,
    file: &mut NamedTempFile,
    hash: &mut Sha256,
    offset: u64,
    size: u64,
) -> Result<()> {
    match response.status().as_u16() {
        200 => {
            file.rewind()?;
            file.as_file().set_len(0)?;
            hash.reset();
        }
        206 if offset > 0 => {
            let expected = format!("bytes {offset}-{}/{size}", size - 1);
            if response
                .headers()
                .get("Content-Range")
                .and_then(|v| v.to_str().ok())
                != Some(&expected)
            {
                return Err("Invalid update download range".into());
            }
        }
        _ => return Err("Unexpected update download response".into()),
    }
    let mut reader = response
        .into_body()
        .into_reader()
        .take(size - file.stream_position()? + 1);
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer).map_err(Error::from)?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])?;
        hash.update(&buffer[..read]);
    }
    match reader.limit() {
        0 => Err("The update package exceeds the expected size".into()),
        1 => Ok(()),
        _ => Err(Error::Io(io::ErrorKind::UnexpectedEof.into()).into()),
    }
}
