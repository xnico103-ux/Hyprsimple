# Écrire un widget Hyprsimple

Un widget est un programme quelconque (Rust conseillé) qui parle au cœur par un socket Unix.
Il peut planter, être ajouté ou supprimé sans toucher au cœur ni aux autres widgets.

- Socket : `$XDG_RUNTIME_DIR/hyprsimple/core.sock`
- Format : un objet JSON par ligne (UTF-8), 64 Ko maximum par ligne.
- Version de l'API : `protocols::API_VERSION` (1).

## Messages (widget → cœur)

    {"type":"hello","widget":"clock","api":1}
    {"type":"update","widget":"clock","text":"12:34","class":"urgent"}
    {"type":"bye","widget":"clock"}

- `widget` : `a-z`, `0-9`, `-`, `_`, 48 caractères max. `hello` d'abord ; un widget ne peut
  modifier que les noms qu'il a déclarés sur sa connexion ; 64 widgets max.
- Fermer la connexion retire le widget. Le cœur n'a pas besoin d'être lancé avant :
  réessayez la connexion (voir `widgets/clock`).
- **Événementiel** : n'envoyez `update` que quand le contenu change ; dormez sinon.

## Afficher dans la barre

Ajouter `widget:<nom>` dans `bar.toml` (`left`/`center`/`right`). Le cœur génère un label Ironbar
alimenté par `hyprsimple-core watch <nom>`, qui imprime une ligne à chaque mise à jour.

## Lancement

Ajouter le nom à `widgets = [...]` dans `core.toml` : le cœur lance `hyprsimple-widget-<nom>`
(à côté de son binaire ou dans le `PATH`) et le relance avec un délai croissant s'il plante.
Un widget peut aussi être lancé par n'importe quoi d'autre (unité systemd, terminal).
