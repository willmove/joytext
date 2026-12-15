//! Failures while there is no window to show them in: saved in the configuration folder and,
//! when started from the desktop rather than from a terminal, shown in a system dialog.

use crate::desktop::i18n::{InterfaceLanguage, Message as M};
use std::{
    fmt::Display,
    fs::{self, OpenOptions},
    io::{self, IsTerminal, Write as _},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::{
    process::{Command, ExitStatus},
    time::{Duration, Instant},
};

#[cfg(all(test, not(any(target_os = "macos", target_os = "linux"))))]
use std::process::Command;

#[cfg(target_os = "linux")]
use std::ffi::OsStr;

/// A record with what precedes it makes room for the next one past this size.
const MAX_LOG_BYTES: u64 = 16 * 1024;

/// A dialog closes by itself, so a tool that shows none cannot keep JoyText alive.
#[cfg(any(target_os = "macos", target_os = "linux"))]
const DIALOG_TIMEOUT: Duration = Duration::from_secs(600);

/// The title of the dialogs.
const TITLE: &str = "JoyText";

/// Set to keep scripts and tests moving instead of waiting for a dialog.
const NO_DIALOG: &str = "JOYTEXT_NO_DIALOG";

/// A failure is being shown: another inside it is left to the default panic hook.
static SHOWING: AtomicBool = AtomicBool::new(false);

#[derive(Clone)]
pub(crate) struct Report {
    path: PathBuf,
}

impl Report {
    /// `error.log` in the configuration folder `config`, when it can be written.
    pub(crate) fn open(config: Option<PathBuf>) -> Option<Report> {
        let dir = config?;
        fs::create_dir_all(&dir).ok()?;
        Some(Report {
            path: dir.join("error.log"),
        })
    }

    /// The file the records are saved in.
    fn path(&self) -> &Path {
        &self.path
    }

    /// Adds a record: when it was written, what was happening and what went wrong.
    fn append(&self, heading: &str, details: &str) {
        const RECORD_CHARS: usize = 4000;
        let details: String = details.chars().take(RECORD_CHARS).collect();
        let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        else {
            return;
        };
        let record = format!("{}  {heading}\n{details}\n\n", timestamp());
        let length = file.metadata().map_or(0, |metadata| metadata.len());
        // The oldest records make room, so that a failure at every start cannot fill the disk.
        if length + record.len() as u64 > MAX_LOG_BYTES {
            drop(file);
            let _ = fs::write(&self.path, record);
        } else {
            let _ = file.write_all(record.as_bytes());
        }
    }
}

/// The date and time in UTC, such as `2026-12-15T08:30:05Z`, without a calendar library.
fn timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let (year, month, day) = calendar(i64::try_from(seconds / 86_400).unwrap_or(i64::MAX));
    let clock = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        clock / 3600,
        clock / 60 % 60,
        clock % 60
    )
}

/// The year, month and day of a count of days since 1970-01-01.
fn calendar(days: i64) -> (i64, u64, u64) {
    // Howard Hinnant's civil_from_days, which needs no table of month lengths.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month as u64, day as u64)
}

/// The version, the platform and the session variables that tell failures apart.
fn setting() -> String {
    let mut text = format!(
        "JoyText {} on {} {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    for name in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "WAYLAND_SOCKET",
        "XDG_SESSION_TYPE",
        "XDG_RUNTIME_DIR",
        "LANG",
        "JOYTEXT_CONFIG_DIR",
        "FONTCONFIG_FILE",
    ] {
        if let Some(value) = std::env::var_os(name) {
            text.push_str(&format!("\n{name}={}", value.to_string_lossy()));
        }
    }
    text
}

/// The line telling where the details are, when they could be saved.
fn saved_line(report: Option<&Report>, language: InterfaceLanguage) -> String {
    report.map_or_else(String::new, |report| {
        format!(
            "{}\n",
            language.format(M::DetailsSavedTo, &[&report.path().display()])
        )
    })
}

/// Prints a failure and saves it for later reading.
pub(crate) fn record(report: Option<&Report>, heading: &str, error: &dyn Display) {
    let _ = writeln!(io::stderr(), "JoyText: {heading}: {error}");
    if let Some(report) = report {
        report.append(heading, &format!("{error}\n{}", setting()));
    }
}

/// Prints why JoyText could not start, saves it and, unless it was started from a terminal,
/// shows it in a dialog.
pub(crate) fn failed(report: Option<&Report>, error: &dyn Display, language: InterfaceLanguage) {
    SHOWING.store(true, Ordering::Relaxed);
    record(report, "could not start", error);
    // A terminal without a display, as over SSH, gets the way out in writing as well.
    let missing = crate::display::missing();
    let hint = if missing {
        let _ = writeln!(io::stderr(), "{}", language.text(M::NoDisplay));
        format!("\n{}\n", language.text(M::NoDisplay))
    } else {
        String::new()
    };
    let text = format!(
        "{}\n\n{error}\n\n{}{hint}",
        language.text(M::StartFailed),
        saved_line(report, language)
    );
    show(&text);
    SHOWING.store(false, Ordering::Relaxed);
}

