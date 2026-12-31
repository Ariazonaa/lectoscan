//! The windows' appearance (setting "Appearance"): a theme, or as the system.
//!
//! The page's colours live in `ui/app.css` and are chosen by `ui/appearance.js`. Here the native
//! side follows: the title bar, and the window's and web view's background, seen before the page
//! has drawn anything. All of it is set before a window shows, so none opens with a flash of the
//! other appearance.

use lectoscan_app::diag;
use lectoscan_app::settings::Appearance;
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, Theme, WebviewWindow, WebviewWindowBuilder};

use super::AppState;

/// Every window of the app.
const WINDOWS: [&str; 2] = ["main", "quick"];

/// A theme's title bar and the background behind its page: `color-scheme` and `--bg` of its
/// block in `ui/app.css` (a test compares them); `None` follows the system.
fn look(choice: Appearance) -> Option<(Theme, Color)> {
    Some(match choice {
        Appearance::Black => (Theme::Dark, Color(0, 0, 0, 255)),
        Appearance::Glass => (Theme::Dark, Color(0x17, 0x0e, 0x13, 255)),
        Appearance::Light => (Theme::Light, Color(0xf4, 0xf4, 0xf6, 255)),
        Appearance::Grey => (Theme::Dark, Color(0x1e, 0x1f, 0x22, 255)),
        Appearance::Warm => (Theme::Light, Color(0xf1, 0xeb, 0xde, 255)),
        Appearance::Contrast => (Theme::Dark, Color(0, 0, 0, 255)),
        Appearance::System => return None,
    })
}

/// The title bar's theme a window is given; `None` follows the system.
fn theme(choice: Appearance) -> Option<Theme> {
    look(choice).map(|(theme, _)| theme)
}

/// The background of `choice` in a window whose theme is `now`: a system's is Light or Black, as
/// `ui/appearance.js` chooses.
fn background(choice: Appearance, now: Theme) -> Color {
    let of_system = match now {
        Theme::Light => Appearance::Light,
        _ => Appearance::Black,
    };
    look(choice)
        .or_else(|| look(of_system))
        .map_or(Color(0, 0, 0, 255), |(_, color)| color)
}

/// Tells the page its appearance and accent colour (`#rrggbb` or empty, see the setting) before its first line runs.
fn page_script(choice: Appearance, accent: &str) -> String {
    format!(
        "window.LECTOSCAN_APPEARANCE = '{}'; window.LECTOSCAN_ACCENT = '{accent}';",
        choice.id()
    )
}

/// The setting as stored.
fn chosen(app: &AppHandle) -> Appearance {
    app.state::<AppState>().core.settings().appearance
}

/// The theme a new window gets, if that is known already: the chosen one's, or on Windows the
/// system's.
fn first(choice: Appearance, light_apps: Option<bool>) -> Option<Theme> {
    theme(choice).or_else(|| light_apps.map(|l| if l { Theme::Light } else { Theme::Dark }))
}

/// Whether a new window has to stay hidden until [`settle`]: which background the system's
/// theme asks for is known only once the window exists.
pub fn unsettled(app: &AppHandle) -> bool {
    first(chosen(app), diag::light_apps()).is_none()
}

/// Gives a new window its appearance; [`settle`] follows once it is built.
pub fn dress<'a, M: Manager<tauri::Wry>>(
    app: &AppHandle,
    window: WebviewWindowBuilder<'a, tauri::Wry, M>,
) -> WebviewWindowBuilder<'a, tauri::Wry, M> {
    let choice = chosen(app);
    window
        .theme(theme(choice))
        .background_color(background(
            choice,
            first(choice, diag::light_apps()).unwrap_or(Theme::Dark),
        ))
        .initialization_script(page_script(
            choice,
            &app.state::<AppState>().core.settings().accent,
        ))
}

/// The background of a window that follows the system, now that its theme is known.
pub fn settle(w: &WebviewWindow) {
    let choice = chosen(w.app_handle());
    if theme(choice).is_none() {
        paint(w, choice);
    }
}

fn paint(w: &WebviewWindow, choice: Appearance) {
    let now = theme(choice).unwrap_or_else(|| w.theme().unwrap_or(Theme::Dark));
    let _ = w.set_background_color(Some(background(choice, now)));
}

/// Switches the open windows to `choice` at once.
pub fn apply(app: &AppHandle, choice: Appearance) {
    for w in WINDOWS.iter().filter_map(|l| app.get_webview_window(l)) {
        let _ = w.set_theme(theme(choice));
        paint(&w, choice);
    }
    let _ = app.emit("appearance-changed", choice.id());
}

