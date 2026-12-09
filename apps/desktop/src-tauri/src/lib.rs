//! CasaTune desktop shell.
//!
//! The UI is the same React app as the website (apps/web), bundled into the
//! binary. This side adds what a browser tab can't do:
//! - `casatune://` deep links, used to finish company SSO in the system browser
//!   (Google and Microsoft block sign-in inside embedded webviews);
//! - a single running instance, so a deep link reaches the open window;
//! - opening links in the user's real browser.

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_opener::OpenerExt;

/// Only http(s) links leave the app, never file:// or custom schemes.
#[tauri::command]
fn open_external(app: AppHandle, url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("only http(s) links can be opened".into());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

fn forward_deep_links(app: &AppHandle, urls: impl IntoIterator<Item = String>) {
    for url in urls {
        if url.starts_with("casatune://") {
            let _ = app.emit("deep-link", url);
        }
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Must be registered first: a second launch (e.g. Windows handing us a
        // casatune:// link) forwards its arguments here and exits.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            forward_deep_links(app, argv);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![open_external])
        .setup(|app| {
            // Windows/Linux register the scheme at runtime for dev builds;
            // installers register it permanently.
            #[cfg(any(windows, target_os = "linux"))]
            app.deep_link().register_all()?;

            let handle = app.handle().clone();
            app.deep_link().on_open_url(move |event| {
                forward_deep_links(&handle, event.urls().into_iter().map(|u| u.to_string()));
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running CasaTune");
}