/// Saves panics as records too, and shows those on the thread that installed it, since one
/// there ends JoyText.
pub(crate) fn watch_panics(report: Option<Report>) {
    let main = std::thread::current().id();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        if SHOWING.swap(true, Ordering::Relaxed) {
            return;
        }
        let payload = info.payload();
        let message = payload.downcast_ref::<String>().map_or_else(
            || {
                payload
                    .downcast_ref::<&str>()
                    .copied()
                    .unwrap_or("a value that is not a message")
            },
            String::as_str,
        );
        let at = info
            .location()
            .map_or_else(|| "an unknown location".to_owned(), ToString::to_string);
        if let Some(report) = &report {
            report.append(
                "stopped unexpectedly",
                &format!("{message}\nat {at}\n{}", setting()),
            );
        }
        if std::thread::current().id() == main {
            let language = crate::desktop::interface_language();
            show(&format!(
                "{}\n\n{message}\nat {at}\n\n{}",
                language.text(M::Crashed),
                saved_line(report.as_ref(), language)
            ));
        }
        SHOWING.store(false, Ordering::Relaxed);
    }));
}

/// Whether a dialog is in place: not suppressed, not on a terminal that already has the
/// failure, and with a display to show it on.
fn wanted(suppressed: bool, terminal: bool, display: bool) -> bool {
    !(suppressed || terminal) && display
}

/// Whether a dialog is in place for this process.
fn dialog_wanted() -> bool {
    let suppressed = std::env::var_os(NO_DIALOG).is_some_and(|value| !value.is_empty());
    wanted(
        suppressed,
        io::stderr().is_terminal(),
        crate::display::named(),
    )
}

/// Shows `text` under the title JoyText, for as long as the reader needs.
fn show(text: &str) {
    if dialog_wanted() {
        display(text, TITLE);
    }
}

#[cfg(windows)]
fn display(text: &str, title: &str) {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt};
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    // Both strings are NUL-terminated UTF-16 and outlive the call.
    let wide = |text: &str| {
        OsStr::new(text)
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(text).as_ptr(),
            wide(title).as_ptr(),
            MB_ICONERROR,
        )
    };
}

#[cfg(target_os = "macos")]
fn display(text: &str, title: &str) {
    // AppleScript quotes a string by doubling its quotes, after escaping backslashes.
    let quoted = |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\"\""));
    let mut command = Command::new("/usr/bin/osascript");
    command.args([
        "-e",
        &format!("display alert {} message {}", quoted(title), quoted(text)),
    ]);
    wait(&mut command, DIALOG_TIMEOUT);
}

#[cfg(target_os = "linux")]
fn display(text: &str, title: &str) {
    shown_by(dialogs(text, title, std::env::var_os("PATH").as_deref()));
}

/// Has the tools answer in turn until one shows the dialog; whether one did. A tool that
/// ends without showing it, as one that cannot reach the desktop, gives way to the next.
#[cfg(target_os = "linux")]
fn shown_by(commands: Vec<Command>) -> bool {
    commands.into_iter().any(|mut command| {
        wait(&mut command, DIALOG_TIMEOUT).is_some_and(|status| status.success())
    })
}

/// The commands that show `text` under `title` with the desktop's tools, best first.
#[cfg(target_os = "linux")]
fn dialogs(text: &str, title: &str, path: Option<&OsStr>) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut tool = |program: &str, args: &[&str]| {
        if let Some(found) = program_in(program, path) {
            let mut command = Command::new(found);
            command.args(args);
            commands.push(command);
        }
    };
    tool(
        "zenity",
        &[
            "--error",
            &format!("--title={title}"),
            &format!("--text={text}"),
        ],
    );
    tool("kdialog", &["--title", title, "--error", text]);
    tool("xdialog", &["--title", title, "--msgbox", text, "0", "0"]);
    tool(
        "xmessage",
        &["-center", "-buttons", "OK:0", &format!("{title}\n\n{text}")],
    );
    // A notification needs no click, so it ends at once.
    tool(
        "notify-send",
        &["--urgency=critical", "--app-name=JoyText", title, text],
    );
    commands
}

/// The executable program `name` in the folders of `path`, a `PATH` value.
#[cfg(target_os = "linux")]
fn program_in(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(path?).find_map(|folder| {
        let candidate = folder.join(name);
        let metadata = candidate.metadata().ok()?;
        (metadata.is_file() && metadata.permissions().mode() & 0o111 != 0).then_some(candidate)
    })
}

