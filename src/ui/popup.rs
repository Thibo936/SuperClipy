use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{self as gtk, gdk};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use tracing::{error, info};

use crate::clipboard::ClipboardHandle;
use crate::config::{Config, SharedConfig};
use crate::storage::{ClipboardEntry, ContentType, EntryFilter, Storage};

const POPUP_LIST_LIMIT: usize = 200;

#[derive(Clone)]
pub struct PopupWindow {
    storage: Storage,
    clipboard: ClipboardHandle,
    window: adw::Window,
    list_box: gtk::ListBox,
    search_entry: gtk::SearchEntry,
    status_label: gtk::Label,
    entries: Rc<RefCell<Vec<ClipboardEntry>>>,
    filter: Rc<RefCell<EntryFilter>>,
}

impl PopupWindow {
    pub fn new<F>(
        app: &adw::Application,
        storage: Storage,
        config: SharedConfig,
        clipboard: ClipboardHandle,
        on_open_prefs: F,
    ) -> Self
    where
        F: Fn() + 'static,
    {
        let (width, height) = {
            let cfg = config.read().unwrap();
            (cfg.ui.width, cfg.ui.height)
        };

        let window = adw::Window::builder()
            .application(app)
            .title("SuperClipy")
            .default_width(width)
            .default_height(height)
            .hide_on_close(true)
            .build();

        let main_box = gtk::Box::new(gtk::Orientation::Vertical, 0);

        // Header bar
        let header = adw::HeaderBar::new();
        let title = adw::WindowTitle::new("SuperClipy", "Historique du presse-papiers");
        header.set_title_widget(Some(&title));

        let clear_btn = gtk::Button::from_icon_name("edit-clear-all-symbolic");
        clear_btn.set_tooltip_text(Some("Tout effacer (hors entrées épinglées)"));
        header.pack_start(&clear_btn);

        let prefs_btn = gtk::Button::from_icon_name("preferences-system-symbolic");
        prefs_btn.set_tooltip_text(Some("Préférences (Ctrl+,)"));
        header.pack_end(&prefs_btn);

        main_box.append(&header);

        // Search entry
        let search_entry = gtk::SearchEntry::new();
        search_entry.set_placeholder_text(Some("Rechercher… (Entrée copier, Échap fermer)"));
        search_entry.set_margin_top(10);
        search_entry.set_margin_bottom(6);
        search_entry.set_margin_start(12);
        search_entry.set_margin_end(12);
        main_box.append(&search_entry);

        // Filter bar
        let filter_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        filter_box.add_css_class("linked");
        filter_box.set_margin_start(12);
        filter_box.set_margin_end(12);
        filter_box.set_margin_bottom(10);
        filter_box.set_homogeneous(true);

        let btn_all = gtk::ToggleButton::with_label("Tout");
        btn_all.set_active(true);
        let btn_pinned = gtk::ToggleButton::with_label("Épinglés");
        btn_pinned.set_group(Some(&btn_all));
        let btn_text = gtk::ToggleButton::with_label("Texte");
        btn_text.set_group(Some(&btn_all));
        let btn_image = gtk::ToggleButton::with_label("Images");
        btn_image.set_group(Some(&btn_all));
        let btn_file = gtk::ToggleButton::with_label("Fichiers");
        btn_file.set_group(Some(&btn_all));

        for btn in [&btn_all, &btn_pinned, &btn_text, &btn_image, &btn_file] {
            btn.add_css_class("caption");
            filter_box.append(btn);
        }
        main_box.append(&filter_box);

        // Scrolled window with list
        let scrolled = gtk::ScrolledWindow::new();
        scrolled.set_vexpand(true);
        scrolled.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);

        let list_box = gtk::ListBox::new();
        list_box.add_css_class("boxed-list");
        list_box.set_margin_start(12);
        list_box.set_margin_end(12);
        list_box.set_margin_bottom(8);
        list_box.set_selection_mode(gtk::SelectionMode::Single);

        let empty_label = gtk::Label::new(Some("Aucune entrée dans l'historique"));
        empty_label.add_css_class("dim-label");
        empty_label.set_margin_top(48);
        empty_label.set_margin_bottom(48);
        list_box.set_placeholder(Some(&empty_label));

        scrolled.set_child(Some(&list_box));
        main_box.append(&scrolled);

        // Status bar
        let status_label = gtk::Label::new(Some(""));
        status_label.add_css_class("dim-label");
        status_label.add_css_class("caption");
        status_label.set_margin_top(4);
        status_label.set_margin_bottom(8);
        main_box.append(&status_label);

