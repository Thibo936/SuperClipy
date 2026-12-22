mod clipboard;
mod config;
mod storage;
mod ui;

use anyhow::Result;
use gtk4::prelude::*;
use gtk4::glib;
use libadwaita as adw;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::Duration;
use tracing::{error, info, Level};
use tracing_subscriber::FmtSubscriber;

use crate::clipboard::ClipboardMonitor;
use crate::config::Config;
use crate::storage::Storage;
use crate::ui::popup::PopupWindow;
use crate::ui::tray::spawn_tray;

fn main() -> Result<()> {
    // Initialize logging
    let subscriber = FmtSubscriber::builder()
        .with_max_level(Level::INFO)
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .expect("Failed to set tracing subscriber");

    info!("SuperClipy starting…");

    // Load configuration
    let config = Config::load()?;
    info!(
        "Config: max_entries={}, poll={}ms, excluded={:?}",
        config.max_entries, config.poll_interval_ms, config.excluded_apps
    );

    // Initialize storage
    let storage = Storage::new()?;
    let count = storage.count()?;
    info!("Storage ready: {} entries in history", count);

    // Initialize GTK application
    let app = adw::Application::builder()
        .application_id("fr.thibo936.superclipy")
        .build();

    let storage_clone = storage.clone();
    let config_clone = config.clone();

    app.connect_activate(move |app| {
        if let Err(e) = run_app(app, storage_clone.clone(), config_clone.clone()) {
            error!("Failed to run app: {}", e);
        }
    });

    app.run();
    Ok(())
}

fn run_app(app: &adw::Application, storage: Storage, config: Config) -> Result<()> {
    // Shared flags for cross-thread communication (tray → GTK main thread)
    let show_popup_requested = Arc::new(AtomicBool::new(false));
    let quit_requested = Arc::new(AtomicBool::new(false));

    // Create popup window
    let popup = PopupWindow::new(storage.clone());

    // Channel for clipboard events (monitor thread → main thread, unused for now but useful for future UI updates)
    let (clipboard_event_tx, _clipboard_event_rx) = channel();

    // Start clipboard monitor in background thread
    let monitor = ClipboardMonitor::new(storage.clone(), config.clone());
    monitor.start(clipboard_event_tx);

    // Spawn system tray (runs on its own thread via ksni)
    {
        let storage = storage.clone();
        let show_flag = show_popup_requested.clone();
        let quit_flag = quit_requested.clone();
        if let Err(e) = spawn_tray(storage, show_flag, quit_flag) {
            error!("Failed to spawn tray: {}", e);
        }
    }

    // Poll the shared flags on the GTK main thread
    {
        let show_flag = show_popup_requested.clone();
        let quit_flag = quit_requested.clone();
        let popup = popup;
        glib::timeout_add_local(Duration::from_millis(100), move || {
            if quit_flag.swap(false, Ordering::SeqCst) {
                info!("Quit requested from tray");
                std::process::exit(0);
            }
            if show_flag.swap(false, Ordering::SeqCst) {
                popup.show();
            }
            glib::ControlFlow::Continue
        });
    }

    // Hold a reference to the app to keep it alive
    let _hold = app.hold();

    info!("SuperClipy is running. Click the tray icon or press the menu to open the popup.");
    Ok(())
}
