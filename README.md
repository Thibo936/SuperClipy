# SuperClipy

Gestionnaire d'historique de presse-papiers pour Ubuntu (Wayland), écrit en Rust + GTK4 / libadwaita.

## Fonctionnalités

- 📋 **Surveillance persistante** : texte, images (compressées en PNG + dédupliquées par SHA-256) et fichiers (`text/uri-list`)
- 🔒 **Confidentialité** :
  - Respecte l'indice MIME Wayland `x-kde-passwordManagerHint` (`secret`) émis par KeePassXC, Bitwarden, etc. (via `wl-paste` si installé)
  - Blacklist par application (`excluded_apps`) avec détection active best-effort (Hyprland, Sway, X11/XWayland)
- 💾 **Historique persistant** : stockage SQLite avec migration de schéma automatique et nettoyage des anciennes entrées
- 🖼 **Miniatures & filtres** : aperçu d'images dans la liste et filtres rapides (`Tout`, `Épinglés`, `Texte`, `Images`, `Fichiers`)
- 🔍 **Recherche instantanée** : recherche sécurisée (échappement `%`/`_`) et rafraîchissement en direct quand la popup est ouverte
- 📌 **Épinglage & suppression** : épingler/dé-épingler, supprimer une entrée ou vider tout l'historique non épinglé (avec confirmation)
- ⌨️ **Navigation clavier complète** : `↓`/`↑`, `Entrée`, `Échap`, `Ctrl+F`, `Ctrl+P`, `Suppr`, `Ctrl+,`
- 🖥 **Barre système** : icône StatusNotifierItem (`ksni`) avec accès aux 10 dernières entrées, Préférences, Vider et Quitter
- ⚙️ **Fenêtre de préférences** : limites d'historique, intervalle, protection mots de passe, dimensions, exclusions, démarrage auto et raccourci GNOME
- 🔌 **Instance unique & CLI** : `--toggle`, `--show`, `--prefs`, `--quit`

## Prérequis

```bash
sudo apt install pkg-config libgtk-4-dev libadwaita-1-dev libdbus-1-dev libwayland-dev
# Recommandé sous Wayland pour les fichiers (text/uri-list) et x-kde-passwordManagerHint :
sudo apt install wl-clipboard
```

## Compilation et tests

```bash
cargo test
cargo clippy --all-targets
cargo build --release
```

Pour activer des logs détaillés :

```bash
RUST_LOG=debug ./target/release/superclipy
```

## Installation

```bash
# Copier le binaire
sudo cp target/release/superclipy /usr/local/bin/

# Configurer le démarrage automatique (ou via la fenêtre de préférences)
mkdir -p ~/.config/autostart
cp data/superclipy.desktop ~/.config/autostart/

# Lancer en arrière-plan
superclipy &
```

## Raccourci clavier global

SuperClipy fonctionne en instance unique : la commande `superclipy --toggle` ouvre ou masque instantanément la popup.

- **Ubuntu / GNOME** : configurable directement dans **Préférences → Système et raccourci** (par défaut `<Super><Shift>v`, car `Super+V` est déjà utilisé par le centre de notifications GNOME).
- **Hyprland** : `bind = SUPER SHIFT, V, exec, superclipy --toggle`
- **Sway** : `bindsym $mod+Shift+v exec superclipy --toggle`
- **KDE Plasma** : Paramètres système → Raccourcis → Ajouter une commande (`superclipy --toggle`)

## Configuration

Le fichier `~/.config/superclipy/config.toml` est créé automatiquement au premier lancement :

```toml
max_entries = 1000
poll_interval_ms = 500
ignore_password_managers = true
shortcut = "<Super><Shift>v"
excluded_apps = [
    "KeePassXC",
    "Bitwarden",
    "1Password",
]

[ui]
width = 420
height = 600
```

Les données sont stockées dans `~/.local/share/superclipy/history.db` (SQLite).

## Raccourcis dans la popup

| Touche | Action |
|---|---|
| `Entrée` / clic | Copier l'entrée sélectionnée et fermer |
| `Échap` | Fermer la popup |
| `↓` / `↑` | Naviguer entre la recherche et la liste |
| `Ctrl+F` | Revenir à la barre de recherche |
| `Ctrl+P` | Épingler / dé-épingler l'entrée sélectionnée |
| `Suppr` (ou `Shift+Suppr` depuis la recherche) | Supprimer l'entrée non épinglée sélectionnée |
| `Ctrl+,` | Ouvrir les préférences |

## Options CLI

- `superclipy` : démarre le démon en barre système (si déjà lancé, affiche la popup)
- `superclipy --toggle` (`-t`) : affiche ou masque la popup
- `superclipy --show` (`-s`) : affiche la popup
- `superclipy --prefs` (`-p`) : ouvre les préférences
- `superclipy --quit` (`-q`) : arrête l'instance en cours

## Architecture

```text
src/
├── main.rs        # Point d'entrée, instance unique GTK, flags CLI, coordination
├── clipboard.rs   # Thread propriétaire persistant (arboard + Wayland), PNG, SHA-256, uri-list
├── config.rs      # Configuration TOML, validation et autostart
├── security.rs    # Indice x-kde-passwordManagerHint et détection app active
├── shortcut.rs    # Gestion du raccourci personnalisé GNOME (gsettings)
├── storage.rs     # Stockage SQLite, migration de schéma, recherche, filtres, pin, cleanup
└── ui/
    ├── mod.rs
    ├── popup.rs   # Fenêtre GTK4/libadwaita, miniatures, filtres, raccourcis clavier
    ├── prefs.rs   # Fenêtre de préférences libadwaita
    └── tray.rs    # Icône barre système (ksni / StatusNotifierItem)
```

## Licence

Apache-2.0 — voir [LICENSE](LICENSE).
