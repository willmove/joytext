use super::*;
use std::fs;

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
    let data = b"release";
    let update = release("v1.0.0", data)
        .update_for(&Version::new(0, 1, 0), "JoyText-windows-arm64.zip")
        .unwrap()
        .unwrap();
    let mut output = Vec::new();
    verified_copy(data.as_slice(), &mut output, &update).unwrap();
    assert_eq!(output, data);
    for corrupt in [b"releaze".as_slice(), b"releas", b"release!"] {
        assert!(verified_copy(corrupt, io::sink(), &update).is_err());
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
