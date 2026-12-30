//! Acting like a Mac app: a Dock icon and an app menu while a window is open, and only the
//! menu bar icon otherwise.

use crate::state::AppState;
use crate::command::{Command, Page};
use gpui::{ActivationPolicy, App, AsyncApp, KeyBinding, Menu, MenuItem, OsAction, WindowId, actions};
use gpui_ce_elements::editable_text::actions::{Copy, Cut, Paste, SelectAll};
use std::cell::RefCell;
use std::collections::HashSet;

actions!(captare_mac, [Settings, CloseWindow, Minimize, HideApp, QuitApp]);

thread_local! {
    /// The open windows that have a title bar (see [`crate::ui::window::open`]).
    static WINDOWS: RefCell<HashSet<WindowId>> = RefCell::default();
    static APP: RefCell<Option<AsyncApp>> = const { RefCell::new(None) };
}

/// Once, at startup.
pub fn setup(cx: &mut App) {
    APP.with(|a| *a.borrow_mut() = Some(cx.to_async()));
    cx.bind_keys([
        KeyBinding::new("cmd-,", Settings, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-h", HideApp, None),
        KeyBinding::new("cmd-q", QuitApp, None),
    ]);
    cx.on_action(|_: &Settings, cx| AppState::get(cx).commands.send(Command::ShowMain { page: Some(Page::Settings) }));
    cx.on_action(|_: &QuitApp, cx| AppState::get(cx).commands.send(Command::Quit));
    cx.on_action(|_: &HideApp, cx| cx.hide());
    // Deferred: the window the action came from is still being updated here.
    cx.on_action(|_: &CloseWindow, cx| on_front_window(cx, crate::ui::csd::request_close));
    cx.on_action(|_: &Minimize, cx| on_front_window(cx, |window, _| window.minimize_window()));
    cx.on_window_closed(|cx, id| {
        let last = WINDOWS.with(|w| {
            let mut w = w.borrow_mut();
            w.remove(&id) && w.is_empty()
        });
        if last {
            cx.set_activation_policy(ActivationPolicy::Accessory);
        }
    })
    .detach();
}

/// Act on the focused window, if it is one with a title bar (not an overlay or a popup).
fn on_front_window(cx: &mut App, f: impl FnOnce(&mut gpui::Window, &mut App) + 'static) {
    cx.defer(move |cx| {
        if let Some(window) = cx.active_window()
            && WINDOWS.with(|w| w.borrow().contains(&window.window_id()))
        {
            let _ = window.update(cx, |_, window, cx| f(window, cx));
        }
    });
}

/// Whether any window with a title bar is open.
pub fn has_windows() -> bool {
    WINDOWS.with(|w| !w.borrow().is_empty())
}

/// A window with a title bar opened: show the Dock icon and the menu, and come to the front.
pub fn opened(id: WindowId, focus: bool, cx: &mut App) {
    WINDOWS.with(|w| w.borrow_mut().insert(id));
    // Every time, so a changed language reaches the menu.
    set_menus(cx);
    cx.set_activation_policy(ActivationPolicy::Regular);
    if focus {
        cx.activate(true);
    }
}

/// Bring Captare to the front: raising a window alone leaves it behind the app in use.
pub fn activate() {
    let Some(app) = APP.with(|a| a.borrow().clone()) else { return };
    // Later: the caller is inside an update of the app.
    app.spawn(async |cx| cx.update(|cx| cx.activate(true))).detach();
}

fn set_menus(cx: &mut App) {
    use crate::i18n::tr;
    cx.set_menus([
        // macOS titles the first menu with the app's name.
        Menu::new("Captare").items([
            MenuItem::action(tr("Settings…"), Settings),
            MenuItem::separator(),
            MenuItem::action(tr("Hide Captare"), HideApp),
            MenuItem::separator(),
            MenuItem::action(tr("Quit Captare"), QuitApp),
        ]),
        Menu::new(tr("Edit")).items([
            MenuItem::os_action(tr("Cut"), Cut, OsAction::Cut),
            MenuItem::os_action(tr("Copy"), Copy, OsAction::Copy),
            MenuItem::os_action(tr("Paste"), Paste, OsAction::Paste),
            MenuItem::os_action(tr("Select All"), SelectAll, OsAction::SelectAll),
        ]),
        Menu::new(tr("Window")).items([MenuItem::action(tr("Minimize"), Minimize), MenuItem::action(tr("Close Window"), CloseWindow)]),
    ]);
}

/// The files macOS asks Captare to open ("Open With", or dropped on its icon).
pub fn paths(urls: &[String]) -> Vec<std::path::PathBuf> {
    urls.iter().filter_map(|u| u.strip_prefix("file://")).map(|p| crate::ui::tools::percent_decode(p.strip_prefix("localhost").unwrap_or(p)).into()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn opened_files_come_as_urls() {
        let urls = ["file:///Users/a/My%20Shot.png".to_string(), "https://example.com/x.png".to_string()];
        assert_eq!(super::paths(&urls), [std::path::PathBuf::from("/Users/a/My Shot.png")]);
    }
}
