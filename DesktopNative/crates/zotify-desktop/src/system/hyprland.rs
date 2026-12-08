//! Hyprland ignores windows asking for focus by default, so a second launch (or a click in the
//! media controls) asks Hyprland itself to focus Zotify.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::names;

/// Focuses Zotify's window, on a thread of its own (never blocks the window).
pub fn focus() {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    let spawned = std::thread::Builder::new().name("hyprland-focus".into()).spawn(|| {
        let class = format!("class:^({})$", names::APP_ID);
        // Hyprland with a Lua config (0.57+) takes Lua dispatchers; older ones the classic form.
        let lua = format!("hl.dsp.focus({{ window = \"{class}\" }})");
        let worked = hyprctl(&["dispatch", &lua]) || hyprctl(&["dispatch", "focuswindow", &class]);
        if !worked {
            eprintln!("Couldn't ask Hyprland to show the window");
        }
    });
    if spawned.is_err() {
        eprintln!("Couldn't ask Hyprland to show the window");
    }
}

/// Runs hyprctl; true if Hyprland answered "ok".
fn hyprctl(args: &[&str]) -> bool {
    let Ok(mut child) = Command::new("hyprctl").args(args).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
        return false; // No hyprctl: the window just stays where it is.
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
    let mut out = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        use std::io::Read;
        let _ = stdout.read_to_string(&mut out);
    }
    out.trim() == "ok"
}
