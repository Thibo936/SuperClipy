use anyhow::Result;
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Category, ToolTip, Tray, TrayService};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tracing::{error, info};

use crate::clipboard::{set_clipboard_image, set_clipboard_text};
use crate::storage::{ContentType, Storage};

pub struct SuperClipyTray {
    storage: Storage,
    show_popup_requested: Arc<AtomicBool>,
    quit_requested: Arc<AtomicBool>,
}

impl SuperClipyTray {
    pub fn new(
        storage: Storage,
        show_popup_requested: Arc<AtomicBool>,
        quit_requested: Arc<AtomicBool>,
    ) -> Self {
        Self {
            storage,
            show_popup_requested,
            quit_requested,
        }
    }
}

impl Tray for SuperClipyTray {
    fn id(&self) -> String {
        "superclipy".to_string()
    }

    fn category(&self) -> Category {
        Category::ApplicationStatus
    }

    fn title(&self) -> String {
        "SuperClipy".to_string()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            icon_name: "edit-paste".to_string(),
            icon_pixmap: vec![],
            title: "SuperClipy".to_string(),
            description: "Gestionnaire de presse-papiers".to_string(),
        }
    }

    fn icon_name(&self) -> String {
        "edit-paste".to_string()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.show_popup_requested.store(true, Ordering::SeqCst);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items = Vec::new();

        items.push(
            StandardItem {
                label: "🔍 Rechercher…".to_string(),
                icon_name: "edit-find".to_string(),
                activate: Box::new(|tray: &mut Self| {
                    tray.show_popup_requested.store(true, Ordering::SeqCst);
                }),
                ..Default::default()
            }
            .into(),
        );

        items.push(MenuItem::Separator);

        match self.storage.get_recent(10) {
            Ok(entries) => {
                if entries.is_empty() {
                    items.push(
                        StandardItem {
                            label: "(historique vide)".to_string(),
                            enabled: false,
                            ..Default::default()
                        }
                        .into(),
                    );
                } else {
                    for entry in entries {
                        let pin_icon = if entry.pinned { "📌 " } else { "" };
                        let label = format!("{}{}", pin_icon, truncate(&entry.preview(), 45));
                        let entry_id = entry.id;
                        let storage = self.storage.clone();
                        items.push(
                            StandardItem {
                                label,
                                activate: Box::new(move |_tray: &mut Self| {
                                    if let Ok(entries) = storage.get_recent(200) {
                                        if let Some(e) = entries.iter().find(|e| e.id == entry_id) {
                                            copy_entry(e);
                                        }
                                    }
                                }),
                                ..Default::default()
                            }
                            .into(),
                        );
                    }
                }
            }
            Err(e) => {
                error!("Failed to load recent entries: {}", e);
            }
        }

        items.push(MenuItem::Separator);

        items.push(
            StandardItem {
                label: "Quitter".to_string(),
                icon_name: "application-exit".to_string(),
                activate: Box::new(|tray: &mut Self| {
                    tray.quit_requested.store(true, Ordering::SeqCst);
                }),
                ..Default::default()
            }
            .into(),
        );

        items
    }
}

fn copy_entry(entry: &crate::storage::ClipboardEntry) {
    match entry.content_type {
        ContentType::Text => {
            if let Err(e) = set_clipboard_text(&entry.content) {
                error!("Failed to copy text: {}", e);
            } else {
                info!("Copied entry {} to clipboard", entry.id);
            }
        }
        ContentType::Image => {
            if let Some(ref data) = entry.image_data {
                if let Err(e) = set_clipboard_image(data.clone()) {
                    error!("Failed to copy image: {}", e);
                }
            }
        }
        ContentType::File => {
            if let Err(e) = set_clipboard_text(&entry.content) {
                error!("Failed to copy file path: {}", e);
            }
        }
    }
}

fn truncate(s: &str, max_len: usize) -> String {
    if s.chars().count() <= max_len {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max_len).collect::<String>())
    }
}

pub fn spawn_tray(
    storage: Storage,
    show_popup_requested: Arc<AtomicBool>,
    quit_requested: Arc<AtomicBool>,
) -> Result<ksni::Handle<SuperClipyTray>> {
    let tray = SuperClipyTray::new(storage, show_popup_requested, quit_requested);
    let service = TrayService::new(tray);
    let handle = service.handle();
    service.spawn();
    info!("System tray spawned");
    Ok(handle)
}
