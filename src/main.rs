mod clipboard;
mod config;
mod security;
mod shortcut;
mod storage;
mod ui;

use anyhow::Result;
use gtk4::gio::{ApplicationFlags, ApplicationHoldGuard};
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::channel;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

use crate::clipboard::{ClipboardEvent, ClipboardHandle, ClipboardMonitor};
use crate::config::{Config, SharedConfig};
use crate::storage::Storage;
use crate::ui::popup::PopupWindow;
use crate::ui::prefs::show_preferences_window;
use crate::ui::tray::{spawn_tray, TrayAction};

struct AppState {
    popup: PopupWindow,
    clipboard: ClipboardHandle,
    config: SharedConfig,
    hold_guard: Rc<RefCell<Option<ApplicationHoldGuard>>>,
    _tray_handle: Option<ksni::Handle<ui::tray::SuperClipyTray>>,
}

fn main() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let app = adw::Application::builder()
        .application_id("fr.thibo936.superclipy")
        .flags(ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    app.add_main_option(
        "toggle",
        glib::Char::from(b't'),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Afficher ou masquer la popup de recherche",
        None,
    );
    app.add_main_option(
        "show",
        glib::Char::from(b's'),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Afficher la popup de recherche",
        None,
    );
    app.add_main_option(
        "prefs",
        glib::Char::from(b'p'),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Ouvrir la fenêtre des préférences",
        None,
    );
    app.add_main_option(
        "quit",
        glib::Char::from(b'q'),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Arrêter l'instance en cours",
        None,
    );

    let state: Rc<RefCell<Option<AppState>>> = Rc::new(RefCell::new(None));

    {
        let state = state.clone();
        app.connect_command_line(move |app, cmd| {
            let opts = cmd.options_dict();
            let flag_toggle = opts.contains("toggle");
            let flag_show = opts.contains("show");
            let flag_prefs = opts.contains("prefs");
            let flag_quit = opts.contains("quit");
            let is_remote = cmd.is_remote();

            if state.borrow().is_none() {
                if flag_quit {
                    return 0;
                }
                match init_app(app) {
                    Ok(app_state) => {
                        *state.borrow_mut() = Some(app_state);
                    }
                    Err(e) => {
                        error!("Failed to initialize SuperClipy: {}", e);
                        return 1;
                    }
                }
            }

            if let Some(ref app_state) = *state.borrow() {
                if flag_quit {
                    info!("Quit requested via CLI");
                    shutdown_app(app, app_state);
                } else if flag_prefs {
                    let popup_clone = app_state.popup.clone();
                    show_preferences_window(app, app_state.config.clone(), move |cfg| {
                        popup_clone.apply_config(cfg);
                    });
                } else if flag_toggle {
                    app_state.popup.toggle();
                } else if flag_show || is_remote {
                    app_state.popup.show();
                }
            }

            0
        });
    }

    // Also handle plain activation (e.g. D-Bus Activate) cleanly.
    {
        let state = state.clone();
        app.connect_activate(move |_app| {
            if let Some(ref app_state) = *state.borrow() {
                app_state.popup.show();
            }
        });
    }

    let exit_code = app.run();
    if let Some(ref app_state) = *state.borrow() {
        app_state.clipboard.shutdown();
    }
    if exit_code != glib::ExitCode::SUCCESS {
        std::process::exit(exit_code.value());
    }
    Ok(())
}

fn init_app(app: &adw::Application) -> Result<AppState> {
    let config = Arc::new(RwLock::new(Config::load()?));
    {
        let cfg = config.read().unwrap();
        info!(
            "Config: max_entries={}, poll={}ms, ignore_pw={}, excluded={:?}",
            cfg.max_entries, cfg.poll_interval_ms, cfg.ignore_password_managers, cfg.excluded_apps
        );
    }

    let storage = Storage::new()?;
    let count = storage.count()?;
    info!("Storage ready: {} entries in history", count);

    let hold_guard = Rc::new(RefCell::new(Some(app.hold())));

    let (clipboard_event_tx, clipboard_event_rx) = channel::<ClipboardEvent>();
    let (tray_action_tx, tray_action_rx) = channel::<TrayAction>();

    // Start persistent clipboard monitor & owner thread
    let monitor = ClipboardMonitor::new(storage.clone(), config.clone());
    let clipboard = monitor.start(clipboard_event_tx);

    // Create popup window
    let popup = {
        let app_weak = app.downgrade();
        let config_for_prefs = config.clone();
        let popup_slot: Rc<RefCell<Option<PopupWindow>>> = Rc::new(RefCell::new(None));
        let popup_slot_cb = popup_slot.clone();

        let p = PopupWindow::new(
            app,
            storage.clone(),
            config.clone(),
            clipboard.clone(),
            move || {
                if let Some(app) = app_weak.upgrade() {
                    let popup_slot_inner = popup_slot_cb.clone();
                    show_preferences_window(&app, config_for_prefs.clone(), move |cfg| {
                        if let Some(ref popup) = *popup_slot_inner.borrow() {
                            popup.apply_config(cfg);
                        }
                    });
                }
            },
        );
        *popup_slot.borrow_mut() = Some(p.clone());
        p
    };

    // Spawn system tray
    let tray_handle = match spawn_tray(storage.clone(), clipboard.clone(), tray_action_tx) {
        Ok(h) => Some(h),
        Err(e) => {
            error!("Failed to spawn tray: {}", e);
            None
        }
    };

    // Poll tray actions & clipboard change notifications on the GTK main thread
    {
        let popup = popup.clone();
        let clipboard = clipboard.clone();
        let config = config.clone();
        let hold_guard = hold_guard.clone();
        let app_weak = app.downgrade();

        glib::timeout_add_local(Duration::from_millis(100), move || {
            let mut changed = false;
            while clipboard_event_rx.try_recv().is_ok() {
                changed = true;
            }
            if changed {
                popup.refresh_if_visible();
            }

            while let Ok(action) = tray_action_rx.try_recv() {
                match action {
                    TrayAction::TogglePopup => popup.toggle(),
                    TrayAction::OpenPrefs => {
                        if let Some(app) = app_weak.upgrade() {
                            let popup_clone = popup.clone();
                            show_preferences_window(&app, config.clone(), move |cfg| {
                                popup_clone.apply_config(cfg);
                            });
                        }
                    }
                    TrayAction::ClearUnpinned => {
                        popup.show();
                        popup.prompt_clear_unpinned();
                    }
                    TrayAction::Quit => {
                        info!("Quit requested from tray");
                        clipboard.shutdown();
                        let _ = hold_guard.borrow_mut().take();
                        if let Some(app) = app_weak.upgrade() {
                            app.quit();
                        }
                        return glib::ControlFlow::Break;
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }

    info!("SuperClipy is running. Use the tray icon or `superclipy --toggle` to open the popup.");
    Ok(AppState {
        popup,
        clipboard,
        config,
        hold_guard,
        _tray_handle: tray_handle,
    })
}

fn shutdown_app(app: &adw::Application, state: &AppState) {
    state.clipboard.shutdown();
    let _ = state.hold_guard.borrow_mut().take();
    app.quit();
}
