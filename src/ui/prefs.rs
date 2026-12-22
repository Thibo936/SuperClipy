use gtk4::prelude::*;
use gtk4::{self as gtk};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::rc::Rc;
use tracing::{error, info};

use crate::config::{Config, SharedConfig};
use crate::shortcut;

pub fn show_preferences_window<F>(
    app: &adw::Application,
    config: SharedConfig,
    on_config_changed: F,
) where
    F: Fn(&Config) + 'static,
{
    let on_config_changed: Rc<dyn Fn(&Config)> = Rc::new(on_config_changed);

    let win = adw::PreferencesWindow::builder()
        .application(app)
        .title("Préférences — SuperClipy")
        .default_width(520)
        .default_height(620)
        .search_enabled(false)
        .build();

    let current = config.read().unwrap().clone();

    // --- Page 1: Général ---
    let general_page = adw::PreferencesPage::builder()
        .title("Général")
        .icon_name("preferences-system-symbolic")
        .build();

    // History group
    let history_group = adw::PreferencesGroup::builder()
        .title("Historique")
        .description("Paramètres de stockage et de surveillance du presse-papiers")
        .build();

    let max_entries_adj = gtk::Adjustment::new(
        current.max_entries as f64,
        10.0,
        50_000.0,
        50.0,
        250.0,
        0.0,
    );
    let max_entries_row = adw::SpinRow::builder()
        .title("Nombre maximal d'entrées")
        .subtitle("Les entrées épinglées ne sont jamais supprimées")
        .adjustment(&max_entries_adj)
        .build();
    {
        let config = config.clone();
        let cb = on_config_changed.clone();
        max_entries_row.connect_value_notify(move |row| {
            let mut cfg = config.write().unwrap();
            cfg.max_entries = row.value().round() as usize;
            save_and_notify(&mut cfg, &cb);
        });
    }
    history_group.add(&max_entries_row);

    let poll_adj = gtk::Adjustment::new(
        current.poll_interval_ms as f64,
        100.0,
        10_000.0,
        50.0,
        250.0,
        0.0,
    );
    let poll_row = adw::SpinRow::builder()
        .title("Intervalle de surveillance (ms)")
        .subtitle("Fréquence de vérification du presse-papiers")
        .adjustment(&poll_adj)
        .build();
    {
        let config = config.clone();
        let cb = on_config_changed.clone();
        poll_row.connect_value_notify(move |row| {
            let mut cfg = config.write().unwrap();
            cfg.poll_interval_ms = row.value().round() as u64;
            save_and_notify(&mut cfg, &cb);
        });
    }
    history_group.add(&poll_row);

    let ignore_pw_row = adw::SwitchRow::builder()
        .title("Ignorer les mots de passe")
        .subtitle("Respecte l'indice Wayland x-kde-passwordManagerHint")
        .active(current.ignore_password_managers)
        .build();
    {
        let config = config.clone();
        let cb = on_config_changed.clone();
        ignore_pw_row.connect_active_notify(move |row| {
            let mut cfg = config.write().unwrap();
            cfg.ignore_password_managers = row.is_active();
            save_and_notify(&mut cfg, &cb);
        });
    }
    history_group.add(&ignore_pw_row);
    general_page.add(&history_group);

    // Appearance group
    let ui_group = adw::PreferencesGroup::builder()
        .title("Apparence")
        .description("Dimensions par défaut de la popup de recherche")
        .build();

    let width_adj = gtk::Adjustment::new(current.ui.width as f64, 280.0, 1920.0, 10.0, 50.0, 0.0);
    let width_row = adw::SpinRow::builder()
        .title("Largeur de la fenêtre (px)")
        .adjustment(&width_adj)
        .build();
    {
        let config = config.clone();
        let cb = on_config_changed.clone();
        width_row.connect_value_notify(move |row| {
            let mut cfg = config.write().unwrap();
            cfg.ui.width = row.value().round() as i32;
            save_and_notify(&mut cfg, &cb);
        });
    }
    ui_group.add(&width_row);

    let height_adj =
        gtk::Adjustment::new(current.ui.height as f64, 300.0, 1440.0, 10.0, 50.0, 0.0);
    let height_row = adw::SpinRow::builder()
        .title("Hauteur de la fenêtre (px)")
        .adjustment(&height_adj)
        .build();
    {
        let config = config.clone();
        let cb = on_config_changed.clone();
        height_row.connect_value_notify(move |row| {
            let mut cfg = config.write().unwrap();
            cfg.ui.height = row.value().round() as i32;
            save_and_notify(&mut cfg, &cb);
        });
    }
    ui_group.add(&height_row);
    general_page.add(&ui_group);

    // System integration group
    let system_group = adw::PreferencesGroup::builder()
        .title("Système et raccourci")
        .description("Sur Ubuntu GNOME, Super+V est déjà attribué aux notifications par défaut")
        .build();

    let autostart_row = adw::SwitchRow::builder()
        .title("Démarrer avec la session")
        .subtitle("Crée ou supprime ~/.config/autostart/superclipy.desktop")
        .active(Config::is_autostart_enabled())
        .build();
    autostart_row.connect_active_notify(|row| {
        if let Err(e) = Config::set_autostart_enabled(row.is_active()) {
            error!("Failed to update autostart setting: {}", e);
        }
    });
    system_group.add(&autostart_row);

    let shortcut_value = shortcut::get_gnome_shortcut().unwrap_or_else(|| current.shortcut.clone());
    let shortcut_entry = adw::EntryRow::builder()
        .title("Raccourci global GNOME (ex. <Super><Shift>v)")
        .text(&shortcut_value)
        .build();
    let shortcut_status = adw::ActionRow::builder()
        .title("État du raccourci")
        .subtitle(if !shortcut::gsettings_available() {
            "gsettings indisponible — configure « superclipy --toggle » dans ton bureau"
        } else if shortcut::get_gnome_shortcut().is_some() {
            "Raccourci GNOME enregistré"
        } else if shortcut::is_gnome_desktop() {
            "Aucun raccourci GNOME configuré"
        } else {
            "Bureau non GNOME — utilise « superclipy --toggle »"
        })
        .build();

    let apply_btn = gtk::Button::with_label("Appliquer");
    apply_btn.set_valign(gtk::Align::Center);
    apply_btn.add_css_class("suggested-action");
    apply_btn.set_sensitive(shortcut::gsettings_available());

    let remove_btn = gtk::Button::with_label("Retirer");
    remove_btn.set_valign(gtk::Align::Center);
    remove_btn.set_sensitive(shortcut::gsettings_available());

    {
        let config = config.clone();
        let cb = on_config_changed.clone();
        let shortcut_entry = shortcut_entry.clone();
        let shortcut_status = shortcut_status.clone();
        apply_btn.connect_clicked(move |_| {
            let binding = shortcut_entry.text().to_string();
            let exec = std::env::current_exe()
                .ok()
                .and_then(|p| p.to_str().map(|s| s.to_string()))
                .filter(|s| !s.contains("target/debug") && !s.contains("target/release"))
                .unwrap_or_else(|| "superclipy".to_string());
            let cmd = format!("{exec} --toggle");
            match shortcut::install_gnome_shortcut(&binding, &cmd) {
                Ok(()) => {
                    let mut cfg = config.write().unwrap();
                    cfg.shortcut = binding.trim().to_string();
                    save_and_notify(&mut cfg, &cb);
                    shortcut_status.set_subtitle("Raccourci GNOME enregistré");
                    info!("Installed GNOME shortcut: {} -> {}", binding, cmd);
                }
                Err(e) => {
                    error!("Failed to install GNOME shortcut: {}", e);
                    shortcut_status.set_subtitle(&format!("Erreur : {e}"));
                }
            }
        });
    }

    {
        let shortcut_status = shortcut_status.clone();
        remove_btn.connect_clicked(move |_| match shortcut::remove_gnome_shortcut() {
            Ok(()) => {
                shortcut_status.set_subtitle("Raccourci GNOME retiré");
                info!("Removed GNOME shortcut");
            }
            Err(e) => {
                error!("Failed to remove GNOME shortcut: {}", e);
                shortcut_status.set_subtitle(&format!("Erreur : {e}"));
            }
        });
    }

    shortcut_entry.add_suffix(&apply_btn);
    shortcut_status.add_suffix(&remove_btn);
    system_group.add(&shortcut_entry);
    system_group.add(&shortcut_status);
    general_page.add(&system_group);

    win.add(&general_page);

    // --- Page 2: Exclusions ---
    let excl_page = adw::PreferencesPage::builder()
        .title("Exclusions")
        .icon_name("security-high-symbolic")
        .build();

    let add_group = adw::PreferencesGroup::builder()
        .title("Applications exclues")
        .description(
            "Les copies provenant de fenêtres contenant ces motifs sont ignorées (Hyprland, Sway, X11)",
        )
        .build();

    let new_pattern_row = adw::EntryRow::builder()
        .title("Nom ou classe de l'application")
        .build();
    let add_btn = gtk::Button::with_label("Ajouter");
    add_btn.set_valign(gtk::Align::Center);
    add_btn.add_css_class("suggested-action");
    new_pattern_row.add_suffix(&add_btn);
    add_group.add(&new_pattern_row);
    excl_page.add(&add_group);

    let list_group = adw::PreferencesGroup::builder()
        .title("Règles actives")
        .build();
    let list_box = gtk::ListBox::new();
    list_box.add_css_class("boxed-list");
    list_box.set_selection_mode(gtk::SelectionMode::None);
    list_group.add(&list_box);
    excl_page.add(&list_group);

    fn rebuild_exclusions(
        list_box: &gtk::ListBox,
        config: &SharedConfig,
        cb: &Rc<dyn Fn(&Config)>,
    ) {
        while let Some(child) = list_box.first_child() {
            list_box.remove(&child);
        }
        let patterns = config.read().unwrap().excluded_apps.clone();
        if patterns.is_empty() {
            let row = adw::ActionRow::builder()
                .title("Aucune application exclue")
                .build();
            list_box.append(&row);
            return;
        }
        for pattern in patterns {
            let row = adw::ActionRow::builder().title(&pattern).build();
            let del_btn = gtk::Button::from_icon_name("user-trash-symbolic");
            del_btn.add_css_class("flat");
            del_btn.set_valign(gtk::Align::Center);
            del_btn.set_tooltip_text(Some("Retirer cette exclusion"));
            {
                let config = config.clone();
                let cb = cb.clone();
                let list_box = list_box.clone();
                let target = pattern.clone();
                del_btn.connect_clicked(move |_| {
                    {
                        let mut cfg = config.write().unwrap();
                        cfg.excluded_apps.retain(|p| p != &target);
                        save_and_notify(&mut cfg, &cb);
                    }
                    rebuild_exclusions(&list_box, &config, &cb);
                });
            }
            row.add_suffix(&del_btn);
            list_box.append(&row);
        }
    }

    rebuild_exclusions(&list_box, &config, &on_config_changed);

    {
        let config = config.clone();
        let cb = on_config_changed.clone();
        let list_box = list_box.clone();
        let new_pattern_row = new_pattern_row.clone();
        add_btn.connect_clicked(move |_| {
            let pattern = new_pattern_row.text().trim().to_string();
            if pattern.is_empty() {
                return;
            }
            {
                let mut cfg = config.write().unwrap();
                cfg.excluded_apps.push(pattern);
                save_and_notify(&mut cfg, &cb);
            }
            new_pattern_row.set_text("");
            rebuild_exclusions(&list_box, &config, &cb);
        });
    }

    win.add(&excl_page);
    win.present();
}

fn save_and_notify(cfg: &mut Config, cb: &Rc<dyn Fn(&Config)>) {
    cfg.validate();
    if let Err(e) = cfg.save() {
        error!("Failed to save config: {}", e);
    }
    cb(cfg);
}
