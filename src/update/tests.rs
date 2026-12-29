use super::*;
use sha2::{Digest, Sha256};
use std::fs;
use ureq::{Body, Error, Timeout, http::Response};

fn release(tag: &str, data: &[u8]) -> Release {
    let digest = format!("sha256:{:x}", Sha256::digest(data));
    Release {
        tag_name: tag.into(),
        draft: false,
        prerelease: false,
        assets: vec![Asset {
            name: "JoyText-windows-arm64.zip".into(),
            size: data.len() as u64,
            digest: Some(digest),
        }],
    }
}

#[test]
fn stable_release_uses_semver_and_the_exact_package() {
    let name = "JoyText-windows-arm64.zip";
    let current = Version::parse("0.9.0").unwrap();
    let mut candidate = release("v0.10.0", b"package");
    let update = candidate.update_for(&current, name).unwrap().unwrap();
    assert_eq!(
        update.url,
        "https://github.com/willmove/joytext/releases/download/v0.10.0/JoyText-windows-arm64.zip"
    );
    assert!(
        candidate
            .update_for(&current, "JoyText-windows-x64.zip")
            .is_err()
    );
    assert!(
        candidate
            .update_for(&update.version, name)
            .unwrap()
            .is_none()
    );
    candidate.prerelease = true;
    assert!(candidate.update_for(&current, name).unwrap().is_none());
    candidate.prerelease = false;
    candidate.assets[0].digest = None;
    assert!(candidate.update_for(&current, name).is_err());
    candidate.tag_name = "v0.10.0-rc.1".into();
    assert!(candidate.update_for(&current, name).unwrap().is_none());
}

#[test]
fn payload_must_match_the_authenticated_size_and_digest() {
    let update = sample_update();
    let file = network::download_with(&update, |_, _| Ok(full(b"release"))).unwrap();
    assert_eq!(fs::read(file.path()).unwrap(), b"release");
    for corrupt in [b"releaze".as_slice(), b"release!"] {
        let mut calls = 0;
        let result = network::download_with(&update, |_, _| {
            calls += 1;
            Ok(full(corrupt))
        });
        assert!(result.is_err());
        assert_eq!(calls, 1);
    }
}

fn sample_update() -> Update {
    release("v1.0.0", b"release")
        .update_for(&Version::new(0, 1, 0), "JoyText-windows-arm64.zip")
        .unwrap()
        .unwrap()
}

fn full(data: &[u8]) -> Response<Body> {
    Response::new(Body::builder().data(data))
}

fn partial(range: &str, data: &[u8]) -> Response<Body> {
    Response::builder()
        .status(206)
        .header("Content-Range", range)
        .body(Body::builder().data(data))
        .unwrap()
}

#[test]
fn interrupted_download_resumes_or_restarts_and_verifies_the_whole_file() {
    for response in [partial("bytes 3-6/7", b"ease"), full(b"release")] {
        let mut followup = Some(response);
        let mut offsets = Vec::new();
        let file = network::download_with(&sample_update(), |offset, _| {
            offsets.push(offset);
            Ok(if offset == 0 {
                full(b"rel")
            } else {
                followup.take().unwrap()
            })
        })
        .unwrap();
        assert_eq!(offsets, [0, 3]);
        assert_eq!(fs::read(file.path()).unwrap(), b"release");
    }
}

#[test]
fn timeout_during_a_body_read_preserves_the_downloaded_prefix() {
    use std::io::Read;
    struct TimeoutReader;
    impl Read for TimeoutReader {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(Error::Timeout(Timeout::PerRead).into_io())
        }
    }
    let mut first = Some(b"rel".as_slice().chain(TimeoutReader));
    let file = network::download_with(&sample_update(), |offset, _| {
        if let Some(reader) = first.take() {
            return Ok(Response::new(Body::builder().reader(reader)));
        }
        assert_eq!(offset, 3);
        Ok(partial("bytes 3-6/7", b"ease"))
    })
    .unwrap();
    assert_eq!(fs::read(file.path()).unwrap(), b"release");
}

#[test]
fn repeatedly_truncated_download_is_rejected() {
    let mut attempts = 0;
    let result = network::download_with(&sample_update(), |_, _| {
        attempts += 1;
        Ok(full(b"releas"))
    });
    assert!(result.is_err());
    assert_eq!(attempts, 3);
}

#[test]
fn wrong_range_and_corrupt_resumed_data_are_rejected() {
    for response in [
        partial("bytes 2-6/7", b"ease"),
        partial("bytes 3-6/7", b"eaze"),
    ] {
        let mut followup = Some(response);
        let result = network::download_with(&sample_update(), |offset, _| {
            Ok(if offset == 0 {
                full(b"rel")
            } else {
                followup.take().unwrap()
            })
        });
        assert!(result.is_err());
    }
}

#[test]
fn retries_are_bounded_and_only_for_transient_errors() {
    let mut calls = 0;
    let result = network::download_with(&sample_update(), |_, _| {
        calls += 1;
        Err(Error::Timeout(Timeout::Global).into())
    });
    assert!(timed_out(&*result.unwrap_err()));
    assert_eq!(calls, 3);
    for error in [
        Error::StatusCode(403),
        Error::StatusCode(404),
        Error::Tls("certificate"),
    ] {
        let mut response = Some(error);
        let result = network::download_with(&sample_update(), |_, _| {
            Err(response.take().unwrap().into())
        });
        assert!(result.is_err());
    }
}

#[test]
#[ignore = "downloads current desktop packages from GitHub"]
fn live_desktop_downloads() {
    let start = std::time::Instant::now();
    let release = network::latest().unwrap();
    eprintln!("{} metadata in {:?}", release.tag_name, start.elapsed());
    for name in ["JoyText-macos-arm64.zip", "JoyText-windows-x64.zip"] {
        let update = release
            .update_for(&Version::new(0, 0, 0), name)
            .unwrap()
            .unwrap();
        let start = std::time::Instant::now();
        let file = network::download(&update).unwrap();
        assert_eq!(file.as_file().metadata().unwrap().len(), update.size);
        eprintln!("{name} verified in {:?}", start.elapsed());
    }
}

#[test]
fn stale_or_concurrent_installation_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("joytext");
    fs::write(&target, b"old").unwrap();
    let fingerprint = fingerprint(&target).unwrap();
    let guard = lock_installation(dir.path(), &target, fingerprint).unwrap();
    assert!(lock_installation(dir.path(), &target, fingerprint).is_err());
    drop(guard);
    fs::write(&target, b"changed").unwrap();
    assert!(lock_installation(dir.path(), &target, fingerprint).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn system_packages_never_use_portable_updates() {
    assert!(platform::detect(Path::new("/usr/bin/another-editor")).is_none());
    assert!(platform::detect(Path::new("/usr/local/bin/joytext")).is_none());
    let portable = platform::detect(Path::new("/home/user/joytext")).unwrap();
    assert!(matches!(portable.kind, platform::Package::LinuxArchive));
    let deb = platform::Package::Debian.asset_name();
    #[cfg(target_arch = "x86_64")]
    assert_eq!(deb, "JoyText-linux-x86_64.deb");
    let mut candidate = release("v0.3.2", b"deb");
    candidate.assets[0].name = deb.clone();
    let current = Version::parse("0.3.1+uos.1").unwrap();
    assert!(candidate.update_for(&current, &deb).unwrap().is_some());
    candidate.assets[0].name = portable.kind.asset_name();
    assert!(candidate.update_for(&current, &deb).is_err());
}
