use super::*;
use tempfile::NamedTempFile;

pub(crate) const BINARY: &str = "/usr/bin/joytext";
const HELPER: &str = "/usr/lib/joytext/install-update";
const PKEXEC: &str = "/usr/bin/pkexec";

pub(super) fn supported(exe: &Path) -> bool {
    // Only our .deb installs the helper. Other system packages stay externally managed.
    exe == Path::new(BINARY)
        && [
            HELPER,
            PKEXEC,
            "/usr/bin/apt-get",
            "/usr/bin/dpkg-query",
            "/usr/bin/dpkg-deb",
        ]
        .iter()
        .all(|path| Path::new(path).is_file())
}

pub(crate) struct Package {
    file: NamedTempFile,
    sha256: String,
    pub(crate) version: Version,
}

impl Package {
    pub(super) fn prepare(file: NamedTempFile, release: &Update) -> Result<Self> {
        let installed = Command::new("/usr/bin/dpkg-query")
            .args([
                "--show",
                "--showformat=${Status} ${Version} ${Architecture}",
                "joytext",
            ])
            .output()?;
        let candidate = Command::new("/usr/bin/dpkg-deb")
            .args([
                "--show",
                "--showformat=${Package} ${Version} ${Architecture}",
            ])
            .arg(file.path())
            .output()?;
        if !installed.status.success() || !candidate.status.success() {
            return Err("Could not read JoyText package information".into());
        }
        validate(
            std::str::from_utf8(&installed.stdout)?,
            std::str::from_utf8(&candidate.stdout)?,
            env!("CARGO_PKG_VERSION"),
            &release.version,
        )?;
        Ok(Self {
            file,
            sha256: release
                .sha256
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            version: release.version.clone(),
        })
    }

    // pkexec prompts through the desktop agent. The helper receives an open file,
    // never a user-controlled pathname to resolve with administrator privileges.
    pub(crate) fn install(&self) -> Result<bool> {
        let output = Command::new(PKEXEC)
            .args([
                "--disable-internal-agent",
                HELPER,
                &self.sha256,
                env!("CARGO_PKG_VERSION"),
            ])
            .arg(self.version.to_string())
            .stdin(self.file.reopen()?)
            .output()?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(126) => Ok(false), // The user dismissed the authorization dialog.
            _ => {
                let reason = String::from_utf8_lossy(&output.stderr);
                Err(reason
                    .trim()
                    .lines()
                    .last()
                    .unwrap_or("Could not install the JoyText package")
                    .to_owned()
                    .into())
            }
        }
    }
}

fn validate(installed: &str, candidate: &str, current: &str, version: &Version) -> Result<()> {
    let arch = installed
        .strip_prefix(&format!("install ok installed {current} "))
        .filter(|arch| !arch.is_empty() && !arch.contains(char::is_whitespace))
        .ok_or("The JoyText installation changed or is on hold")?;
    if candidate != format!("joytext {version} {arch}") {
        return Err("Unexpected package name, version or architecture".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accepts_the_expected_upgrade_for_the_installed_package() {
        let installed = "install ok installed 0.3.1 amd64";
        let candidate = "joytext 0.3.2 amd64";
        let check = |old: &str, new: &str| validate(old, new, "0.3.1", &Version::new(0, 3, 2));
        check(installed, candidate).unwrap();
        for invalid in [
            "other 0.3.2 amd64",
            "joytext 0.3.1 amd64",
            "joytext 0.3.2 arm64",
        ] {
            assert!(check(installed, invalid).is_err());
        }
        for invalid in [
            "install ok installed 0.3.3 amd64",
            "hold ok installed 0.3.1 amd64",
            "install ok unpacked 0.3.1 amd64",
        ] {
            assert!(check(invalid, candidate).is_err());
        }
    }
}
