use super::*;
use std::{ffi::OsString, fs, os::windows::ffi::OsStrExt, thread, time::Duration};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW},
};

const HELPER: &str = "joytext-update.exe";
const HANDOFF: &str = "--joytext-update-helper";
const CLEANUP_DIR: &str = "JOYTEXT_UPDATE_CLEANUP";
const INSTALL_ERROR: &str = "JOYTEXT_UPDATE_ERROR";

pub(in crate::update) fn install(
    prepared: Prepared,
    files: Vec<PathBuf>,
) -> Result<Option<Command>> {
    let Prepared {
        installation,
        staging,
        payload,
        installed,
        ..
    } = prepared;
    if !payload.is_file() {
        return Err("Missing staged JoyText executable".into());
    }
    let _guard = lock_installation(installation.parent()?, &installation.path, installed)?;
    let helper = staging.path().join(HELPER);
    fs::copy(&installation.path, &helper)?;
    Command::new(helper)
        .arg(HANDOFF)
        .arg(std::process::id().to_string())
        .arg(installed.to_hex().as_str())
        .arg(&installation.path)
        .args(files)
        .spawn()?;
    // The helper owns the staging directory after a successful handoff.
    let _ = staging.keep();
    Ok(None)
}

pub(crate) fn run_helper() -> bool {
    let mut args = env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(HANDOFF)) {
        return false;
    }
    let Ok(exe) = env::current_exe().and_then(|path| path.canonicalize()) else {
        return false;
    };
    if exe.file_name().is_none_or(|name| name != HELPER) {
        return false;
    }
    if let Err(error) = apply_update(&exe, args) {
        let message: Vec<_> = OsString::from(error.to_string())
            .encode_wide()
            .chain([0])
            .collect();
        let title: Vec<_> = "JoyText".encode_utf16().chain([0]).collect();
        // Both strings are NUL-terminated UTF-16 and outlive the call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_ICONERROR,
            )
        };
    }
    true
}

fn apply_update(helper: &Path, mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let pid = args
        .next()
        .and_then(|s| s.to_str()?.parse().ok())
        .ok_or("Invalid update process ID")?;
    let hash = args.next().ok_or("Missing installation fingerprint")?;
    let installed = blake3::Hash::from_hex(hash.as_encoded_bytes())?;
    let path =
        PathBuf::from(args.next().ok_or("Missing JoyText installation path")?).canonicalize()?;
    let stage = helper.parent().ok_or("Missing update staging directory")?;
    if !valid_stage(stage, &path) {
        return Err("Invalid update staging directory".into());
    }
    let payload = stage.join("joytext.new");
    let update = (|| {
        wait_for_parent(pid)?;
        let directory = path.parent().ok_or("Missing installation directory")?;
        let _guard = lock_installation(directory, &path, installed)?;
        fs::rename(&payload, &path)?;
        Ok(())
    })() as Result<()>;

    let mut restart = Command::new(path);
    restart
        .args(args)
        .env(CLEANUP_DIR, stage)
        .env_remove(INSTALL_ERROR);
    if let Err(error) = update {
        restart.env(INSTALL_ERROR, error.to_string());
    }
    restart.spawn()?;
    Ok(())
}

fn wait_for_parent(pid: u32) -> io::Result<()> {
    // The handle is used only to wait for the existing process to release its executable.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            return Ok(());
        }
        return Err(error);
    }
    // The valid handle is closed exactly once after the wait.
    unsafe {
        let result = WaitForSingleObject(handle, 30_000);
        let error = io::Error::last_os_error();
        CloseHandle(handle);
        match result {
            WAIT_OBJECT_0 => Ok(()),
            WAIT_TIMEOUT => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "JoyText did not finish closing",
            )),
            _ => Err(error),
        }
    }
}

fn valid_stage(stage: &Path, target: &Path) -> bool {
    stage.is_absolute()
        && stage.parent() == target.parent()
        && stage.file_name().is_some_and(|name| {
            name.to_str().is_some_and(|name| {
                name.starts_with(STAGE_PREFIX) && name.len() == STAGE_PREFIX.len() + 6
            })
        })
        && stage
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_dir())
}

pub(crate) fn cleanup() -> Option<String> {
    let stage = PathBuf::from(env::var_os(CLEANUP_DIR)?);
    if !valid_stage(&stage, &env::current_exe().ok()?.canonicalize().ok()?) {
        return None;
    }
    // The final process can start before the helper releases its executable. Without a thread
    // for the waiting, the folder keeps what could not be removed yet.
    let _ = thread::Builder::new().spawn(move || {
        let helper = stage.join(HELPER);
        for _ in 0..20 {
            match fs::remove_file(&helper) {
                Ok(()) => break,
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        }
        let _ = fs::remove_file(stage.join("joytext.new"));
        let _ = fs::remove_dir(stage);
    });
    env::var(INSTALL_ERROR).ok()
}
