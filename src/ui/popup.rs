use gtk4::prelude::*;
use gtk4::{self as gtk, gdk};
use libadwaita::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;
use tracing::{error, info};

use crate::clipboard::{set_clipboard_image, set_clipboard_text};
use crate::storage::{ClipboardEntry, ContentType, Storage};

pub struct PopupWindow {
    storage: Storage,
    window: adw::Window,
    list_box: gtk::ListBox,
    search_entry: gtk::SearchEntry,
    status_label: gtk::Label,
    entries: Rc<RefCell<Vec<ClipboardEntry>>>,
}

impl PopupWindow {
    pub fn new(storage: Storage) -> Self {
        let window = adw::Window::new();
        window.set_title(Some("SuperClipy"));
        window.set_default_width(420);
        window.set_default_height(600);
        window.set_hide_on_close(true);

        let main_box = gtk::Box::new(gtk::Orientation::Vertical, 0);

        // Header bar
        let header = adw::HeaderBar::new();
        let title = adw::WindowTitle::new("SuperClipy", "Historique du presse-papiers");
        header.set_title_widget(Some(&title));
        main_box.append(&header);

        // Search entry
        let search_entry = gtk::SearchEntry::new();
        search_entry.set_placeholder_text(Some("Rechercher dans l'historique…"));
        search_entry.set_margin_top(12);
        search_entry.set_margin_bottom(12);
        search_entry.set_margin_start(12);
        search_entry.set_margin_end(12);
        main_box.append(&search_entry);

        // Scrolled window with list
        let scrolled = gtk::ScrolledWindow::new();
        scrolled.set_vexpand(true);
        scrolled.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);

        let list_box = gtk::ListBox::new();
        list_box.add_css_class("boxed-list");
        list_box.set_margin_start(12);
        list_box.set_margin_end(12);
        list_box.set_margin_bottom(12);
        list_box.set_selection_mode(gtk::SelectionMode::Single);

        scrolled.set_child(Some(&list_box));
        main_box.append(&scrolled);

        // Status bar
        let status_label = gtk::Label::new(Some(""));
        status_label.add_css_class("dim-label");
        status_label.add_css_class("caption");
        status_label.set_margin_top(6);
        status_label.set_margin_bottom(6);
        main_box.append(&status_label);

        window.set_content(Some(&main_box));

        let entries = Rc::new(RefCell::new(Vec::new()));

        let popup = Self {
            storage,
            window,
            list_box,
            search_entry,
            status_label,
            entries,
        };

        popup.setup_signals();
        popup
    }

    fn setup_signals(&self) {
        // Search entry changed → refresh list
        {
            let storage = self.storage.clone();
            let list_box = self.list_box.clone();
            let entries = self.entries.clone();
            let status_label = self.status_label.clone();
            self.search_entry.connect_search_changed(move |entry| {
                let query = entry.text().to_string();
                refresh_list(&storage, &list_box, &entries, &status_label, &query);
            });
        }

        // Row activated (Enter or click) → copy to clipboard and hide
        {
            let entries = self.entries.clone();
            let window = self.window.clone();
            let search_entry = self.search_entry.clone();
            self.list_box.connect_row_activated(move |_list, row| {
                let index = row.index() as usize;
                let entries_ref = entries.borrow();
                if let Some(entry) = entries_ref.get(index) {
                    copy_entry_to_clipboard(entry);
                    window.hide();
                    search_entry.set_text("");
                }
            });
        }

        // Right-click → context menu (pin/delete)
        {
            let storage = self.storage.clone();
            let list_box = self.list_box.clone();
            let entries = self.entries.clone();
            let status_label = self.status_label.clone();
            let search_entry = self.search_entry.clone();

            let gesture = gtk::GestureClick::new();
            gesture.set_button(gdk::BUTTON_SECONDARY);
            gesture.connect_pressed(move |_gesture, _n_press, x, y| {
                if let Some(row) = list_box.row_at_y(y as i32) {
                    let index = row.index() as usize;
                    let entries_ref = entries.borrow();
                    if let Some(entry) = entries_ref.get(index) {
                        let entry = entry.clone();
                        drop(entries_ref);
                        show_context_menu(
                            &storage,
                            &list_box,
                            &entries,
                            &status_label,
                            &search_entry,
                            &entry,
                            x,
                            y,
                        );
                    }
                }
            });
            self.list_box.add_controller(gesture);
        }

        // Initial load
        refresh_list(
            &self.storage,
            &self.list_box,
            &self.entries,
            &self.status_label,
            "",
        );
    }

    pub fn show(&self) {
        self.search_entry.set_text("");
        refresh_list(
            &self.storage,
            &self.list_box,
            &self.entries,
            &self.status_label,
            "",
        );
        self.window.present();
        self.search_entry.grab_focus();
    }

    #[allow(dead_code)]
    pub fn hide(&self) {
        self.window.hide();
    }
}

