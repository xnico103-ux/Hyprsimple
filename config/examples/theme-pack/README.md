# Pack de thème

Contenu reconnu (tout le reste est ignoré) :

- `theme.toml` (obligatoire) : couleurs, formes, `widget_style`, `widget_labels`, `[widget_colors]`, verrouillage.
- `bar.css` : CSS Ironbar ajouté après le CSS généré (16 Ko, sans `@import` ni `url()`).
- `wallpaper.png|jpg|webp|gif|mp4|webm|glsl|frag` : fond d'écran appliqué avec le thème (64 Mo).
- `fonts/*.ttf|otf|ttc` : polices installées pour ce thème (8 au plus, 10 Mo chacune), retirées avec lui.

Importer : `hyprsimple-core theme import <dossier|theme.toml|archive.tar.gz>`. Le pack n'est jamais
appliqué d'office ; liens symboliques et chemins dangereux sont refusés.
