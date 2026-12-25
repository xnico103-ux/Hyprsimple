# Architecture de Hyprsimple

Principe directeur : **aucun composant n'est indispensable aux autres**. Chaque brique est un
programme (ou un service systemd) indépendant ; si l'une s'arrête, les autres continuent. Le tout
est 100 % Wayland, sans démon de notification (`hyprsimple-notify` est lancé par D-Bus à la demande puis se ferme) ni autre processus de fond que les widgets.

## Les crates

| Crate (dossier) | Binaire | Rôle |
|---|---|---|
| `protocols` | — | API commune : messages JSON, structs de configuration (`config.rs`, et `theme_cfg.rs` pour `theme.toml`), thèmes (`themes.rs`), palette et couleurs, écriture atomique (`fs.rs`), boucle commune des widgets (`widget.rs`), lancement de processus avec délai (`proc.rs`). Aucune logique d'interface. |
| `core` | `hyprsimple-core` | Cœur : lit les `.toml`, génère le Lua de Hyprland, la config/CSS d'Ironbar, Hyprlock, Hypridle, Fuzzel ; applique, sauvegarde, annule ; écoute les événements Hyprland. |
| `wallpaper` | `hyprsimple-wallpaper` | Fond d'écran (layer-shell + EGL) : image, WebP animé, shader, vidéo. |
| `settings` | `hyprset` | Fenêtre de réglages (Slint). Ne tourne que lorsqu'on l'ouvre ; parle au cœur par socket. |
| `widgets/{clock,sysinfo,battery,volume}` | `hyprsimple-widget-*` | Widgets de barre : envoient du texte au cœur (`protocols/WIDGETS.md`). |
| `widgets/panel` | `hyprsimple-panel` | Panneau rapide et menu de session. Un fichier par sujet : `audio`, `brightness`/`ddc`, `devices`, `session` (testables), `state`, `handlers`, `live`, `skin` (interface) ; formes propres aux thèmes dans `ui/looks.slint`. |
| `widgets/monitor` | `hyprsimple-monitor` | Moniteur système (CPU, mémoire, GPU, stockage). |
| `shot`, `capture` | `hyprsimple-shot`, `-capture` | Capture d'écran. |
| `askpass` | `hyprsimple-askpass` | Fenêtre de mot de passe administrateur (`SUDO_ASKPASS`). |

## Fichiers

- Réglages de l'utilisateur : `~/.config/hyprsimple/{core,wallpaper,theme,hyprland,bar}.toml`.
  `core.toml` reste à la racine ; les quatre autres vivent dans `profiles/<nom>/` si un profil est actif.
- Thèmes : `~/.config/hyprsimple/themes/*.toml` (copiés une seule fois depuis `themes/` du dépôt).
- Fichiers **générés**, jamais édités à la main : `generated/{ironbar.toml,ironbar.css,hyprlock.conf,
  hypridle.conf,fuzzel.ini}` et `hypr/hyprsimple/generated.lua` (inclus par `hyprland.lua`).
- Tous les chemins sont décidés dans `core/src/paths.rs` : ne pas les reconstruire ailleurs.

## Sockets

Sous `$XDG_RUNTIME_DIR/hyprsimple/`, un message JSON par ligne (`MAX_LINE` = 64 Ko) :
- `core.sock` : widgets (`Hello`/`Update`/`Bye`) et requêtes de contrôle (`Reload`, `Apply`, `Status`…).
  Un thread par connexion, nombre de connexions borné (`core/src/server.rs`).
- `wallpaper.sock` : le cœur commande le fond d'écran (`WallpaperCmd`).

## Appliquer un réglage (chemin le plus important)

`Engine::apply` (`core/src/engine.rs`) pour un composant (`wallpaper`, `theme`, `hyprland`, `bar`, `core`) :

1. validation du TOML (`Component::parse` = désérialisation + `migrate` + `validate`) ;
2. sauvegarde de l'ancien fichier (`store.rs`, écriture atomique) ;
3. écriture, puis régénération des fichiers générés ;
4. activation (`Engine::activate`) : rechargement Hyprland (`hyprctl reload`), relance de la barre,
   couleur claire/sombre des applications (gsettings), rechargement du fond d'écran… selon le composant ;
5. si l'activation échoue : restauration de tous les fichiers et nouveau rechargement.

Un verrou global (`APPLY_LOCK`) sérialise les applications. Un composant cassé au chargement retombe
sur ses valeurs par défaut avec un avertissement, sans empêcher les autres de démarrer.

