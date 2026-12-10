use cpui::Ui;
use std::borrow::Cow;

pub(super) fn copy(ui: &mut Ui<'_>, text: String) {
    #[cfg(target_os = "linux")]
    if wayland::copy(&text) {
        return;
    }
    ui.copy_text(text);
}

pub(super) fn text(ui: &Ui<'_>) -> Option<String> {
    #[cfg(target_os = "linux")]
    if let Ok(text) = wayland::text() {
        return text;
    }
    ui.clipboard_text()
}

pub(super) fn editor_input<'a>(ui: &Ui<'_>, committed: &'a str) -> Option<Cow<'a, str>> {
    #[cfg(target_os = "linux")]
    if ui.input().shortcuts.iter().copied().any(wayland::pastes)
        && let Ok(text) = wayland::text()
    {
        // CPUI may already have supplied an XWayland paste in committed text.
        return text.filter(|text| !text.is_empty()).map(Cow::Owned);
    }
    let _ = ui;
    (!committed.is_empty()).then_some(Cow::Borrowed(committed))
}

#[cfg(target_os = "linux")]
mod wayland {
    use cpui::{Key, KeyCode, Shortcut};
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use std::{
        env,
        io::Read,
        time::{Duration, Instant},
    };
    use wl_clipboard_rs::{
        copy::{MimeType as CopyMime, Options, Source},
        paste::{ClipboardType, Error, MimeType, Seat, get_contents},
    };

    fn in_session() -> bool {
        env::var_os("WAYLAND_DISPLAY").is_some_and(|socket| !socket.is_empty())
    }

    pub fn copy(text: &str) -> bool {
        in_session()
            && Options::new()
                .copy(Source::Bytes(text.as_bytes().into()), CopyMime::Text)
                .is_ok()
    }

    /// A valid empty or non-text selection must not fall back to an older X11 selection.
    pub fn text() -> Result<Option<String>, ()> {
        if !in_session() {
            return Err(());
        }
        match get_contents(ClipboardType::Regular, Seat::Unspecified, MimeType::Text) {
            Ok((pipe, _)) => Ok(read_text(pipe)),
            Err(Error::ClipboardEmpty | Error::NoMimeType) => Ok(None),
            Err(_) => Err(()),
        }
    }

    fn read_text(mut pipe: impl Read + rustix::fd::AsFd) -> Option<String> {
        // Bound the time spent waiting for another application to supply clipboard data.
        const MAX_BYTES: usize = 256 * 1024 * 1024;
        let deadline = Instant::now() + Duration::from_millis(500);
        let mut bytes = Vec::new();
        let mut buffer = [0; 16 * 1024];
        loop {
            let remaining = deadline.checked_duration_since(Instant::now())?;
            let timeout = Timespec {
                tv_sec: 0,
                tv_nsec: remaining.subsec_nanos().into(),
            };
            if poll(&mut [PollFd::new(&pipe, PollFlags::IN)], Some(&timeout)).ok()? == 0 {
                return None;
            }
            let n = pipe.read(&mut buffer).ok()?;
            if n == 0 {
                return String::from_utf8(bytes).ok();
            }
            if bytes.len() + n > MAX_BYTES {
                return None;
            }
            bytes.extend_from_slice(&buffer[..n]);
        }
    }

    pub fn pastes(shortcut: Shortcut) -> bool {
        match shortcut.key {
            KeyCode::Char('v') => shortcut.mods.ctrl,
            KeyCode::Named(Key::Insert) => shortcut.mods.shift && !shortcut.mods.ctrl,
            _ => false,
        }
    }
}