fn refresh_list(
    storage: &Storage,
    list_box: &gtk::ListBox,
    entries: &Rc<RefCell<Vec<ClipboardEntry>>>,
    status_label: &gtk::Label,
    query: &str,
) {
    // Clear existing rows
    while let Some(child) = list_box.first_child() {
        list_box.remove(&child);
    }

    let result = if query.is_empty() {
        storage.get_recent(200)
    } else {
        storage.search(query, 200)
    };

    match result {
        Ok(fetched) => {
            let count = fetched.len();
            *entries.borrow_mut() = fetched;

            for entry in entries.borrow().iter() {
                let row = create_entry_row(entry);
                list_box.append(&row);
            }

            status_label.set_text(&format!("{} entrée(s)", count));
        }
        Err(e) => {
            error!("Failed to load entries: {}", e);
            status_label.set_text("Erreur de chargement");
        }
    }
}

fn create_entry_row(entry: &ClipboardEntry) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();

    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    hbox.set_margin_top(10);
    hbox.set_margin_bottom(10);
    hbox.set_margin_start(12);
    hbox.set_margin_end(12);

    // Pin indicator
    if entry.pinned {
        let pin = gtk::Label::new(Some("📌"));
        pin.set_width_chars(2);
        hbox.append(&pin);
    }

    // Content preview
    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 2);
    vbox.set_hexpand(true);

    let preview = gtk::Label::new(Some(&entry.preview()));
    preview.set_halign(gtk::Align::Start);
    preview.set_ellipsize(gtk::pango::EllipsizeMode::End);
    preview.set_max_width_chars(40);
    vbox.append(&preview);

    // Metadata
    let type_str = match entry.content_type {
        ContentType::Text => "Texte",
        ContentType::Image => "Image",
        ContentType::File => "Fichier",
    };
    let meta = gtk::Label::new(Some(&format!(
        "{} · {}",
        entry.created_at.format("%d/%m %H:%M"),
        type_str
    )));
    meta.set_halign(gtk::Align::Start);
    meta.add_css_class("dim-label");
    meta.add_css_class("caption");
    vbox.append(&meta);

    hbox.append(&vbox);
    row.set_child(Some(&hbox));
    row
}

fn copy_entry_to_clipboard(entry: &ClipboardEntry) {
    match entry.content_type {
        ContentType::Text => {
            if let Err(e) = set_clipboard_text(&entry.content) {
                error!("Failed to copy text: {}", e);
            } else {
                info!("Copied text entry {} to clipboard", entry.id);
            }
        }
        ContentType::Image => {
            if let Some(ref data) = entry.image_data {
                if let Err(e) = set_clipboard_image(data.clone()) {
                    error!("Failed to copy image: {}", e);
                } else {
                    info!("Copied image entry {} to clipboard", entry.id);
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

fn show_context_menu(
    storage: &Storage,
    list_box: &gtk::ListBox,
    entries: &Rc<RefCell<Vec<ClipboardEntry>>>,
    status_label: &gtk::Label,
    search_entry: &gtk::SearchEntry,
    entry: &ClipboardEntry,
    x: f64,
    y: f64,
) {
    let menu = gtk::Popover::new();
    menu.set_parent(list_box);
    menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));

    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    vbox.set_margin_top(6);
    vbox.set_margin_bottom(6);

    let entry_id = entry.id;
    let is_pinned = entry.pinned;

    // Pin / Unpin button
    let pin_label = if is_pinned { "📌 Dé-épingler" } else { "📌 Épingler" };
    let pin_btn = gtk::Button::with_label(pin_label);
    pin_btn.add_css_class("flat");
    pin_btn.set_halign(gtk::Align::Fill);
    {
        let storage = storage.clone();
        let list_box = list_box.clone();
        let entries = entries.clone();
        let status_label = status_label.clone();
        let search_entry = search_entry.clone();
        let menu = menu.clone();
        pin_btn.connect_clicked(move |_| {
            if let Err(e) = storage.toggle_pin(entry_id) {
                error!("Failed to toggle pin: {}", e);
            }
            menu.popdown();
            let query = search_entry.text().to_string();
            refresh_list(&storage, &list_box, &entries, &status_label, &query);
        });
    }
    vbox.append(&pin_btn);

    // Delete button (only for non-pinned)
    if !is_pinned {
        let del_btn = gtk::Button::with_label("🗑 Supprimer");
        del_btn.add_css_class("flat");
        del_btn.set_halign(gtk::Align::Fill);
        {
            let storage = storage.clone();
            let list_box = list_box.clone();
            let entries = entries.clone();
            let status_label = status_label.clone();
            let search_entry = search_entry.clone();
            let menu = menu.clone();
            del_btn.connect_clicked(move |_| {
                if let Err(e) = storage.delete_entry(entry_id) {
                    error!("Failed to delete entry: {}", e);
                }
                menu.popdown();
                let query = search_entry.text().to_string();
                refresh_list(&storage, &list_box, &entries, &status_label, &query);
            });
        }
        vbox.append(&del_btn);
    }

    menu.set_child(Some(&vbox));
    menu.popup();
}