## Services systemd (`systemd/`)

`hyprsimple.target` regroupe `hyprsimple-{core,wallpaper,ironbar,idle}.service`. Chaque unité a une
`ExecCondition` qui l'ignore hors Hyprland. Points d'attention :

- **La barre est redémarrée à chaque changement de thème.** Tout processus lancé depuis la barre
  reste dans le groupe de contrôle de `hyprsimple-ironbar.service` et serait tué avec elle :
  le panneau lance donc les applications via `systemd-run --user --scope` (`widgets/panel/src/lib.rs`, `launch`).
- Les redémarrages comptent pour `StartLimitBurst` : `restart_unit` fait un `reset-failed` avant.
- La barre génère elle-même sa config au démarrage (`hyprsimple-core generate`) : elle ne dépend pas du cœur.

## Hyprland

Hyprland ≥ 0.55 : configuration en **Lua** (`hyprland.lua` + `generated.lua`), dispatchers Lua
(`hl.dsp.*`). Ce qu'on sait de ses particularités est dans `integrations/HYPRLAND.md`.

**Fréquence des écrans** (`core/src/modes.rs`) : Hyprland ne connaît pas « max ». `core` choisit le
meilleur mode (comme KWin) et l'envoie par `hyprctl eval` ; `generated.lua` le répète en fin de
fichier (`pinned_lua`), sinon chaque rechargement repasserait l'écran en `preferred` avant que
`core` ne remette le maximum (deux changements de mode, donc deux coupures d'image).

## Thèmes

Un thème = un fichier `theme.toml` (`protocols/src/theme_cfg.rs::ThemeCfg`) qui habille fenêtres, barre
(CSS généré par `core/src/ironbar.rs`), widgets, Hyprlock et la fenêtre de réglages. L'aperçu de la page
Thème (`settings/ui/pages/theme_preview.slint`, composant `ThemePreview`) **doit rester aligné sur ce CSS**
(rayons, tailles de carreaux, marges) et suivre la vraie configuration de la barre (zones gauche/centre/droite de `bar.toml`) : modifier l'un oblige à vérifier l'autre. `tests/preview-shot.sh <thème> <png>` capture cette page sous sway headless.
**CSS d'Ironbar.** Ironbar ≥ 0.18 est en **GTK 4** (4.20+) : son CSS est un sous-ensemble du CSS du web
(`gap`, `backdrop-filter`, `width` n'existent pas ; `text-transform`, dégradés, `box-shadow` multiples,
`transition`, `filter`, `:not()` oui). Les sélecteurs viennent de la doc, pas de l'habitude :
`popover.background > contents` (popups et menus du tray, ce sont des `GtkPopover`), `calendar > grid >
label.today`, `tooltip.background`, `.tray .item`, `.workspaces .item.{focused,inactive,urgent}`
(`core/src/ironbar.rs::surfaces` les habille tous). Deux pièges mesurés avec un vrai GTK 4 : `#bar .label`
(id + classe) l'emporte sur `#hs-<nom>` seul, d'où `#bar #hs-<nom>` pour `widget_colors` ; et une
surcharge dans `extra_css` doit avoir une spécificité au moins égale à la règle générée
(`popover.background > contents`, pas `popover > contents`).
**Vérifier un thème** : `tests/gtk-css/run.sh check` fait analyser le CSS généré de chaque thème par la
libgtk-4 (une propriété inconnue est sinon ignorée en silence par la barre) ; `tests/gtk-css/run.sh shot
<thème>` en capture une maquette (barre + popup calendrier) sous sway headless.

Ajouter un thème : déposer le `.toml` dans `themes/`. Les tests (aller-retour dans hyprset, lisibilité
du verrouillage) couvrent tous les fichiers du dossier.

Ajouter une forme de panneau : variante de `PanelStyle`, numéro dans `widgets/panel/src/skin.rs`,
dessin dans `widgets/panel/ui/looks.slint`, nom dans `PANEL_STYLES` (`settings/src/model.rs`) et son
libellé (`settings/src/labels.rs`).

## Tests

    cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
    cargo build --release --workspace && tests/e2e.sh     # sway headless + grim requis

La CI (`.github/workflows/ci.yml`) exécute exactement ces commandes. Rien de tout cela ne remplace
un essai sur un vrai Hyprland : voir « État du projet » du README.
