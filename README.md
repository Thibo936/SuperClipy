# SuperClipy

Gestionnaire d'historique de presse-papiers pour Ubuntu (Wayland), écrit en Rust + GTK4.

## Fonctionnalités

- 📋 **Surveillance du presse-papiers** : détecte automatiquement texte et images copiés
- 💾 **Historique persistant** : sauvegarde dans SQLite entre les sessions
- 🔍 **Recherche instantanée** : retrouve rapidement une entrée par mot-clé
- 📌 **Épinglage** : garde les entrées importantes en haut de la liste
- 🚫 **Exclusions** : blacklist par application (gestionnaires de mots de passe, etc.)
- 🖥 **Barre système** : icône dans le panel GNOME avec accès rapide aux dernières entrées
- 🪟 **Popup de recherche** : fenêtre GTK avec liste filtrable
- 🚀 **Démarrage automatique** : se lance à l'ouverture de session

## Prérequis

```bash
sudo apt install pkg-config libgtk-4-dev libadwaita-1-dev libdbus-1-dev
```

## Compilation

```bash
cargo build --release
```

## Installation

```bash
# Copier le binaire
sudo cp target/release/superclipy /usr/local/bin/

# Configurer le démarrage automatique
mkdir -p ~/.config/autostart
cp data/superclipy.desktop ~/.config/autostart/

# Lancer maintenant
superclipy &
```

## Configuration

Le fichier de configuration est créé automatiquement au premier lancement :
`~/.config/superclipy/config.toml`

```toml
max_entries = 1000           # Nombre maximum d'entrées dans l'historique
poll_interval_ms = 500       # Intervalle de surveillance du presse-papiers (ms)
excluded_apps = [            # Applications à exclure (mots de passe, etc.)
    "KeePassXC",
    "Bitwarden",
    "1Password",
]

[ui]
width = 420                  # Largeur de la popup
height = 600                 # Hauteur de la popup
```

Les données sont stockées dans `~/.local/share/superclipy/history.db` (SQLite).

## Utilisation

- **Clic sur l'icône** dans la barre système → ouvre la popup de recherche
- **Menu clic-droit** sur l'icône → accès rapide aux 10 dernières entrées
- **Dans la popup** :
  - Tape pour rechercher
  - `Entrée` ou clic sur une entrée → copie dans le presse-papiers
  - `Clic droit` sur une entrée → épingler / supprimer

## Stack technique

| Composant | Technologie |
|---|---|
| Langage | Rust |
| GUI | GTK4 + libadwaita |
| Presse-papiers | arboard (support Wayland natif) |
| Barre système | ksni (StatusNotifierItem) |
| Stockage | SQLite (rusqlite) |
| Configuration | TOML (serde) |

## Licence

Apache-2.0 — voir [LICENSE](LICENSE)