/// Gives the open windows the accent colour `accent` (empty: the theme's own).
pub fn apply_accent(app: &AppHandle, accent: &str) {
    let _ = app.emit("accent-changed", accent);
}

/// What a window does when its theme became `now`.
#[derive(Debug, PartialEq, Eq)]
enum Follow {
    /// Paint the background to match.
    Paint,
    /// Go back to the chosen theme: on Linux a change of the system's reaches every window,
    /// also one with a theme of its own.
    Restore(Theme),
    Nothing,
}

fn follow(choice: Appearance, now: Theme) -> Follow {
    match theme(choice) {
        None => Follow::Paint,
        Some(own) if own != now => Follow::Restore(own),
        Some(_) => Follow::Nothing,
    }
}

/// The theme of the window `label` changed to `now`, mostly because the system's did.
pub fn theme_changed(app: &AppHandle, label: &str, now: Theme) {
    let Some(w) = app.get_webview_window(label) else {
        return;
    };
    let choice = chosen(app);
    match follow(choice, now) {
        Follow::Paint => {
            let _ = w.set_background_color(Some(background(choice, now)));
        }
        Follow::Restore(theme) => {
            let _ = w.set_theme(Some(theme));
        }
        Follow::Nothing => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `name` in the block of `app.css` for the theme `id` (black: the default block).
    fn css_value(id: &str, name: &str) -> String {
        let css = include_str!("../../ui/app.css");
        let head = match id {
            "black" => ":root {".to_owned(),
            _ => format!(":root[data-theme=\"{id}\"] {{"),
        };
        let block = css.split_once(&head).unwrap_or_else(|| panic!("{id}")).1;
        let value = block.split_once(&format!("  {name}:")).expect("value").1;
        value.split_once(';').unwrap().0.trim().to_owned()
    }

    #[test]
    fn the_native_side_matches_the_theme_of_the_page() {
        for a in Appearance::ALL {
            let Some((theme, Color(r, g, b, alpha))) = look(a) else {
                assert_eq!(a, Appearance::System);
                continue;
            };
            assert_eq!(alpha, 255);
            assert_eq!(
                format!("#{r:02x}{g:02x}{b:02x}"),
                css_value(a.id(), "--bg"),
                "{a:?}"
            );
            assert_eq!(
                theme.to_string(),
                css_value(a.id(), "color-scheme"),
                "{a:?}"
            );
        }
    }

    #[test]
    fn only_the_systems_appearance_follows_the_system() {
        assert_eq!(theme(Appearance::default()), Some(Theme::Dark));
        assert_eq!(follow(Appearance::System, Theme::Light), Follow::Paint);
        for (now, like) in [
            (Theme::Light, Appearance::Light),
            (Theme::Dark, Appearance::Black),
        ] {
            assert_eq!(
                background(Appearance::System, now),
                background(like, now),
                "{now:?}"
            );
        }
        assert_eq!(
            follow(Appearance::Grey, Theme::Light),
            Follow::Restore(Theme::Dark)
        );
        assert_eq!(follow(Appearance::Black, Theme::Dark), Follow::Nothing);
        assert_eq!(follow(Appearance::Warm, Theme::Light), Follow::Nothing);
    }

    #[test]
    fn a_new_window_is_shown_at_once_when_the_systems_theme_is_known() {
        let system = Appearance::System;
        assert_eq!(first(system, Some(true)), Some(Theme::Light));
        assert_eq!(first(system, Some(false)), Some(Theme::Dark));
        assert_eq!(first(system, None), None);
        assert_eq!(first(Appearance::Black, Some(true)), Some(Theme::Dark));
        assert_eq!(diag::light_apps().is_some(), cfg!(windows));
    }

    #[test]
    fn the_page_learns_the_choice_by_its_stored_id() {
        for a in Appearance::ALL {
            assert_eq!(serde_json::to_value(a).unwrap(), a.id());
            assert_eq!(
                page_script(a, "#ec4899"),
                format!(
                    "window.LECTOSCAN_APPEARANCE = '{}'; window.LECTOSCAN_ACCENT = '#ec4899';",
                    a.id()
                )
            );
        }
    }

    #[test]
    fn both_pages_set_the_appearance_before_anything_is_drawn() {
        for page in [
            include_str!("../../ui/index.html"),
            include_str!("../../ui/quick.html"),
        ] {
            let script = page.find("<script src=\"appearance.js\">").expect("script");
            // it reads the theme's colours, so the styles come first; the body is not there yet
            assert!(page.find("app.css").unwrap() < script);
            assert!(script < page.find("</head>").unwrap());
        }
    }
}
