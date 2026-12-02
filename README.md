# Hyprsimple

Bureau Wayland minimal basé sur Hyprland, écrit en Rust.

## Installer
    curl -fsSL https://raw.githubusercontent.com/CHANGE-MOI/Hyprsimple/main/install.sh | sh

## Hyprland
Voir `integrations/HYPRLAND.md`.

## Étapes
1. Workspace et protocole (fait)
2. Moteur de fond d'écran (image fixe : fait ; vidéo, WebP, shaders : à faire)
3. Gestionnaire central et sauvegardes (fait : supervision, IPC Hyprland, rollback)
4. Interface Slint
5. API widgets
6. Intégration Ironbar
7. Optimisation

## Tester le fond d'écran
    cargo run -p hyprsimple-wallpaper -- ~/Images/mon-fond.png
