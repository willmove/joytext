use super::*;
#[cfg(target_os = "linux")]
use std::fs;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) use windows::install;
#[cfg(windows)]
pub(crate) use windows::{cleanup, run_helper};

#[derive(Clone, Copy, Debug)]
pub(super) enum Package {
    #[cfg(windows)]
    Windows,
    #[cfg(target_os = "macos")]
    Mac,
    #[cfg(target_os = "linux")]
    AppImage { extracted: bool },
    #[cfg(target_os = "linux")]
    LinuxArchive,
    #[cfg(target_os = "linux")]
    Debian,
}

impl Package {
    pub(super) fn asset_name(self) -> String {
        let arch = match env::consts::ARCH {
            #[cfg(target_os = "linux")]
            "x86" => "i686",
            #[cfg(target_os = "linux")]
            "arm" => "armv7",
            #[cfg(all(target_os = "linux", target_endian = "little"))]
            "powerpc64" => "powerpc64le",
            arch => arch,
        };
        match self {
            #[cfg(windows)]
            Self::Windows => {
                let arch = match arch {
                    "x86_64" => "x64",
                    "aarch64" => "arm64",
                    _ => arch,
                };
                format!("JoyText-windows-{arch}.zip")
            }
            #[cfg(target_os = "macos")]
            Self::Mac => {
                let arch = if arch == "aarch64" { "arm64" } else { arch };
                format!("JoyText-macos-{arch}.zip")
            }
            #[cfg(target_os = "linux")]
            Self::AppImage { .. } => format!("JoyText-linux-{arch}.AppImage"),
            #[cfg(target_os = "linux")]
            Self::Debian => format!("JoyText-linux-{arch}.deb"),
            #[cfg(target_os = "linux")]
            Self::LinuxArchive => {
                let target = if cfg!(target_env = "musl") {
                    "linux-musl"
                } else {
                    "linux"
                };
                format!("JoyText-{target}-{arch}.tar.gz")
            }
        }
    }

    pub(super) fn binary(self, path: &Path) -> PathBuf {
        #[cfg(target_os = "macos")]
        if matches!(self, Self::Mac) {
            return path.join("Contents/MacOS/joytext");
        }
        path.to_owned()
    }

    pub(super) fn extract(self, download: &Path, staging: &Path) -> Result<PathBuf> {
        match self {
            #[cfg(windows)]
            Self::Windows => {
                let mut archive = zip::ZipArchive::new(File::open(download)?)?;
                let entry = archive.by_name("joytext.exe")?;
                if !entry.is_file() {
                    return Err("The ZIP does not contain the JoyText executable".into());
                }
                extract_file(entry, staging.join("joytext.new"))
            }
            #[cfg(target_os = "macos")]
            Self::Mac => {
                let output = Command::new("/usr/bin/ditto")
                    .args(["-x", "-k"])
                    .arg(download)
                    .arg(staging)
                    .output()?;
                check_output(output)?;
                let bundle = staging.join("JoyText.app");
                if !bundle.symlink_metadata()?.is_dir()
                    || !self.binary(&bundle).symlink_metadata()?.is_file()
                {
                    return Err("The ZIP does not contain a JoyText application bundle".into());
                }
                let output = Command::new("/usr/bin/codesign")
                    .args(["--verify", "--strict", "-R=identifier com.willmove.joytext"])
                    .arg(&bundle)
                    .output()?;
                check_output(output)?;
                Ok(bundle)
            }
            #[cfg(target_os = "linux")]
            Self::AppImage { .. } => {
                extract_file(File::open(download)?, staging.join("joytext.new"))
            }
            #[cfg(target_os = "linux")]
            Self::Debian => Err("Debian packages must be installed by APT".into()),
            #[cfg(target_os = "linux")]
            Self::LinuxArchive => {
                let mut archive =
                    tar::Archive::new(flate2::read::GzDecoder::new(File::open(download)?));
                for entry in archive.entries()? {
                    let entry = entry?;
                    if entry.path()? == Path::new("joytext")
                        && entry.header().entry_type().is_file()
                    {
                        return extract_file(entry, staging.join("joytext.new"));
                    }
                }
                Err("The archive does not contain the JoyText executable".into())
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn extract_file(reader: impl io::Read, payload: PathBuf) -> Result<PathBuf> {
    let mut file = File::create_new(&payload)?;
    let size = io::copy(&mut reader.take(MAX_DOWNLOAD + 1), &mut file)?;
    if !(1..=MAX_DOWNLOAD).contains(&size) {
        return Err("Invalid extracted executable size".into());
    }
    file.sync_all()?;
    Ok(payload)
}

#[cfg(target_os = "macos")]
fn check_output(output: std::process::Output) -> Result<()> {
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr)
            .trim()
            .to_owned()
            .into())
    }
}

pub(super) fn detect(exe: &Path) -> Option<Installation> {
    #[cfg(windows)]
    let (path, kind) = (exe.to_owned(), Package::Windows);

    #[cfg(target_os = "macos")]
    let (path, kind) = {
        let bundle = exe.ancestors().nth(3)?;
        let kind = Package::Mac;
        if bundle.extension()? != "app" || kind.binary(bundle) != exe {
            return None;
        }
        (bundle.to_owned(), kind)
    };

    #[cfg(target_os = "linux")]
    let (path, kind) = {
        if let Some(dir) = env::var_os("APPDIR")
            .map(PathBuf::from)
            .filter(|dir| dir.join("usr/bin/joytext").canonicalize().ok().as_deref() == Some(exe))
        {
            let image = PathBuf::from(env::var_os("APPIMAGE")?)
                .canonicalize()
                .ok()?;
            let extracted = env::var_os("APPIMAGE_EXTRACT_AND_RUN").is_some()
                || dir
                    .file_name()?
                    .as_encoded_bytes()
                    .starts_with(b"appimage_extracted_");
            (image, Package::AppImage { extracted })
        } else if debian::supported(exe) {
            (exe.to_owned(), Package::Debian)
        } else if exe.starts_with("/usr") || exe.starts_with("/bin") {
            // Never replace a system executable with a portable build.
            return None;
        } else {
            (exe.to_owned(), Package::LinuxArchive)
        }
    };

    Some(Installation { path, kind })
}

#[cfg(unix)]
pub(super) fn install(prepared: Prepared, files: Vec<PathBuf>) -> Result<Option<Command>> {
    let Prepared {
        installation,
        staging,
        payload,
        installed,
        ..
    } = prepared;
    let binary = installation.binary();
    let guard = lock_installation(installation.parent()?, &binary, installed)?;
    replace(&payload, &installation.path)?;
    let mut restart = Command::new(binary);
    #[cfg(target_os = "linux")]
    if let Package::AppImage { extracted } = installation.kind {
        restart = appimage(&installation.path, extracted);
    }
    restart.args(files);
    drop(guard);
    drop(staging);
    Ok(Some(restart))
}

/// The command that runs the AppImage `image` again: the runtime's variables belong to the run
/// that is ending, and `extracted` asks for one without FUSE.
#[cfg(target_os = "linux")]
pub(crate) fn appimage(image: &Path, extracted: bool) -> Command {
    let mut command = Command::new(image);
    for key in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
        command.env_remove(key);
    }
    if extracted {
        command.env("APPIMAGE_EXTRACT_AND_RUN", "1");
    }
    command
}

