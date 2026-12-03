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

## Ce que Hyprsimple génère (couche d'adaptation : `core/src/lua.rs`, `core/src/hypr.rs`)
- `~/.config/hypr/hyprsimple/generated.lua` : `hl.monitor`, `hl.config` (general, decoration),
  `hl.curve`/`hl.animation`, `hl.bind` avec `hl.dsp.*`, `hl.on("hyprland.start", …)`.
- Après `reload`, le cœur lit `configerrors` et ne retient que les erreurs qui mentionnent
  « hyprsimple » : si elles existent, le changement est annulé (rollback).

## Non vérifié
La documentation de hypr.land n'était pas accessible depuis l'environnement de développement.
La syntaxe `hl.*` vient de `example/hyprland.lua` (dépôt Hyprland) et d'une référence tierce ;
les points suivants n'ont **jamais été exécutés contre un vrai Hyprland** et sont à valider :
`hl.animation({leaf="global", …})`, la clé `scale` en chaîne dans `hl.monitor`,
`hl.dsp.window.fullscreen()` sans argument, la requête `configerrors`, l'unité de `speed`,
`hyprctl dispatch dpms` (Hypridle) et les variables `IRONBAR_CONFIG`/`IRONBAR_CSS`.
Le Lua généré est vérifié syntaxiquement (`luac -p`) mais pas sémantiquement.