        window.set_content(Some(&main_box));

        let entries = Rc::new(RefCell::new(Vec::new()));
        let filter = Rc::new(RefCell::new(EntryFilter::All));

        let popup = Self {
            storage,
            clipboard,
            window,
            list_box,
            search_entry,
            status_label,
            entries,
            filter,
        };

        popup.setup_signals(
            clear_btn,
            prefs_btn,
            [
                (btn_all, EntryFilter::All),
                (btn_pinned, EntryFilter::Pinned),
                (btn_text, EntryFilter::Text),
                (btn_image, EntryFilter::Image),
                (btn_file, EntryFilter::File),
            ],
            Rc::new(on_open_prefs),
        );
        popup
    }

    fn setup_signals(
        &self,
        clear_btn: gtk::Button,
        prefs_btn: gtk::Button,
        filter_buttons: [(gtk::ToggleButton, EntryFilter); 5],
        on_open_prefs: Rc<dyn Fn()>,
    ) {
        // Header buttons
        {
            let popup = self.clone();
            clear_btn.connect_clicked(move |_| {
                popup.prompt_clear_unpinned();
            });
        }
        {
            let on_open_prefs = on_open_prefs.clone();
            prefs_btn.connect_clicked(move |_| {
                on_open_prefs();
            });
        }

        // Filter toggle buttons
        for (btn, target_filter) in filter_buttons {
            let popup = self.clone();
            btn.connect_toggled(move |b| {
                if b.is_active() {
                    *popup.filter.borrow_mut() = target_filter;
                    popup.refresh();
                }
            });
        }

        // Search entry changed -> refresh list
        {
            let popup = self.clone();
            self.search_entry.connect_search_changed(move |_| {
                popup.refresh();
            });
        }

        // Enter in SearchEntry -> activate selected (or first) row
        {
            let popup = self.clone();
            self.search_entry.connect_activate(move |_| {
                if let Some(row) = popup
                    .list_box
                    .selected_row()
                    .or_else(|| popup.list_box.row_at_index(0))
                {
                    row.emit_activate();
                }
            });
        }

        // Row activated (Enter or click) -> copy to clipboard, bump timestamp, hide
        {
            let popup = self.clone();
            self.list_box.connect_row_activated(move |_list, row| {
                let index = row.index();
                if index < 0 {
                    return;
                }
                let entry = popup.entries.borrow().get(index as usize).cloned();
                if let Some(entry) = entry {
                    popup.copy_and_hide(&entry);
                }
            });
        }

        // Right-click -> context menu (copy / pin / delete)
        {
            let popup = self.clone();
            let gesture = gtk::GestureClick::new();
            gesture.set_button(gdk::BUTTON_SECONDARY);
            gesture.connect_pressed(move |_gesture, _n_press, x, y| {
                if let Some(row) = popup.list_box.row_at_y(y as i32) {
                    let index = row.index();
                    if index >= 0 {
                        let entry = popup.entries.borrow().get(index as usize).cloned();
                        if let Some(entry) = entry {
                            popup.list_box.select_row(Some(&row));
                            show_context_menu(&popup, &entry, x, y);
                        }
                    }
                }
            });
            self.list_box.add_controller(gesture);
        }

        // Window-level keyboard shortcuts (capture phase so arrows/Escape work from SearchEntry)
        {
            let popup = self.clone();
            let on_open_prefs = on_open_prefs.clone();
            let key_ctrl = gtk::EventControllerKey::new();
            key_ctrl.set_propagation_phase(gtk::PropagationPhase::Capture);
            key_ctrl.connect_key_pressed(move |_ctrl, key, _code, state| {
                let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
                let shift = state.contains(gdk::ModifierType::SHIFT_MASK);

                if key == gdk::Key::Escape {
                    popup.hide();
                    return glib::Propagation::Stop;
                }

                if ctrl {
                    match key {
                        gdk::Key::f | gdk::Key::F => {
                            popup.search_entry.grab_focus();
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::p | gdk::Key::P => {
                            popup.toggle_pin_selected();
                            return glib::Propagation::Stop;
                        }
                        gdk::Key::comma => {
                            on_open_prefs();
                            return glib::Propagation::Stop;
                        }
                        _ => {}
                    }
                }

                if key == gdk::Key::Down && popup.search_entry_is_focused() {
                    let target_idx = popup
                        .list_box
                        .selected_row()
                        .map(|r| r.index())
                        .unwrap_or(0);
                    if let Some(row) = popup.list_box.row_at_index(target_idx) {
                        popup.list_box.select_row(Some(&row));
                        row.grab_focus();
                        return glib::Propagation::Stop;
                    }
                }

                if key == gdk::Key::Up && !popup.search_entry_is_focused() {
                    if let Some(row) = popup.list_box.selected_row() {
                        if row.index() == 0 {
                            popup.search_entry.grab_focus();
                            return glib::Propagation::Stop;
                        }
                    }
                }

                if key == gdk::Key::Delete && (shift || !popup.search_entry_is_focused()) {
                    popup.delete_selected();
                    return glib::Propagation::Stop;
                }

                glib::Propagation::Proceed
            });
            self.window.add_controller(key_ctrl);
        }

        self.refresh();
    }

    fn search_entry_is_focused(&self) -> bool {
        gtk::prelude::GtkWindowExt::focus(&self.window)
            .map(|w| w == self.search_entry || w.is_ancestor(&self.search_entry))
            .unwrap_or(false)
    }

    fn selected_entry(&self) -> Option<ClipboardEntry> {
        let row = self.list_box.selected_row()?;
        let idx = row.index();
        if idx < 0 {
            return None;
        }
        self.entries.borrow().get(idx as usize).cloned()
    }

    fn copy_and_hide(&self, entry: &ClipboardEntry) {
        if let Err(e) = self.clipboard.copy_entry(entry) {
            error!("Failed to copy entry {}: {}", entry.id, e);
        } else {
            let _ = self.storage.touch_entry(entry.id);
            info!("Copied entry {} to clipboard", entry.id);
        }
        self.hide();
        self.search_entry.set_text("");
    }

    fn toggle_pin_selected(&self) {
        if let Some(entry) = self.selected_entry() {
            if let Err(e) = self.storage.toggle_pin(entry.id) {
                error!("Failed to toggle pin: {}", e);
            }
            self.refresh();
        }
    }

    fn delete_selected(&self) {
        if let Some(entry) = self.selected_entry() {
            if entry.pinned {
                return;
            }
            if let Err(e) = self.storage.delete_entry(entry.id) {
                error!("Failed to delete entry: {}", e);
            }
            self.refresh();
        }
    }

    pub fn prompt_clear_unpinned(&self) {
        let dialog = adw::AlertDialog::new(
            Some("Vider l'historique ?"),
            Some("Toutes les entrées non épinglées seront supprimées définitivement."),
        );
        dialog.add_response("cancel", "Annuler");
        dialog.add_response("clear", "Effacer");
        dialog.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");

        let popup = self.clone();
        dialog.choose(&self.window, None::<&gtk::gio::Cancellable>, move |resp| {
            if resp == "clear" {
                match popup.storage.clear_unpinned() {
                    Ok(removed) => {
                        info!("Cleared {} unpinned clipboard entries", removed);
                        popup.refresh();
                    }
                    Err(e) => error!("Failed to clear history: {}", e),
                }
            }
        });
    }

    pub fn refresh(&self) {
        while let Some(child) = self.list_box.first_child() {
            self.list_box.remove(&child);
        }

        let query = self.search_entry.text().to_string();
        let filter = *self.filter.borrow();

        match self.storage.query_entries(&query, filter, POPUP_LIST_LIMIT) {
            Ok(fetched) => {
                let count = fetched.len();
                *self.entries.borrow_mut() = fetched;

                for entry in self.entries.borrow().iter() {
                    let row = create_entry_row(entry);
                    self.list_box.append(&row);
                }

                if let Some(first) = self.list_box.row_at_index(0) {
                    self.list_box.select_row(Some(&first));
                }

                let total = self.storage.count().unwrap_or(count);
                if count == total && query.trim().is_empty() && filter == EntryFilter::All {
                    self.status_label.set_text(&format!("{count} entrée(s)"));
                } else {
                    self.status_label
                        .set_text(&format!("{count} affichée(s) · {total} au total"));
                }
            }
            Err(e) => {
                error!("Failed to load entries: {}", e);
                self.status_label.set_text("Erreur de chargement");
            }
        }
    }

    pub fn refresh_if_visible(&self) {
        if self.window.is_visible() {
            self.refresh();
        }
    }

    pub fn apply_config(&self, cfg: &Config) {
        self.window.set_default_size(cfg.ui.width, cfg.ui.height);
    }

    pub fn show(&self) {
        self.refresh();
        self.window.present();
        self.search_entry.grab_focus();
    }

    pub fn hide(&self) {
        self.window.set_visible(false);
    }

    pub fn toggle(&self) {
        if self.window.is_visible() {
            self.hide();
        } else {
            self.show();
        }
    }
}

