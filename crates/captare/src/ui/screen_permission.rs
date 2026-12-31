//! What to do when macOS's Screen Recording permission is missing.

use gpui::App;

use crate::i18n::tr;
use crate::ui::confirm::{self, Confirm};

/// Open the explanation, or bring it to the front when it is open already.
pub fn explain(cx: &mut App) {
    // A menu bar app is behind the others until it asks to be in front.
    cx.activate(true);
    let heading = tr("Captare can't record the screen yet");
    if confirm::raise(heading, cx) {
        return;
    }
    let answer = confirm::open(
        Confirm {
            title: tr("Screen Recording Permission").into(),
            heading: heading.into(),
            warning: Vec::new(),
            message: tr("Turn on Captare in System Settings > Privacy & Security > Screen & System Audio Recording. Then quit Captare and open it again.").into(),
            details: Vec::new(),
            changes: Vec::new(),
            confirm: tr("Open System Settings").into(),
            cancel: tr("Not Now").into(),
            danger: false,
            checkbox: None,
            type_to_confirm: None,
        },
        cx,
    );
    cx.spawn(async move |_| {
        if answer.await.is_ok_and(|a| a.confirmed)
            && let Err(e) = captare_capture::permission::open_screen_recording_settings()
        {
            log::warn!("{e:#}");
        }
    })
    .detach();
}
