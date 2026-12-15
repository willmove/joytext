//! Reaching a display server on Linux. winit takes Wayland when `WAYLAND_DISPLAY` or
//! `WAYLAND_SOCKET` is set and X11 otherwise, and gives up when that connection fails: a
//! leftover Wayland name, as after a compositor ends, keeps JoyText from the X server that
//! still answers. JoyText then starts again through the other one.

use std::process::Command;

#[cfg(target_os = "linux")]
use std::{env, path::PathBuf};

/// Set for the process started through another server, which reports a failure instead of
/// switching again.
pub(crate) const SWITCHED: &str = "JOYTEXT_DISPLAY_SWITCH";

/// A display server JoyText can start through. Elsewhere than Linux there is no second one
/// to choose, so its names are never constructed there.
#[cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, reason = "no second display server to choose")
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Server {
    X11,
    Wayland,
}

impl Server {
    /// Starts `command` through this server rather than the one that failed.
    pub(crate) fn select(self, command: &mut Command) {
        match self {
            Self::X11 => {
                for name in ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"] {
                    command.env_remove(name);
                }
            }
            Self::Wayland => {
                // A socket number of the earlier run would take precedence over the name.
                for name in ["DISPLAY", "WAYLAND_SOCKET"] {
                    command.env_remove(name);
                }
                command.env("WAYLAND_DISPLAY", "wayland-0");
            }
        }
    }
}

/// Whether a process names a display server it could show a window on.
#[cfg(target_os = "linux")]
pub(crate) fn named() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .iter()
        .any(|name| env::var_os(name).is_some_and(|value| !value.is_empty()))
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn named() -> bool {
    true
}

/// Why nothing could be shown: no display server is named at all.
pub(crate) fn missing() -> bool {
    !named()
}

/// The server to try after the one that was named failed: `x11` and `wayland` say which
/// names the process carries, and `socket` whether the session has its Wayland socket.
#[cfg(any(test, target_os = "linux"))]
fn other(x11: bool, wayland: bool, socket: bool) -> Option<Server> {
    if wayland {
        // Under Wayland, XWayland answers on X11 as well.
        return x11.then_some(Server::X11);
    }
    // The session has a Wayland socket, but no name for it reached JoyText.
    socket.then_some(Server::Wayland)
}

/// Another server that may work where the attempted one failed: none where there is no choice.
#[cfg(not(target_os = "linux"))]
pub(crate) fn alternative() -> Option<Server> {
    None
}

#[cfg(target_os = "linux")]
pub(crate) fn alternative() -> Option<Server> {
    let x11 = env::var_os("DISPLAY").is_some_and(|value| !value.is_empty());
    let wayland = env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
        || env::var_os("WAYLAND_SOCKET").is_some();
    other(x11, wayland, default_socket().is_some())
}

/// The session's Wayland socket, where compositors leave the first one.
#[cfg(target_os = "linux")]
fn default_socket() -> Option<PathBuf> {
    use std::os::unix::fs::FileTypeExt;
    let socket = env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("wayland-0"))?;
    std::fs::metadata(&socket)
        .ok()
        .filter(|metadata| metadata.file_type().is_socket())?;
    Some(socket)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The environment a command changes, by name and new value; `None` removes the variable.
    fn changes(server: Server) -> Vec<(String, Option<String>)> {
        let mut command = Command::new("joytext");
        command
            .env("DISPLAY", ":0")
            .env("WAYLAND_DISPLAY", "wayland-0")
            .env("WAYLAND_SOCKET", "5");
        server.select(&mut command);
        command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect()
    }

    #[test]
    fn another_server_is_named_only_where_it_can_answer() {
        // A Wayland name with X11 beside it: the X server may still answer.
        assert_eq!(other(true, true, true), Some(Server::X11));
        assert_eq!(other(false, true, false), None);
        // X11 alone, or nothing, with the session's Wayland socket present.
        assert_eq!(other(true, false, true), Some(Server::Wayland));
        assert_eq!(other(false, false, true), Some(Server::Wayland));
        assert_eq!(other(true, false, false), None);
        assert_eq!(other(false, false, false), None);
    }

    #[test]
    fn switching_names_the_other_server_only() {
        let kept = ("DISPLAY".to_owned(), Some(":0".to_owned()));
        let gone = |name: &str| (name.to_owned(), None);
        assert_eq!(
            changes(Server::X11),
            [
                kept.clone(),
                gone("WAYLAND_DISPLAY"),
                gone("WAYLAND_SOCKET")
            ]
        );
        assert_eq!(
            changes(Server::Wayland),
            [
                gone("DISPLAY"),
                ("WAYLAND_DISPLAY".to_owned(), Some("wayland-0".to_owned())),
                gone("WAYLAND_SOCKET")
            ]
        );
    }
}
