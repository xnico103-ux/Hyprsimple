# Hyprsimple

Bureau Wayland minimal basé sur Hyprland, écrit en Rust. Aucun composant n'est indispensable
aux autres : le cœur, le fond d'écran, la barre, l'interface et chaque widget sont des
processus indépendants (services systemd utilisateur).

```
core/        gestionnaire central : config, sauvegarde, rollback, génération Lua/Ironbar/Hyprlock, widgets
wallpaper/   fond d'écran : layer-shell + EGL/GLES (image, WebP animé, shader GLSL, vidéo GStreamer)
settings/    interface de personnalisation Slint (ne tourne que lorsqu'elle est ouverte)
widgets/     widgets (un binaire par widget) ; clock (heure), sysinfo (CPU et RAM, ou `cpu` / `ram` séparés), battery (batterie), volume (audio)
protocols/   API commune (JSON par ligne sur sockets Unix) + schéma de config TOML
integrations/ notes sur Hyprland ; config/ exemples ; systemd/ unités ; tests/ bout en bout
```

## Installation complète (Hyprland + Hyprlock + Hypridle + Ironbar + Hyprsimple)

    git clone https://github.com/xnico103-ux/Hyprsimple ~/Hyprsimple && cd ~/Hyprsimple
    ./install-all.sh 

## Mise à jour

    cd ~/Hyprsimple && git pull && ./install-all.sh --yes
    hyprsimple-core generate    # réécrit les configs générées (raccourcis, lanceur, thème)

Tes réglages (`~/.config/hyprsimple/`) et ta config Hyprland ne sont jamais écrasés. Pour ne mettre à jour
que Hyprsimple sans toucher aux paquets système : `git pull && ./install.sh --from-source`.
`hyprsimple-core reload` recharge la config ; reconnecte-toi pour relancer les services mis à jour.

