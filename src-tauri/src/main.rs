//! Puri Cleaner desktop app: a window around the shared UI in `ui/`, with
//! one command that forwards every call to `puri_core::App`, and the in-app
//! updater (`updater.rs`).

// No console window behind the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod updater;

use puri_core::App;
use serde_json::Value;
use tauri::Manager;

#[tauri::command]
async fn api(state: tauri::State<'_, App>, cmd: String, args: Value) -> Result<Value, String> {
    state.call(&cmd, &args)
}

fn main() {
    // Tests scan one small folder instead of the whole computer (debug builds only).
    let folder = if cfg!(debug_assertions) { std::env::var_os("PURI_TEST_SCAN_DIR").map(Into::into) } else { None };
    let builder = tauri::Builder::default()
        .manage(App::new(folder))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            app.manage(updater::initial(app.handle()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            api,
            updater::update_status,
            updater::update_check,
            updater::update_install,
            updater::update_open_page,
            test_report
        ]);
    #[cfg(debug_assertions)]
    let builder = test_hook::install(builder);
    builder.run(tauri::generate_context!()).expect("error while running Puri Cleaner");
}

/// Where a test script running inside the window leaves its result.
/// Does nothing in release builds.
#[tauri::command]
fn test_report(text: String) {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("PURI_TEST_REPORT") {
        let _ = std::fs::write(path, text);
    }
    #[cfg(not(debug_assertions))]
    let _ = text;
}

/// Debug builds only: the system web view has no WebDriver, so a test hands
/// over a script (`PURI_TEST_SCRIPT`) that is run inside the real window once
/// the page has loaded (`scripts/test-update.sh`). Release builds have none of this.
#[cfg(debug_assertions)]
mod test_hook {
    use tauri::webview::PageLoadEvent;

    pub fn install(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
        let Some(script) = std::env::var_os("PURI_TEST_SCRIPT").and_then(|path| std::fs::read_to_string(path).ok())
        else {
            return builder;
        };
        builder.on_page_load(move |webview, payload| {
            if payload.event() == PageLoadEvent::Finished {
                // A covered WKWebView pauses its timers, which would stall the test.
                let _ = webview.window().set_always_on_top(true);
                let _ = webview.eval(&script);
            }
        })
    }
}
