use anyhow::Result;
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Category, ToolTip, Tray, TrayService};
use std::sync::mpsc::Sender;
use tracing::{error, info};

use crate::clipboard::ClipboardHandle;
use crate::storage::{truncate_chars, Storage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    TogglePopup,
    OpenPrefs,
    ClearUnpinned,
    Quit,
}

pub struct SuperClipyTray {
    storage: Storage,
    clipboard: ClipboardHandle,
    action_tx: Sender<TrayAction>,
}

impl SuperClipyTray {
    pub fn new(
        storage: Storage,
        clipboard: ClipboardHandle,
        action_tx: Sender<TrayAction>,
    ) -> Self {
        Self {
            storage,
            clipboard,
            action_tx,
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
        let _ = self.action_tx.send(TrayAction::TogglePopup);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items = Vec::new();

        items.push(
            StandardItem {
                label: "Afficher / Masquer".to_string(),
                icon_name: "edit-find".to_string(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.action_tx.send(TrayAction::TogglePopup);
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
                        let label = format!("{pin_icon}{}", truncate_chars(&entry.preview(), 45));
                        let entry_id = entry.id;
                        let storage = self.storage.clone();
                        let clipboard = self.clipboard.clone();
                        items.push(
                            StandardItem {
                                label,
                                activate: Box::new(move |_tray: &mut Self| {
                                    match storage.get_by_id(entry_id) {
                                        Ok(Some(e)) => {
                                            if let Err(err) = clipboard.copy_entry(&e) {
                                                error!(
                                                    "Failed to copy entry {} from tray: {}",
                                                    entry_id, err
                                                );
                                            } else {
                                                let _ = storage.touch_entry(entry_id);
                                                info!("Copied entry {} from tray", entry_id);
                                            }
                                        }
                                        Ok(None) => {
                                            error!("Tray entry {} no longer exists", entry_id);
                                        }
                                        Err(err) => {
                                            error!("Failed to load entry {}: {}", entry_id, err);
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
                label: "Préférences…".to_string(),
                icon_name: "preferences-system".to_string(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.action_tx.send(TrayAction::OpenPrefs);
                }),
                ..Default::default()
            }
            .into(),
        );

        items.push(
            StandardItem {
                label: "Vider l'historique".to_string(),
                icon_name: "edit-clear-all".to_string(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.action_tx.send(TrayAction::ClearUnpinned);
                }),
                ..Default::default()
            }
            .into(),
        );

        items.push(
            StandardItem {
                label: "Quitter".to_string(),
                icon_name: "application-exit".to_string(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.action_tx.send(TrayAction::Quit);
                }),
                ..Default::default()
            }
            .into(),
        );

        items
    }
}

pub fn spawn_tray(
    storage: Storage,
    clipboard: ClipboardHandle,
    action_tx: Sender<TrayAction>,
) -> Result<ksni::Handle<SuperClipyTray>> {
    let tray = SuperClipyTray::new(storage, clipboard, action_tx);
    let service = TrayService::new(tray);
    let handle = service.handle();
    service.spawn();
    info!("System tray spawned");
    Ok(handle)
}