fn create_entry_row(entry: &ClipboardEntry) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();

    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    hbox.set_margin_top(8);
    hbox.set_margin_bottom(8);
    hbox.set_margin_start(12);
    hbox.set_margin_end(12);

    // Pin indicator
    if entry.pinned {
        let pin = gtk::Image::from_icon_name("view-pin-symbolic");
        pin.add_css_class("accent");
        pin.set_valign(gtk::Align::Center);
        hbox.append(&pin);
    }

    // Optional thumbnail for images / type icon for files
    match entry.content_type {
        ContentType::Image => {
            if let Some(ref png_bytes) = entry.image_data {
                let gbytes = glib::Bytes::from(png_bytes);
                if let Ok(texture) = gdk::Texture::from_bytes(&gbytes) {
                    let pic = gtk::Picture::for_paintable(&texture);
                    pic.set_content_fit(gtk::ContentFit::Contain);
                    pic.set_size_request(56, 42);
                    pic.set_can_shrink(true);
                    let frame = gtk::Frame::new(None);
                    frame.set_child(Some(&pic));
                    frame.set_valign(gtk::Align::Center);
                    hbox.append(&frame);
                } else {
                    let icon = gtk::Image::from_icon_name("image-x-generic-symbolic");
                    hbox.append(&icon);
                }
            }
        }
        ContentType::File => {
            let icon = gtk::Image::from_icon_name("text-x-generic-symbolic");
            icon.set_valign(gtk::Align::Center);
            hbox.append(&icon);
        }
        ContentType::Text => {}
    }

    // Content preview & metadata
    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 2);
    vbox.set_hexpand(true);
    vbox.set_valign(gtk::Align::Center);

    let preview = gtk::Label::new(Some(&entry.preview()));
    preview.set_halign(gtk::Align::Start);
    preview.set_ellipsize(gtk::pango::EllipsizeMode::End);
    preview.set_max_width_chars(44);
    preview.set_xalign(0.0);
    vbox.append(&preview);

    let meta = gtk::Label::new(Some(&entry.metadata_summary()));
    meta.set_halign(gtk::Align::Start);
    meta.add_css_class("dim-label");
    meta.add_css_class("caption");
    vbox.append(&meta);

    hbox.append(&vbox);
    row.set_child(Some(&hbox));
    row
}