/// Starts JoyText again from its executable, for a restart that is not an update.
#[cfg(not(target_os = "linux"))]
pub(crate) fn relaunch() -> io::Result<Command> {
    Ok(Command::new(env::current_exe()?))
}

/// Starts JoyText the way it was started, for a restart that is not an update: from its
/// AppImage when it runs from one, because the mount ends with this process, else from the
/// executable.
#[cfg(target_os = "linux")]
pub(crate) fn relaunch() -> io::Result<Command> {
    let exe = env::current_exe()?;
    if let (Some(dir), Some(image)) = (env::var_os("APPDIR"), env::var_os("APPIMAGE"))
        && exe.starts_with(&dir)
    {
        let extracted = env::var_os("APPIMAGE_EXTRACT_AND_RUN").is_some()
            || Path::new(&dir)
                .file_name()
                .is_some_and(|name| name.as_encoded_bytes().starts_with(b"appimage_extracted_"));
        return Ok(appimage(Path::new(&image), extracted));
    }
    Ok(Command::new(exe))
}

#[cfg(target_os = "linux")]
fn replace(payload: &Path, path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)?.permissions().mode() & 0o777;
    fs::set_permissions(payload, fs::Permissions::from_mode(mode))?;
    fs::rename(payload, path)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn replace(payload: &Path, path: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let payload = CString::new(payload.as_os_str().as_bytes())?;
    let path = CString::new(path.as_os_str().as_bytes())?;
    // Both paths are on the same volume and remain valid for the syscall.
    if unsafe { libc::renamex_np(payload.as_ptr(), path.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    use std::fs;

    #[test]
    fn replacement_keeps_the_installation_path() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("original");
        let staged = dir.path().join("new");

        #[cfg(target_os = "macos")]
        {
            fs::create_dir(&target).unwrap();
            fs::create_dir(&staged).unwrap();
            fs::write(target.join("marker"), "old").unwrap();
            fs::write(staged.join("marker"), "new").unwrap();
            replace(&staged, &target).unwrap();
            assert_eq!(fs::read_to_string(target.join("marker")).unwrap(), "new");
            assert_eq!(fs::read_to_string(staged.join("marker")).unwrap(), "old");
        }

        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(&target, "old").unwrap();
            fs::write(&staged, "new").unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
            replace(&staged, &target).unwrap();
            assert_eq!(fs::read_to_string(&target).unwrap(), "new");
            assert_eq!(
                fs::metadata(&target).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
    }
}
