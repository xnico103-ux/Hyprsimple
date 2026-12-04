# Hyprsimple

Bureau Wayland minimal basé sur Hyprland, écrit en Rust. Aucun composant n'est indispensable
aux autres : le cœur, le fond d'écran, la barre, l'interface et chaque widget sont des
processus indépendants (services systemd utilisateur).

```
core/        gestionnaire central : config, sauvegarde, rollback, génération Lua/Ironbar/Hyprlock, widgets
wallpaper/   fond d'écran : layer-shell + EGL/GLES (image, WebP animé, shader GLSL, vidéo GStreamer)
settings/    interface de personnalisation Slint (ne tourne que lorsqu'elle est ouverte)
widgets/     widgets (un binaire par widget) ; clock (heure), sysinfo (CPU/RAM), battery (batterie), volume (audio)
protocols/   API commune (JSON par ligne sur sockets Unix) + schéma de config TOML
integrations/ notes sur Hyprland ; config/ exemples ; systemd/ unités ; tests/ bout en bout
```

## Installer (depuis les sources)

    sudo apt install pkg-config libwayland-dev libegl-dev libgles-dev libfontconfig1-dev \
        libxkbcommon-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
    ./install.sh --from-source

Puis suivre les deux étapes affichées (ligne `require` dans `hyprland.lua`, activation de
`hyprsimple.target`). La barre nécessite [Ironbar](https://github.com/JakeStanger/ironbar) installé séparément.

## Utilisation

    hyprsimple-settings                       # interface graphique
    hyprsimple-core status                    # état
    hyprsimple-core apply theme theme.toml    # valide → sauvegarde → applique → rollback si échec
    hyprsimple-core rollback theme
    hyprsimple-core profile jeu               # changer de profil (« - » = racine)
    hyprsimple-core wallpaper pause|resume [écran]   # pour Hypridle ; écran = un seul moniteur (plein écran : automatique)
    hyprsimple-core theme list | <nom>       # thèmes prédéfinis du dossier themes/

Configuration : `~/.config/hyprsimple/{core,wallpaper,theme,hyprland,bar}.toml`
(exemples dans `config/examples/`). Avec un profil actif, tout sauf `core.toml` vit dans
`profiles/<nom>/`. Les sauvegardes sont dans `.backups/` à côté de chaque fichier.

## Développer

    cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
    cargo build --release --workspace && tests/e2e.sh   # sway headless + grim requis

Voir `integrations/HYPRLAND.md` (ce qu'on sait d'Hyprland) et `protocols/WIDGETS.md` (écrire un widget).

## État du projet

| Étape | État |
|---|---|
| Base Hyprland (Lua généré, systemd, Hypridle/Hyprlock) | fait, **non testé sur un vrai Hyprland** |
| Fond d'écran : image, WebP animé, shader, MP4 (logiciel) | fait, testé sous sway headless |
| Fond d'écran : décodage VA-API + import DMA-BUF zéro-copie (repli logiciel auto) | **implémenté, testé seulement en repli logiciel** (pas de GPU ici : à valider sur du vrai matériel) |
| Cœur, sauvegardes, rollback, profils | fait, testé |
| Interface Slint | fait, rendu vérifié, clics non testés  ; sélecteur de fichier via zenity/kdialog/yad (non vu à l’écran) |
| API et widgets | fait (widget clock) |
| Intégration Ironbar | config générée ; **non testée avec Ironbar réel** |
| Optimisation CPU/RAM/GPU/démarrage | mesurée sous sway headless (`tests/bench.sh`) ; **à refaire sur vrai GPU** |

Mesures (sway headless, rendu logiciel, image 1080p à 30 fps) : cœur prêt en 14 ms, 3 Mo, 0 % CPU ;
chaque widget 2 Mo, 0 % CPU ; fond d'écran prêt en ~660 ms, ~135 Mo (surtout la pile GL logicielle,
l'image décodée est libérée après l'envoi à la texture), 0 % CPU image fixe, actif comme en pause.

## Mosaïque ou fenêtres flottantes

`hyprland.toml` : `window_mode = "tiling"` (défaut) ou `"floating"` (toutes les fenêtres flottantes,
façon Windows ; le module Ironbar `launcher` fait office de barre des tâches). Réglable dans
l'interface (Hyprland → Fenêtres et programmes), par `hyprsimple-core windows tiling|floating|toggle`,
ou avec `Super + T`. Les fenêtres déjà ouvertes sont converties aussi (au mieux).