fn show_context_menu(popup: &PopupWindow, entry: &ClipboardEntry, x: f64, y: f64) {
    let menu = gtk::Popover::new();
    menu.set_parent(&popup.list_box);
    menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    menu.connect_closed(|m| {
        m.unparent();
    });

    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 2);
    vbox.set_margin_top(4);
    vbox.set_margin_bottom(4);

    // Copy button
    let copy_btn = gtk::Button::with_label("Copier");
    copy_btn.add_css_class("flat");
    copy_btn.set_halign(gtk::Align::Fill);
    {
        let popup = popup.clone();
        let entry = entry.clone();
        let menu = menu.clone();
        copy_btn.connect_clicked(move |_| {
            menu.popdown();
            popup.copy_and_hide(&entry);
        });
    }
    vbox.append(&copy_btn);

    let entry_id = entry.id;
    let is_pinned = entry.pinned;

    // Pin / Unpin button
    let pin_label = if is_pinned {
        "Dé-épingler"
    } else {
        "Épingler"
    };
    let pin_btn = gtk::Button::with_label(pin_label);
    pin_btn.add_css_class("flat");
    pin_btn.set_halign(gtk::Align::Fill);
    {
        let popup = popup.clone();
        let menu = menu.clone();
        pin_btn.connect_clicked(move |_| {
            if let Err(e) = popup.storage.toggle_pin(entry_id) {
                error!("Failed to toggle pin: {}", e);
            }
            menu.popdown();
            popup.refresh();
        });
    }
    vbox.append(&pin_btn);

    // Delete button (only for non-pinned)
    if !is_pinned {
        let del_btn = gtk::Button::with_label("Supprimer");
        del_btn.add_css_class("flat");
        del_btn.add_css_class("destructive-action");
        del_btn.set_halign(gtk::Align::Fill);
        {
            let popup = popup.clone();
            let menu = menu.clone();
            del_btn.connect_clicked(move |_| {
                if let Err(e) = popup.storage.delete_entry(entry_id) {
                    error!("Failed to delete entry: {}", e);
                }
                menu.popdown();
                popup.refresh();
            });
        }
        vbox.append(&del_btn);
    }

    menu.set_child(Some(&vbox));
    menu.popup();
}
