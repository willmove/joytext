use semver::Version;
use serde::Deserialize;
use std::{
    env,
    fs::File,
    io,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

#[cfg(target_os = "linux")]
pub(crate) mod debian;
mod network;
mod platform;
mod proxy;

pub(crate) const RELEASES: &str = "https://github.com/willmove/joytext/releases";
const LATEST: &str = "https://api.github.com/repos/willmove/joytext/releases/latest";
const MAX_DOWNLOAD: u64 = 128 * 1024 * 1024;
const MAX_METADATA: u64 = 1024 * 1024;
const STAGE_PREFIX: &str = ".joytext-update-";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub(crate) fn timed_out(error: &(dyn std::error::Error + 'static)) -> bool {
    match error.downcast_ref::<ureq::Error>() {
        Some(ureq::Error::Timeout(_) | ureq::Error::StatusCode(408 | 504)) => true,
        Some(ureq::Error::Io(e)) => e.kind() == io::ErrorKind::TimedOut,
        _ => false,
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Installation {
    path: PathBuf,
    kind: platform::Package,
}

impl Installation {
    pub(crate) fn detect() -> Option<Self> {
        if option_env!("JOYTEXT_PACKAGED") != Some("1") {
            return None;
        }
        platform::detect(&env::current_exe().ok()?.canonicalize().ok()?)
    }

    pub(crate) fn check(&self) -> Result<Option<Update>> {
        let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
        network::latest()?.update_for(&current, &self.kind.asset_name())
    }

    pub(crate) fn prepare(&self, release: &Update) -> Result<Downloaded> {
        #[cfg(target_os = "linux")]
        if matches!(self.kind, platform::Package::Debian) {
            let package = debian::Package::prepare(network::download(release)?, release)?;
            return Ok(Downloaded::Debian(package));
        }
        let installed = fingerprint(&self.binary())?;
        let staging = tempfile::Builder::new()
            .prefix(STAGE_PREFIX)
            .tempdir_in(self.parent()?)?;
        let download = network::download(release)?;
        let payload = self.kind.extract(download.path(), staging.path())?;
        Ok(Downloaded::Portable(Prepared {
            installation: self.clone(),
            staging,
            payload,
            installed,
            version: release.version.clone(),
        }))
    }

    fn parent(&self) -> io::Result<&Path> {
        self.path
            .parent()
            .ok_or_else(|| io::Error::other("Installation has no parent directory"))
    }

    fn binary(&self) -> PathBuf {
        self.kind.binary(&self.path)
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Update {
    pub(crate) version: Version,
    url: String,
    size: u64,
    sha256: [u8; 32],
}

impl Release {
    fn update_for(&self, current: &Version, name: &str) -> Result<Option<Update>> {
        if self.draft || self.prerelease {
            return Ok(None);
        }
        let tag = self
            .tag_name
            .strip_prefix('v')
            .ok_or("Invalid release tag")?;
        let version = Version::parse(tag)?;
        if !version.pre.is_empty() || version.cmp_precedence(current).is_le() {
            return Ok(None);
        }
        let asset = self
            .assets
            .iter()
            .find(|asset| asset.name == name)
            .ok_or("The release has no update for this package")?;
        if !(1..=MAX_DOWNLOAD).contains(&asset.size) {
            return Err("Update package exceeds the size limit".into());
        }
        let digest = asset
            .digest
            .as_deref()
            .and_then(|value| value.strip_prefix("sha256:"))
            .filter(|value| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("Missing or invalid SHA-256 digest")?;
        let mut sha256 = [0; 32];
        for (index, byte) in sha256.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&digest[index * 2..index * 2 + 2], 16)?;
        }
        Ok(Some(Update {
            version,
            url: format!("{RELEASES}/download/{}/{name}", self.tag_name),
            size: asset.size,
            sha256,
        }))
    }
}

pub(crate) enum Downloaded {
    Portable(Prepared),
    #[cfg(target_os = "linux")]
    Debian(debian::Package),
}

pub(crate) struct Prepared {
    installation: Installation,
    staging: TempDir,
    payload: PathBuf,
    installed: blake3::Hash,
    pub(crate) version: Version,
}

impl Prepared {
    pub(crate) fn install(self, files: Vec<PathBuf>) -> Result<Option<Command>> {
        platform::install(self, files)
    }
}

/// Starts this installation again, for a restart that is not an update.
pub(crate) fn relaunch() -> io::Result<Command> {
    platform::relaunch()
}

fn fingerprint(path: &Path) -> io::Result<blake3::Hash> {
    let mut hasher = blake3::Hasher::new();
    io::copy(&mut File::open(path)?, &mut hasher)?;
    Ok(hasher.finalize())
}

fn lock_installation(directory: &Path, binary: &Path, installed: blake3::Hash) -> Result<File> {
    // Keep a stable lock across atomic replacements of the executable or bundle.
    let guard = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(".joytext-update.lock"))?;
    guard.try_lock()?;
    if fingerprint(binary)? != installed {
        return Err("The installation changed while the update was being prepared".into());
    }
    Ok(guard)
}

#[cfg(windows)]
pub(crate) use platform::{cleanup, run_helper};

#[cfg(test)]
mod tests;