Le script détecte la distribution (Arch/CachyOS, Fedora, Debian/Ubuntu), installe les paquets
(sudo), compile Ironbar s'il n'a pas de paquet, met à jour le dépôt, compile Hyprsimple, copie la
config Hyprland d'exemple si tu n'en as pas (jamais d'écrasement) et active `hyprsimple.target`.
Sur Ubuntu/Debian stable, Hyprland >= 0.55 et Ironbar (GTK 4.20+) ne sont en général pas disponibles :
le script le dit et installe quand même Hyprsimple.

L'installeur demande le mot de passe sudo UNE seule fois au début et le garde valide jusqu'à la fin (un petit processus le renouvelle, arrêté avec le script) ; le trousseau et Plymouth sont traités avant la compilation. Les paquets de la distribution sont toujours préférés (Ironbar inclus : compilé seulement si aucun paquet n'existe). Hyprsimple lui-même est installé depuis des binaires précompilés (publiés par la CI, version `rolling`) quand ils correspondent exactement au commit récupéré ; sinon, ou avec `--build`, il est compilé sur place. Options utiles : `--plymouth` installe en plus un écran de démarrage minimal (thème `plymouth/hyprsimple`).
Le script n'active **pas** Plymouth au démarrage : il affiche les étapes manuelles (hook mkinitcpio, `quiet splash`,
reconstruction de l'initramfs). Le clavier est en AZERTY (`fr`) par défaut ; change-le dans les réglages ou avec
`keyboard_layout` dans `hyprland.toml`. `foot` (terminal) et `fuzzel` (lanceur) sont installés par défaut.

**Trousseau de mots de passe** : installé par défaut (`--no-keyring` pour l'éviter), toujours avec les paquets de la distribution : gnome-keyring + libsecret, sauf si un fournisseur du service `org.freedesktop.secrets` (KWallet…) est déjà là : jamais deux. Il est lancé par D-Bus à la demande, sans démon permanent, et sert à Discord, aux lanceurs Minecraft, à Git… Réglages > Démarrage > « Utiliser le trousseau » le désactive sans rien désinstaller : un fichier de service D-Bus utilisateur (`~/.local/share/dbus-1/services/org.freedesktop.secrets.service`, marqué Hyprsimple) remplace celui du système ; il s'applique à la prochaine connexion et la bascule inverse le supprime. L'installeur respecte ce choix. Déverrouillage automatique à la connexion : `./install-keyring-unlock.sh` (aperçu : `--dry-run`, retrait : `--undo`) détecte ton gestionnaire de connexion (SDDM, greetd, LightDM, ly, TTY ; GDM le fait déjà), sauvegarde son fichier de `/etc/pam.d` (`.hyprsimple.bak`) et y ajoute deux lignes `pam_gnome_keyring.so` « optional » (la connexion marche même si le trousseau échoue). L'installeur te pose la question dès le début ; il ne l'applique jamais avec `--yes` (seulement sur ta réponse ou avec `--keyring-unlock`). Le trousseau doit avoir le même mot de passe que le compte ; impossible en connexion automatique sans mot de passe. Non testé sur du vrai matériel : en particulier, que ton D-Bus lise bien le dossier utilisateur avant celui du système.

**Notifications** : `hyprsimple-notify` affiche les notifications des applications avec le bandeau intégré à Hyprland. Ce n'est pas un démon : D-Bus le lance quand une notification arrive et il se ferme après 30 s sans activité. Sans service de notifications, certaines applications (Electron : Discord, Element…) peuvent se figer. Texte seul, sans historique ni clic. Il n'est pas activé si un autre serveur (mako, dunst, swaync…) est installé. Pour le désactiver : supprimer `~/.local/share/dbus-1/services/org.freedesktop.Notifications.service` (réinstallé à la mise à jour suivante).

**Bouton « réduire »** : Hyprland ignore les demandes de réduction. Un bouton « − » dessiné par une application ne fait donc rien, et certaines applications s'en trouvent bloquées. Activer « barre de titre du système » dans l'application le fait disparaître quand elle propose ce réglage.

**Captures d'écran** : Hyprshot (entrée « Hyprshot » du lanceur : popup flottant avec un gros bouton « Plein écran », `hyprshot-menu`) et `hyprshot` (équivalent de Spectacle, en Rust, sans service). Impr. écran choisit une zone à la souris (Échap ou clic droit pour annuler), Maj + Impr. écran capture l'écran actif, Super + Impr. écran la fenêtre active. L'image PNG va dans le même dossier que Spectacle (clé `defaultSaveLocation` de `~/.config/spectaclerc`, sinon `Screenshots` dans le dossier Images, le défaut de Spectacle depuis la 24.02), est copiée dans le presse-papiers si `wl-copy` est installé et annoncée par `notify-send` s'il est là. Options : `--delay <s>`, `--dir <dossier>`, `--no-copy`. Utilise `wlr-screencopy` : à vérifier sur ta machine.

**Droits administrateur (popup)** : les actions qui demandent les droits root (Plymouth dans les réglages) ouvrent `hyprsimple-askpass`, une fenêtre flottante au thème Hyprsimple, même technique que Hyprshot : le programme est appelé par `sudo -A` (variable `SUDO_ASKPASS`) et lui rend le mot de passe sur sa sortie standard ; il n'est ni écrit ni journalisé. Sans sudo, repli sur `pkexec` (qui a besoin d'un agent d'authentification, que Hyprsimple ne lance pas). Les scripts exécutés en root sont des textes fixes dans le code, jamais un fichier modifiable par l'utilisateur.

**Plymouth** : réglages > Démarrage > « Plymouth : état » lit l'état réel (installé, thème par défaut, hook dans mkinitcpio, « splash » dans la ligne de commande du noyau) et « Activer Plymouth » ajoute le hook (juste après `systemd`, ou après `udev` sans systemd). Le nom du hook n'est pas deviné d'après une doc : il vient de ce que le système fournit dans `/usr/lib/initcpio/install` (`plymouth` en priorité ; sur CachyOS à jour `sd-plymouth` n'existe plus et ferait échouer la construction). Un hook introuvable dans `HOOKS` est remplacé sur place par celui qui existe après copie de sauvegarde `mkinitcpio.conf.hyprsimple.bak`, choisit le thème et reconstruit l'initramfs (`plymouth-set-default-theme -R`, ou `limine-mkinitcpio` quand `limine-mkinitcpio-hook` est installé, comme le documente CachyOS). Si la reconstruction échoue, `mkinitcpio.conf` est remis comme avant et l'erreur réelle (pas seulement la dernière ligne) est affichée. Disque chiffré ou ZFS : refus, à faire à la main (wiki Arch). Les paramètres du noyau « quiet splash » restent à ajouter toi-même (chaque chargeur est différent ; le texte indique où). La carte signale aussi : hook mal placé ou introuvable sur le système (« Activer Plymouth » le remplace sur place, avec sauvegarde), `HOOKS` redéfini dans `/etc/mkinitcpio.conf.d/` (alors rien n'est modifié automatiquement), mkinitcpio ET dracut installés (je ne devine pas lequel sert), pilote graphique absent de l'initramfs quand le hook `kms` n'est pas là. Non testé sur du vrai matériel ni sur une vraie reconstruction d'initramfs.

**Gestionnaire de connexion** : réglages > Démarrage > « Gestionnaire de connexion » (lecture seule) montre celui qui démarre (`display-manager.service`, variantes `ly@…` et `-plymouth` comprises), les autres installés mais inactifs, une connexion automatique SDDM qui saute le choix de session, et un déverrouillage du trousseau branché sur un autre gestionnaire. La liste des sessions suit les dossiers du gestionnaire actif (Wayland uniquement, `SessionDir` de SDDM, `TryExec` vérifié). Aucun gestionnaire n'est modifié.

**Touches multimédia** : volume (+/−, muet), micro coupé et luminosité du clavier sont liés par défaut (`XF86AudioRaiseVolume`…, `XF86MonBrightnessUp/Down`) : PipeWire (`wpctl`) d'abord, PulseAudio (`pactl`) en repli, `brightnessctl` pour l'écran. Elles marchent écran verrouillé et se répètent en maintenant volume et luminosité. Un ancien fichier de config les reçoit à la prochaine génération, sans écraser une touche que tu as déjà liée ; elles se modifient dans la page Raccourcis. Lecture, pause, suivant et précédent passent par `playerctl`. Non testé sur du vrai clavier.

**Fenêtres au clavier** : Super + flèches change de fenêtre, Super + Maj + flèches la déplace. Super + S montre ou cache le « tiroir » (un espace par-dessus le bureau, pour garder Discord ou un terminal sous la main), Super + Maj + S y range la fenêtre active. Super + molette change de bureau. Sur un touchpad : trois doigts à l'horizontale changent de bureau, à la verticale ouvrent le tiroir. Ces raccourcis sont ajoutés une seule fois à une ancienne config, sans écraser les tiens.

**Aide-mémoire** : Super + F1 affiche tous tes raccourcis en clair (Échap pour fermer).

**Jeux et écran** : page « Fenêtres » d’hyprset, VRR / FreeSync (en plein écran par défaut) et affichage direct des jeux (désactivé par défaut). Dispositions : `dwindle`, `master`, `scrolling`, `monocle` (une fenêtre à la fois : Super + ← / → passe à la précédente ou à la suivante).

**Panneau rapide et session** : Super + A (`hyprsimple-panel`) ouvre des tuiles Wi-Fi (« · Ethernet » s'ajoute au texte quand le câble est connecté ; sur un PC sans Wi-Fi, une tuile Ethernet la remplace, avec connecter / déconnecter via NetworkManager) / Bluetooth / mode avion / son coupé, les curseurs de volume et de luminosité, et les actions de session (verrouiller, veille, quitter, redémarrer, éteindre ; les trois dernières demandent une seconde pression). Super + L verrouille directement ; `hyprsimple-panel lock|suspend|logout|reboot|poweroff` exécute l'action sans fenêtre. La forme suit le thème (et se choisit dans hyprset, « Panneau rapide ») : `metro` en stations, `clavier` en touches, `cassette` en étiquettes avec VU-mètres, `vitrail` en verres de couleur, `cockpit` en instruments à coins ; pour les autres, tuiles pleines et arrondies avec style de widgets « pastille » (Android), contours fins, points et chasse fixe avec « contour » (Nothing), sobre sinon. Rien ne tourne en fond. Sur un PC fixe (sans rétroéclairage), le curseur de luminosité règle l'écran externe en DDC/CI avec `ddcutil` (installé par `install-all.sh` ; DDC/CI doit être activé dans le menu de l'écran, et un redémarrage peut être nécessaire après l'installation pour les droits d'accès). Les outils absents (`nmcli`, `rfkill`, `pactl`, `brightnessctl`) font simplement disparaître la tuile ou le curseur. Le panneau s'ouvre sous la barre, du côté de son bouton « ≡ » ; le volume et la luminosité suivent les changements faits ailleurs (touches multimédia) pendant qu'il est ouvert (événements audio, lecture de sysfs : aucun processus permanent). Il contient aussi les raccourcis Réglages et Moniteur.

**Modules de la barre** : page « Barre » des réglages, section « Ajouter un module ». Un widget placé dans la barre est démarré par le cœur, et arrêté quand on le retire.

**Lanceur** : `fuzzel` suit le thème (couleurs, police, arrondi, bordure : `generated/fuzzel.ini`). La liste est construite par `hyprsimple-core launcher` : uniquement les applications ayant un fichier `.desktop` (XDG, KDE, Flatpak, Snap), sans doublon, sans les exécutables du PATH ni les processus. `~/.local/bin` est ajouté au PATH de la session Hyprland.

**Hyprset** (ex-« Réglages ») : la commande est `hyprset` ; `install.sh` supprime l'ancien `hyprsimple-settings`. **Bureaux virtuels** : page « Bureaux virtuels » (nombre de bureaux toujours présents, noms `1=Web, 2=Code`). **Barre** : carte « Dans la barre » (ordre ◀ ▶ dans chaque zone, ✕ pour retirer, horloge comprise). **Widgets** : seuls ceux placés dans la barre sont lancés (`widget:cpu`, `widget:ram`, `widget:clock`…) ; l'ancien réglage `widgets` de `core.toml` est ignoré. **Transparence** : l'opacité du thème s'applique à toutes les fenêtres, y compris la fenêtre active ; le flou ne se voit que si l'opacité est inférieure à 100 %.

**Thème des applications** : page « Applications » des réglages, carte « Thème des applications » : `auto` (suit la couleur de fond du thème), `dark` ou `light` (`app_scheme` dans `hyprland.toml`). Annoncé via gsettings/portail aux applications GTK, libadwaita, Electron (Discord…), Flutter et Qt ; remis comme avant en fin de session.

**Fond d'écran** : le fichier choisi (image, vidéo, shader) est copié dans `~/.local/share/hyprsimple/wallpapers/` et lu depuis cette copie : l'original peut être déplacé ou supprimé. Seuls le fond actuel et le précédent (retour en arrière) sont gardés, les autres copies sont supprimées.

**Fréquence des écrans** : par défaut (aucune ligne pour l'écran, ou mode `max`), `hyprsimple-core` relève les modes réels de chaque écran au démarrage, à chaque branchement et à chaque rechargement, puis applique le mode choisi comme le fait KWin (KDE) : résolution du mode préféré de l'écran, fréquence la plus haute à cette résolution (50 Hz minimum), via `hyprctl eval 'hl.monitor(...)'`. Diagnostic : `hyprsimple-core modes` (ce que `core` voit et ferait), `hyprsimple-core modes --apply` (l'applique). Aucun processus en plus. Un réglage explicite (`preferred`, `1920x1080@60`, écran éteint) n'est jamais touché ; un mode refusé par l'écran n'est pas réessayé en boucle (journal : « fréquence maximale … »).

**Alimentation** : page « Alimentation » des réglages (veille et capot). Délais de verrouillage, d'extinction des écrans et de mise en veille (hypridle, service `hyprsimple-idle`, config `generated/hypridle.conf`), et action à la fermeture du capot : `suspend`, `screen-off` (PC allumé, écran du portable éteint), `lock` ou `nothing`. Avec un écran externe branché, la veille peut être remplacée par l'extinction de l'écran du portable. Dès que le réglage diffère de la veille d'origine, Hyprsimple retient la gestion du capot de logind (`systemd-inhibit`, relâché si le cœur s'arrête) ; l'état du capot est lu dans `/proc/acpi/button/lid`, donc rien sur un PC de bureau.

**Fin de session** : quand Hyprland quitte, le cœur arrête tous les services Hyprsimple (barre, fond d'écran, veille), retire du gestionnaire systemd les variables d'Hyprland et arrête le portail Hyprland : la session suivante (KDE…) repart propre. `hyprsimple-core session-end` fait la même chose à la main ; `hyprsimple-core memory` affiche la mémoire de chaque processus du bureau.

**Moniteur système** : page « Moniteur » des réglages, ou fenêtre seule avec Super + Échap (`hyprsimple-monitor`) ouvre CPU, mémoire, GPU (AMD via sysfs, NVIDIA via `nvidia-smi`, Intel via le compteur PMU i915 et la fréquence) et stockage, avec le thème actif.

**Fenêtres flottantes** : Super + clic gauche déplace, Super + clic droit redimensionne, et le bord d'une fenêtre
flottante se saisit pour la redimensionner. Pour une barre de titre (fermer, agrandir/restaurer, double-clic),
lance `./install-titlebars.sh` depuis une session Hyprland : il installe le plugin facultatif hyprbars via `hyprpm`.
Sans lui, tout le reste fonctionne.

## Installer Hyprsimple seul (depuis les sources)

    sudo apt install pkg-config libwayland-dev libegl-dev libgles-dev libfontconfig1-dev \
        libxkbcommon-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
    ./install.sh --from-source

Puis suivre les deux étapes affichées (ligne `require` dans `hyprland.lua`, activation de
`hyprsimple.target`). La barre nécessite [Ironbar](https://github.com/JakeStanger/ironbar) installé séparément.

## Utilisation

    hyprset                                   # interface graphique
    hyprsimple-core status                    # état
    hyprsimple-core apply theme theme.toml    # valide → sauvegarde → applique → rollback si échec
    hyprsimple-core rollback theme
    hyprsimple-core reload                    # régénère tout ; si Hyprland refuse, les anciens fichiers générés sont tous remis
    hyprsimple-core profile jeu               # changer de profil (« - » = racine)
    hyprsimple-core wallpaper pause|resume [écran]   # pour Hypridle ; écran = un seul moniteur (plein écran : automatique)
    hyprsimple-core theme list | <nom>       # thèmes installés (appliquer = un nom)
    hyprsimple-core theme remove <nom>       # supprimer un thème (il ne revient pas)
    hyprsimple-core theme save <nom>         # garder le thème actif sous un nom
    hyprsimple-core theme from-color '#3584e4' [dark|light]   # palette type Material You

Configuration : `~/.config/hyprsimple/{core,wallpaper,theme,hyprland,bar}.toml`

### Thèmes

Un thème est un seul fichier `theme.toml` qui habille tout : fenêtres Hyprland, barre Ironbar, widgets,
écran de verrouillage Hyprlock et la fenêtre de réglages. Trente sont fournis, aucun n'est choisi d'office
(le défaut reste `nuit`) : `nuit`, `clair`, `braise`, `foret`, `minimal`, `nothing`, `nothing-clair`,
`industriel`, `naturel`, `android`, `android-clair`, `neon`, `papier`, `ocean`, `brutaliste`, `phosphore`, `hanko`, `verre`, `cyanotype` (bleu de Prusse et quadrillage de calque), `risographie` (rose et bleu en surimpression, ombres décalées), `deco` (noir et or, filets doubles), `jrpg` (menu bleu dégradé à cadre blanc), `ardoise` (craie sur ardoise), `etiqueteuse` (widgets en bandes d’étiquette), `metro` (plan de ligne, widgets en stations), `clavier` (touches en relief), `cassette` (bandes 70s, VU-mètres), `vitrail` (verres de couleur sertis) `cockpit` (affichage tête haute à jauges) et `cyberpunk` (ville-néon sous la pluie : coins coupés, cyan et magenta).
`accent2` (bordure en dégradé) et `glow` (halo autour de la fenêtre active) sont facultatifs.
Chacun est copié une seule fois dans `~/.config/hyprsimple/themes/` (les thèmes ajoutés par une mise à jour arrivent au démarrage suivant ; un thème supprimé ne revient pas) : on les supprime comme ses propres thèmes
(page Thème de l'interface, ou `theme remove`). Polices recommandées, facultatives (repli automatique) :
Space Grotesk, Space Mono, IBM Plex Mono, Roboto, JetBrains Mono, Archivo Black, Noto Serif, Inter.
(exemples dans `config/examples/`). Avec un profil actif, tout sauf `core.toml` vit dans
`profiles/<nom>/`. Les sauvegardes sont dans `.backups/` à côté de chaque fichier.

### Thèmes personnalisés (packs)

Un thème peut être un dossier : `theme.toml` + `bar.css` (CSS Ironbar ajouté en dernier) + `wallpaper.*`
(fond d'écran appliqué avec le thème) + `fonts/` (polices installées pour lui). Exemple : `config/examples/theme-pack/`.

    hyprsimple-core theme import <dossier|theme.toml|archive.tar.gz>   # jamais appliqué d'office
    hyprsimple-core theme <nom>                                        # l'applique (fond compris)
    hyprsimple-core theme remove <nom>                                 # retire dossier et polices

Côté widgets, `theme.toml` accepte `widget_labels = "plain|glyph|tag"` (symbole ou crochets autour du texte,
alerte `!` visible) et `[widget_colors]` (couleur par widget). Import refusé : `@import`/`url()` dans le CSS,
liens symboliques, chemins `..` dans une archive, thème déjà installé ; seuls les fichiers listés sont copiés.

## Développer

    cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
    cargo build --release --workspace && tests/e2e.sh   # sway headless + grim requis

Voir `docs/ARCHITECTURE.md` (crates, fichiers, sockets, chemin d'un réglage appliqué), `integrations/HYPRLAND.md` (ce qu'on sait d'Hyprland) et `protocols/WIDGETS.md` (écrire un widget).

## État du projet

| Étape | État |
|---|---|
| Base Hyprland (Lua généré, systemd, Hypridle/Hyprlock) | fait, **non testé sur un vrai Hyprland** |
| Fond d'écran : image, WebP animé, shader, MP4 (logiciel) | fait, testé sous sway headless |
| Fond d'écran : décodage VA-API + import DMA-BUF zéro-copie (repli logiciel auto) | **implémenté, testé seulement en repli logiciel** (pas de GPU ici : à valider sur du vrai matériel) |
| Fond d'écran : vidéo remise directement au compositeur, sans OpenGL (`direct_video`, repli automatique) | **implémenté** ; testé en décodage logiciel sous sway, en DMA-BUF, le YUV demande `color-representation` (absent d'Hyprland 0.57 : OpenGL reprend la main) |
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

## Curseur de la souris

Page « Hyprland » des réglages : liste des thèmes de curseur installés (`~/.local/share/icons`,
`~/.icons`, `/usr/share/icons`) avec aperçu, et taille. Le choix est appliqué tout de suite à
Hyprland (`hyprctl setcursor`), à Xwayland, à l'environnement systemd/D-Bus (`XCURSOR_*`) et à GTK
(gsettings), et rejoué à chaque connexion. « Thème du système » ne change rien.

## GPU Intel

Le moniteur lit la charge du moteur de rendu par le compteur PMU i915 (la source de KDE), qui
demande le droit perf : `sudo setcap cap_perfmon=+ep $(which hyprsimple-monitor)` ou
`sysctl kernel.perf_event_paranoid=0`. Sans lui, seule la fréquence du GPU est affichée.

## Direction artistique

Un seul langage visuel pour les réglages, le moniteur et la barre :

- **Le trait** : un petit repère vertical d'accent marque la page active, les titres de cartes, les alertes et l'espace de travail actif.
- **Relief par teintes** : fond, surface et surface relevée (pas d'ombres) ; filets à 10 % d'opacité.
- **Typographie** : police du thème pour le texte, chasse fixe du thème pour les chiffres, index et libellés de rubrique.
- **Jauges** : piste fine à graduations 25/50/75 %, couleur d'accent, puis d'alerte (75 %) et de danger (90 %) tirées du thème.
- Tout vient du thème actif (couleurs, polices, arrondi) : clair, sombre, angles droits ou arrondis.