/// Runs `command` until it ends or `timeout` passes. `None` when it could not start or had to
/// be stopped.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn wait(command: &mut Command, timeout: Duration) -> Option<ExitStatus> {
    let mut child = command.spawn().ok()?;
    let until = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_calendar_dates_in_utc() {
        assert_eq!(calendar(0), (1970, 1, 1));
        assert_eq!(calendar(19_723), (2024, 1, 1));
        assert_eq!(calendar(19_782), (2024, 2, 29));
        assert_eq!(calendar(20_819), (2027, 1, 1));
        let now = timestamp();
        assert!(
            now.len() == 20 && now.ends_with('Z') && now.as_bytes()[10] == b'T',
            "{now}"
        );
    }

    #[test]
    fn records_keep_the_newest_failures_within_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let report = Report::open(Some(dir.path().to_path_buf())).unwrap();
        assert!(!dir.path().join("error.log").exists());
        for index in 0..40 {
            report.append(&format!("failure {index}"), &"x".repeat(1000));
        }
        let log = fs::read_to_string(report.path()).unwrap();
        assert!(fs::metadata(report.path()).unwrap().len() <= MAX_LOG_BYTES);
        assert!(log.contains("failure 39") && !log.contains("failure 0\n"));
    }

    #[test]
    fn an_unwritable_folder_leaves_no_report() {
        // A file stands where the folder of settings should be, on every system.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        fs::write(&file, "{}").unwrap();
        assert!(Report::open(Some(file)).is_none());
        assert!(Report::open(None).is_none());
    }

    #[test]
    fn dialogs_need_a_display_and_stay_away_from_terminals() {
        assert!(wanted(false, false, true));
        assert!(!wanted(true, false, true));
        assert!(!wanted(false, true, true));
        assert!(!wanted(false, false, false));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_first_desktop_tool_shows_the_text_and_receives_it_whole() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let tool = bin.join("zenity");
        fs::write(
            &tool,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$JOYTEXT_TEST_OUT\"\n",
        )
        .unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        // A file that is not executable is not a tool.
        fs::write(bin.join("kdialog"), "#!/bin/sh\nexit 1\n").unwrap();

        let path = std::env::join_paths([bin, dir.path().join("nowhere")]).unwrap();
        let text = "A line\nwith \"quotes\" and a \\ backslash, 中文";
        let commands = dialogs(text, "JoyText", Some(path.as_os_str()));
        assert_eq!(commands.len(), 1);
        let out = dir.path().join("out");
        let mut zenity = commands.into_iter().next().unwrap();
        zenity.env("JOYTEXT_TEST_OUT", &out);
        assert!(
            wait(&mut zenity, Duration::from_secs(10))
                .unwrap()
                .success()
        );
        assert_eq!(
            fs::read_to_string(&out).unwrap(),
            format!("--error\n--title=JoyText\n--text={text}\n")
        );
        assert!(dialogs(text, "JoyText", None).is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_tool_that_ends_without_showing_the_dialog_gives_way_to_the_next() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let out = dir.path().join("out");
        // The first tool ends in a failure, as one that cannot reach the desktop does.
        for (name, ending) in [("zenity", "exit 1"), ("kdialog", "")] {
            let tool = bin.join(name);
            fs::write(
                &tool,
                format!("#!/bin/sh\necho {name} >> \"$JOYTEXT_TEST_OUT\"\n{ending}\n"),
            )
            .unwrap();
            fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let path = std::env::join_paths([bin]).unwrap();
        let commands = dialogs("A failure", "JoyText", Some(path.as_os_str()));
        assert_eq!(commands.len(), 2);
        let prepared = commands
            .into_iter()
            .map(|mut command| {
                command.env("JOYTEXT_TEST_OUT", &out);
                command
            })
            .collect();
        assert!(shown_by(prepared));
        assert_eq!(fs::read_to_string(&out).unwrap(), "zenity\nkdialog\n");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_tool_that_never_shows_a_dialog_is_stopped() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("stuck");
        fs::write(&tool, "#!/bin/sh\nsleep 60\n").unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        let started = Instant::now();
        assert_eq!(
            wait(&mut Command::new(tool), Duration::from_millis(300)),
            None
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_panic_is_recorded_in_a_child_process() {
        // A panic hook can only be replaced, not removed, so the test runs itself again.
        const CHILD: &str = "JOYTEXT_TEST_REPORT";
        if let Some(dir) = std::env::var_os(CHILD) {
            let report = Report::open(Some(PathBuf::from(dir))).unwrap();
            watch_panics(Some(report.clone()));
            let caught = std::panic::catch_unwind(|| panic!("boom {value}", value = 7));
            assert!(caught.is_err());
            let log = fs::read_to_string(report.path()).unwrap();
            assert!(log.contains("boom 7"), "{log}");
            assert!(log.contains("stopped unexpectedly"), "{log}");
            assert!(log.contains("report.rs"), "{log}");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "report::tests::a_panic_is_recorded_in_a_child_process",
                "--nocapture",
            ])
            .env(CHILD, dir.path())
            .env(NO_DIALOG, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
