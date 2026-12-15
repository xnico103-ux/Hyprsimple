# Pack de thème

Contenu reconnu (tout le reste est ignoré) :

- `theme.toml` (obligatoire) : couleurs, formes, `widget_style`, `widget_labels`, `[widget_colors]`, verrouillage.
- `bar.css` : CSS Ironbar ajouté après le CSS généré (16 Ko, sans `@import` ni `url()`).
- `wallpaper.png|jpg|webp|gif|mp4|webm|glsl|frag` : fond d'écran appliqué avec le thème (64 Mo).
- `fonts/*.ttf|otf|ttc` : polices installées pour ce thème (8 au plus, 10 Mo chacune), retirées avec lui.

Importer : `hyprsimple-core theme import <dossier|theme.toml|archive.tar.gz>`. Le pack n'est jamais
appliqué d'office ; liens symboliques et chemins dangereux sont refusés.

## Écrire `bar.css` (GTK 4)

Ironbar utilise GTK 4 : pas de `gap`, `backdrop-filter` ni `width` ; dégradés, `box-shadow` (plusieurs,
`inset`), `text-transform`, `letter-spacing`, `transition` et `:not()` fonctionnent. Éléments utiles :
`#bar`, `#bar .label`, `#bar #hs-<widget>` (un widget précis), `.workspaces .item[.focused|.inactive|.urgent]`,
`.tray .item`, `popover.background > contents` (popups et menus), `calendar > grid > label.today`,
`tooltip.background`. Ta règle doit avoir une spécificité au moins égale à celle du CSS généré, sinon
elle perd (`#bar #hs-clock`, pas `#hs-clock`). Contrôle : `tests/gtk-css/run.sh check` dans le dépôt.
