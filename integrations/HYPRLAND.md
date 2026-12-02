# Hyprland : ce que Hyprsimple doit respecter

Source : wiki.hypr.land (vérifié le 2026-12-02).

## IPC
- Requêtes : `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock`
  (même format que `hyprctl`). Le compositeur traite ces connexions de façon
  **synchrone** : ouvrir, écrire, lire, **fermer aussitôt**. Une connexion
  laissée ouverte gèle Hyprland jusqu'à 5 s.
- Événements : `.socket2.sock`, lignes `EVENT>>DATA`.
  Utiles : `fullscreen`, `monitoraddedv2`, `monitorremovedv2`, `configreloaded`,
  `openlayer`, `closelayer`.

## Configuration
- Depuis Hyprland 0.55, le format hyprlang est déprécié : la config est en Lua
  (`~/.config/hypr/hyprland.lua`).
- `require("hyprsimple/generated")` : chaque `require` est un scope séparé, une
  erreur dans notre fichier n'empêche pas le reste de la config.
- Rechargement : automatique à l'enregistrement, ou `hyprctl reload`.
- Un `require` d'un fichier absent lève une erreur : toujours créer le fichier
  avant d'ajouter la ligne.

## Fond d'écran
- Layer Shell (`Layer::Background`, ancré partout, zone exclusive -1).
- Échelle fractionnaire : tampon à la résolution réelle de l'écran +
  `wp_viewport` à la taille logique.
