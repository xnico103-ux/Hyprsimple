//! Schéma de configuration TOML, partagé par le cœur, l'interface et le fond d'écran.
//!
//! Un fichier par composant dans `~/.config/hyprsimple/` :
//! `core.toml`, `wallpaper.toml`, `theme.toml`, `hyprland.toml`, `bar.toml`.
//! Chaque fichier est chargé et validé indépendamment : un fichier cassé ne
//! touche jamais les autres composants.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Tout fichier de configuration sait se valider et se (dé)sérialiser.
pub trait Component: Sized + Default + Serialize + for<'de> Deserialize<'de> {
    /// Nom du fichier sans extension (`wallpaper` → `wallpaper.toml`).
    const FILE: &'static str;
    fn validate(&self) -> Result<(), String>;
    /// Ajoute les réglages apparus depuis l'écriture du fichier (par défaut : rien).
    fn migrate(&mut self) {}

    fn parse(text: &str) -> Result<Self, String> {
        let mut v: Self = toml::from_str(text).map_err(|e| format!("{}.toml: {e}", Self::FILE))?;
        v.migrate();
        v.validate()
            .map_err(|e| format!("{}.toml: {e}", Self::FILE))?;
        Ok(v)
    }
    fn render(&self) -> Result<String, String> {
        toml::to_string_pretty(self).map_err(|e| e.to_string())
    }
    /// Fichier absent → valeurs par défaut. Fichier invalide → erreur.
    fn load_from(dir: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(dir.join(format!("{}.toml", Self::FILE))) {
            Ok(t) => Self::parse(&t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}.toml: {e}", Self::FILE)),
        }
    }
    /// Charge depuis le dossier du profil actif (`core.toml` reste toujours à la racine).
    fn load() -> Result<Self, String> {
        if Self::FILE == CoreCfg::FILE {
            Self::load_from(&config_dir())
        } else {
            Self::load_from(&active_dir())
        }
    }
}

/// `$XDG_CONFIG_HOME/hyprsimple` ou `~/.config/hyprsimple`.
pub fn config_dir() -> PathBuf {
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        if !x.is_empty() {
            return PathBuf::from(x).join("hyprsimple");
        }
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/hyprsimple")
}

/// Dossier des composants du profil actif : la racine, ou `profiles/<nom>/` si le profil
/// de `core.toml` existe. Un profil absent ou un `core.toml` cassé donnent la racine.
pub fn active_dir() -> PathBuf {
    let root = config_dir();
    match CoreCfg::load_from(&root) {
        Ok(c) if !c.profile.is_empty() && root.join("profiles").join(&c.profile).is_dir() => {
            root.join("profiles").join(c.profile)
        }
        _ => root,
    }
}

pub fn is_hex_color(s: &str) -> bool {
    let b = s.as_bytes();
    matches!(b.len(), 7 | 9) && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit)
}

// ───────────────────────── core.toml ─────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CoreCfg {
    /// Profil actif (dossier `profiles/<nom>/`), vide = configuration racine.
    pub profile: String,
    /// Nombre de sauvegardes conservées par fichier.
    pub backups_kept: usize,
    /// Ancien réglage, ignoré : seuls les widgets placés dans la barre sont lancés.
    pub widgets: Vec<String>,
    /// Veille : minutes d'inactivité avant le verrouillage (0 = jamais).
    pub lock_after: u32,
    /// Minutes d'inactivité avant l'extinction des écrans (0 = jamais).
    pub screen_off_after: u32,
    /// Minutes d'inactivité avant la mise en veille du PC (0 = jamais).
    pub suspend_after: u32,
    /// Fermeture du capot : `suspend`, `screen-off` (PC allumé, écran éteint), `lock` ou `nothing`.
    pub lid_action: String,
    /// Avec un écran externe branché, la fermeture du capot ne met jamais le PC en veille :
    /// seul l'écran du portable s'éteint.
    pub lid_keep_awake_external: bool,
}

/// Actions possibles à la fermeture du capot.
pub const LID_ACTIONS: [&str; 4] = ["suspend", "screen-off", "lock", "nothing"];

impl Default for CoreCfg {
    fn default() -> Self {
        Self {
            profile: String::new(),
            backups_kept: 10,
            widgets: vec![],
            lock_after: 5,
            screen_off_after: 6,
            suspend_after: 0,
            lid_action: "suspend".into(),
            lid_keep_awake_external: true,
        }
    }
}
impl Component for CoreCfg {
    const FILE: &'static str = "core";
    fn validate(&self) -> Result<(), String> {
        if !(1..=100).contains(&self.backups_kept) {
            return Err("backups_kept doit être entre 1 et 100".into());
        }
        if !self.profile.is_empty() && !is_name(&self.profile) {
            return Err("profile: nom invalide (a-z, 0-9, - et _)".into());
        }
        for w in &self.widgets {
            if !is_name(w) {
                return Err(format!("widgets: nom invalide « {w} »"));
            }
        }
        for (n, v) in [
            ("lock_after", self.lock_after),
            ("screen_off_after", self.screen_off_after),
            ("suspend_after", self.suspend_after),
        ] {
            if v > 1440 {
                return Err(format!("{n} doit être entre 0 et 1440 minutes"));
            }
        }
        if !LID_ACTIONS.contains(&self.lid_action.as_str()) {
            return Err(format!(
                "lid_action doit être l'un de : {}",
                LID_ACTIONS.join(", ")
            ));
        }
        Ok(())
    }
}

/// Nom sûr utilisable comme nom de fichier ou de binaire.
pub fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

// ───────────────────────── wallpaper.toml ─────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Déduit de l'extension : png/jpg → image, webp → image (animée si besoin),
    /// mp4/webm/mkv → vidéo, glsl/frag → shader.
    #[default]
    Auto,
    Image,
    Video,
    Shader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    #[default]
    Fill,
    Contain,
    Stretch,
}

const MAX_FPS: u32 = 240;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Source {
    pub path: Option<String>,
    pub kind: Kind,
    pub fit: Fit,
    /// Cadence maximale (animations, shaders, vidéos). 0 = pas de plafond : la vidéo garde sa
    /// cadence d'origine. 0..=240.
    pub fps: u32,
}
impl Default for Source {
    fn default() -> Self {
        Self {
            path: None,
            kind: Kind::Auto,
            fit: Fit::Fill,
            fps: 30,
        }
    }
}
impl Source {
    /// Cadence à appliquer : `fps = 0` vaut le maximum accepté.
    pub fn max_fps(&self) -> u32 {
        match self.fps {
            0 => MAX_FPS,
            n => n,
        }
    }
    pub fn resolved_kind(&self) -> Option<Kind> {
        let path = self.path.as_deref()?;
        if self.kind != Kind::Auto {
            return Some(self.kind);
        }
        let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "mp4" | "webm" | "mkv" | "mov" => Kind::Video,
            "glsl" | "frag" => Kind::Shader,
            _ => Kind::Image,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WallpaperCfg {
    #[serde(flatten)]
    pub default: Source,
    /// Remplacements par écran (clé = nom de sortie Wayland, ex. `DP-1`).
    pub outputs: BTreeMap<String, Source>,
    pub pause_on_fullscreen: bool,
    pub pause_when_screen_off: bool,
    /// Décodage matériel (VA-API) quand disponible.
    pub hw_decode: bool,
    /// Vidéo remise directement au compositeur, sans OpenGL.
    pub direct_video: bool,
}
impl Default for WallpaperCfg {
    fn default() -> Self {
        Self {
            default: Source::default(),
            outputs: BTreeMap::new(),
            pause_on_fullscreen: true,
            pause_when_screen_off: true,
            hw_decode: true,
            direct_video: true,
        }
    }
}
impl WallpaperCfg {
    /// Source effective pour un écran.
    pub fn for_output(&self, name: &str) -> &Source {
        self.outputs.get(name).unwrap_or(&self.default)
    }
}
impl Component for WallpaperCfg {
    const FILE: &'static str = "wallpaper";
    fn validate(&self) -> Result<(), String> {
        for (n, s) in std::iter::once(("défaut", &self.default))
            .chain(self.outputs.iter().map(|(k, v)| (k.as_str(), v)))
        {
            if s.fps > MAX_FPS {
                return Err(format!("{n}: fps doit être entre 0 et {MAX_FPS}"));
            }
            if s.path.as_deref().is_some_and(str::is_empty) {
                return Err(format!("{n}: path vide"));
            }
        }
        Ok(())
    }
}

pub use crate::theme_cfg::*;

// ───────────────────────── hyprland.toml ─────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Monitor {
    /// Nom de sortie (`DP-1`) ou vide pour le repli (`""` = tous les autres).
    pub name: String,
    /// `max` (résolution et fréquence les plus hautes de l'écran, réglées par `core`), `preferred`
    /// (le mode que l'écran déclare préféré, souvent 60 Hz) ou `1920x1080@144`.
    #[serde(default = "d_mode")]
    pub mode: String,
    /// `auto` ou `1920x0`.
    #[serde(default = "d_pos")]
    pub position: String,
    #[serde(default = "d_scale")]
    pub scale: f32,
    #[serde(default)]
    pub disabled: bool,
}
fn d_mode() -> String {
    "max".into()
}
fn d_pos() -> String {
    "auto".into()
}
fn d_scale() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bind {
    /// Ex. `SUPER`, `SUPER SHIFT`, ou vide.
    #[serde(default)]
    pub mods: String,
    pub key: String,
    pub action: BindAction,
    /// Commande à lancer (`exec`), numéro d'espace (`workspace`, `move_to_workspace`).
    #[serde(default)]
    pub arg: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindAction {
    Exec,
    Close,
    Fullscreen,
    Float,
    Workspace,
    MoveToWorkspace,
    /// Donne le focus à la fenêtre voisine (`arg` : `left`, `right`, `up`, `down`).
    Focus,
    /// Déplace la fenêtre active dans la disposition (mêmes directions).
    MoveWindow,
    /// Montre ou cache l'espace « tiroir » (`arg` : son nom, `tiroir` par défaut).
    Scratchpad,
    Exit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Animations {
    pub enabled: bool,
    /// Durée de base en dixièmes de seconde (Hyprland), 1..=50.
    pub speed: u32,
}
impl Default for Animations {
    fn default() -> Self {
        Self {
            enabled: true,
            speed: 4,
        }
    }
}

/// Façon dont les fenêtres sont rangées : mosaïque (tuilage) ou flottantes, comme sous Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowMode {
    #[default]
    Tiling,
    Floating,
}
impl WindowMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tiling => "tiling",
            Self::Floating => "floating",
        }
    }
    pub fn from_name(s: &str) -> Option<Self> {
        match s {
            "tiling" => Some(Self::Tiling),
            "floating" => Some(Self::Floating),
            _ => None,
        }
    }
    pub fn toggled(self) -> Self {
        match self {
            Self::Tiling => Self::Floating,
            Self::Floating => Self::Tiling,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HyprlandCfg {
    pub monitors: Vec<Monitor>,
    pub binds: Vec<Bind>,
    pub animations: Animations,
    pub terminal: String,
    pub launcher: String,
    /// Lanceur fuzzel : affiche l'icône de chaque application.
    pub launcher_icons: bool,
    /// Lanceur fuzzel : ajoute la description (`Comment` du .desktop) après le nom.
    pub launcher_descriptions: bool,
    pub layout: String,
    /// Disposition du clavier : `auto` (déduite de la langue du système), `fr`, `us`… et variante éventuelle.
    pub keyboard_layout: String,
    pub keyboard_variant: String,
    /// `tiling` (mosaïque) ou `floating` (toutes les fenêtres flottantes).
    pub window_mode: WindowMode,
    /// Barre de titre (fermer / agrandir-restaurer) sur les fenêtres en mode flottant,
    /// via le plugin hyprbars s'il est installé (`install-all.sh --titlebars`).
    pub titlebars: bool,
    /// Thème de curseur (nom du dossier d'icônes) ; vide = ne rien imposer, thème du système.
    pub cursor_theme: String,
    pub cursor_size: u32,
    /// Thème clair/sombre annoncé aux applications : `auto` (suit la couleur de fond du thème),
    /// `dark` ou `light`.
    pub app_scheme: String,
    /// Bureaux virtuels toujours présents (1 à N) ; 0 = dynamiques, créés à l'usage (Hyprland).
    pub workspace_count: u32,
    /// Noms des bureaux : `1=Web, 2=Code`. Un bureau sans nom garde son numéro.
    pub workspace_names: String,
    /// Adaptation de la fréquence de l'écran (VRR / FreeSync) : `off`, `fullscreen` (fenêtre en
    /// plein écran) ou `games` (plein écran qui se déclare comme jeu ou vidéo).
    pub vrr: String,
    /// Envoie l'image d'un jeu en plein écran directement à l'écran (moins de latence).
    pub direct_scanout: bool,
    /// Dernière série de raccourcis par défaut ajoutée à ce fichier : un raccourci supprimé
    /// ensuite par l'utilisateur ne revient pas.
    #[serde(default = "no_binds_version")]
    pub binds_version: u32,
}
pub const VRR_MODES: [&str; 3] = ["off", "fullscreen", "games"];
/// Nom par défaut de l'espace « tiroir ».
pub const SCRATCHPAD: &str = "tiroir";
const BINDS_VERSION: u32 = 2;
fn no_binds_version() -> u32 {
    0
}

/// Série 1 : focus et déplacement au clavier, espace « tiroir », molette sur les bureaux et
/// lecture multimédia (`playerctl`). Dispatchers de l'exemple Lua officiel de Hyprland.
fn window_binds() -> Vec<Bind> {
    let b = |mods: &str, key: &str, action, arg: &str| Bind {
        mods: mods.into(),
        key: key.into(),
        action,
        arg: arg.into(),
    };
    let mut v = Vec::new();
    for d in ["left", "right", "up", "down"] {
        v.push(b("SUPER", d, BindAction::Focus, d));
        v.push(b("SUPER SHIFT", d, BindAction::MoveWindow, d));
    }
    v.push(b("SUPER", "S", BindAction::Scratchpad, ""));
    let drawer = format!("special:{SCRATCHPAD}");
    v.push(b("SUPER SHIFT", "S", BindAction::MoveToWorkspace, &drawer));
    v.push(b("SUPER", "mouse_down", BindAction::Workspace, "e+1"));
    v.push(b("SUPER", "mouse_up", BindAction::Workspace, "e-1"));
    for (key, cmd) in [
        ("XF86AudioPlay", "playerctl play-pause"),
        ("XF86AudioPause", "playerctl play-pause"),
        ("XF86AudioNext", "playerctl next"),
        ("XF86AudioPrev", "playerctl previous"),
    ] {
        v.push(b("", key, BindAction::Exec, cmd));
    }
    v
}

/// Série 2 : l'aide-mémoire des raccourcis.
fn help_binds() -> Vec<Bind> {
    vec![Bind {
        mods: "SUPER".into(),
        key: "F1".into(),
        action: BindAction::Exec,
        arg: "hyprsimple-core shortcuts".into(),
    }]
}

/// Même combinaison, quels que soient la casse et l'ordre des modificateurs.
fn same_keys(a: &Bind, b: &Bind) -> bool {
    let mods = |x: &Bind| {
        let mut m: Vec<String> = x
            .mods
            .split_whitespace()
            .map(str::to_ascii_uppercase)
            .collect();
        m.sort();
        m
    };
    a.key.eq_ignore_ascii_case(&b.key) && mods(a) == mods(b)
}
/// Touches multimédia du clavier : volume, micro, luminosité. PipeWire (`wpctl`) d'abord, PulseAudio
/// (`pactl`) en repli ; la luminosité passe par `brightnessctl` (courbe exponentielle, jamais éteint).
/// Commandes du wiki Hyprland (exemple Lua officiel).
pub fn media_binds() -> Vec<Bind> {
    let b = |key: &str, arg: &str| Bind {
        mods: String::new(),
        key: key.into(),
        action: BindAction::Exec,
        arg: arg.into(),
    };
    vec![
        b(
            "XF86AudioRaiseVolume",
            "wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+ || pactl set-sink-volume @DEFAULT_SINK@ +5%",
        ),
        b(
            "XF86AudioLowerVolume",
            "wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%- || pactl set-sink-volume @DEFAULT_SINK@ -5%",
        ),
        b(
            "XF86AudioMute",
            "wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle || pactl set-sink-mute @DEFAULT_SINK@ toggle",
        ),
        b(
            "XF86AudioMicMute",
            "wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle || pactl set-source-mute @DEFAULT_SOURCE@ toggle",
        ),
        b("XF86MonBrightnessUp", "brightnessctl -c backlight -e4 -n2 set 5%+"),
        b("XF86MonBrightnessDown", "brightnessctl -c backlight -e4 -n2 set 5%-"),
    ]
}

impl Default for HyprlandCfg {
    fn default() -> Self {
        let b = |mods: &str, key: &str, action, arg: &str| Bind {
            mods: mods.into(),
            key: key.into(),
            action,
            arg: arg.into(),
        };
        let mut binds = vec![
            b("SUPER", "Return", BindAction::Exec, "$terminal"),
            b("SUPER", "D", BindAction::Exec, "$launcher"),
            b("SUPER", "Q", BindAction::Close, ""),
            b("SUPER", "F", BindAction::Fullscreen, ""),
            b("SUPER", "V", BindAction::Float, ""),
            b(
                "SUPER",
                "T",
                BindAction::Exec,
                "hyprsimple-core windows toggle",
            ),
            b("SUPER", "Escape", BindAction::Exec, "hyprsimple-monitor"),
            b("SUPER", "A", BindAction::Exec, "hyprsimple-panel"),
            b("SUPER", "L", BindAction::Exec, "hyprsimple-panel lock"),
            b("SUPER SHIFT", "E", BindAction::Exit, ""),
            // Appli figée (jeu qui ne répond plus) : tue le processus de la fenêtre active.
            b(
                "SUPER SHIFT",
                "Q",
                BindAction::Exec,
                "hyprsimple-core kill-active",
            ),
            // Captures d'écran : zone, écran entier, fenêtre active (voir `hyprshot`).
            b("", "Print", BindAction::Exec, "hyprshot region"),
            b("SHIFT", "Print", BindAction::Exec, "hyprshot screen"),
            b("SUPER", "Print", BindAction::Exec, "hyprshot window"),
        ];
        binds.extend(media_binds());
        binds.extend(window_binds());
        binds.extend(help_binds());
        for i in 1..=9 {
            let k = i.to_string();
            binds.push(b("SUPER", &k, BindAction::Workspace, &k));
            binds.push(b("SUPER SHIFT", &k, BindAction::MoveToWorkspace, &k));
        }
        Self {
            monitors: vec![],
            binds,
            animations: Animations::default(),
            terminal: "foot".into(),
            launcher: "fuzzel".into(),
            launcher_icons: false,
            launcher_descriptions: false,
            layout: "dwindle".into(),
            keyboard_layout: "auto".into(),
            keyboard_variant: String::new(),
            window_mode: WindowMode::default(),
            titlebars: true,
            cursor_theme: String::new(),
            cursor_size: 24,
            app_scheme: "auto".into(),
            workspace_count: 0,
            workspace_names: String::new(),
            vrr: "fullscreen".into(),
            direct_scanout: false,
            binds_version: BINDS_VERSION,
        }
    }
}
/// Lit `1=Web, 2=Code` en (numéro, nom) ; une erreur dit quel élément est faux.
pub fn workspace_names(text: &str) -> Result<Vec<(u32, String)>, String> {
    let mut out: Vec<(u32, String)> = Vec::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (n, name) = part
            .split_once('=')
            .ok_or_else(|| format!("bureau « {part} » : écrire numéro=nom (1=Web)"))?;
        let id: u32 = n
            .trim()
            .parse()
            .ok()
            .filter(|i| (1..=99).contains(i))
            .ok_or_else(|| format!("bureau « {part} » : numéro de 1 à 99"))?;
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > 24
            || name.contains(['"', '\\', '\n', '\r', '\0', ',', '='])
        {
            return Err(format!(
                "bureau « {part} » : nom de 1 à 24 caractères, sans guillemets"
            ));
        }
        if out.iter().any(|(i, _)| *i == id) {
            return Err(format!("bureau {id} nommé deux fois"));
        }
        out.push((id, name.to_string()));
    }
    Ok(out)
}

impl Component for HyprlandCfg {
    const FILE: &'static str = "hyprland";
    /// Un fichier écrit avant les captures d'écran n'a pas les raccourcis de capture : on les ajoute
    /// (seulement si aucune touche Impr. écran n'est déjà utilisée).
    fn migrate(&mut self) {
        // `hyprsimple-shot` s'appelle désormais `hyprshot` : les raccourcis déjà écrits suivent.
        for b in &mut self.binds {
            if let Some(args) = b.arg.strip_prefix("hyprsimple-shot ") {
                b.arg = format!("hyprshot {args}");
            }
        }
        for (version, set) in [(1, window_binds()), (2, help_binds())] {
            if self.binds_version >= version {
                continue;
            }
            for n in set {
                if !self.binds.iter().any(|b| same_keys(b, &n)) {
                    self.binds.push(n);
                }
            }
        }
        self.binds_version = self.binds_version.max(BINDS_VERSION);
        // Raccourci « tuer la fenêtre figée » : ajouté seulement si la combinaison est libre.
        let kill = "hyprsimple-core kill-active";
        let taken = self
            .binds
            .iter()
            .any(|b| b.arg == kill || (b.key.eq_ignore_ascii_case("Q") && b.mods == "SUPER SHIFT"));
        if !taken {
            self.binds.push(Bind {
                mods: "SUPER SHIFT".into(),
                key: "Q".into(),
                action: BindAction::Exec,
                arg: kill.into(),
            });
        }
        // Touches multimédia : chacune n'est ajoutée que si la touche n'a pas déjà un raccourci.
        for m in media_binds() {
            if !self
                .binds
                .iter()
                .any(|b| b.mods.is_empty() && b.key.eq_ignore_ascii_case(&m.key))
            {
                self.binds.push(m);
            }
        }
        if self.binds.iter().any(|b| b.key == "Print") {
            return;
        }
        for (mods, arg) in [
            ("", "hyprshot region"),
            ("SHIFT", "hyprshot screen"),
            ("SUPER", "hyprshot window"),
        ] {
            self.binds.push(Bind {
                mods: mods.into(),
                key: "Print".into(),
                action: BindAction::Exec,
                arg: arg.into(),
            });
        }
    }
    fn validate(&self) -> Result<(), String> {
        if !(1..=50).contains(&self.animations.speed) {
            return Err("animations.speed doit être entre 1 et 50".into());
        }
        if !matches!(
            self.layout.as_str(),
            "dwindle" | "master" | "scrolling" | "monocle"
        ) {
            return Err("layout: dwindle, master, scrolling ou monocle".into());
        }
        if !VRR_MODES.contains(&self.vrr.as_str()) {
            return Err("vrr : off, fullscreen ou games".into());
        }
        // Les chaînes finissent dans un fichier Lua : pas de caractères qui sortent d'un littéral.
        let safe = |s: &str| !s.contains(['"', '\\', '\n', '\r', '\0']);
        for (n, s) in [("terminal", &self.terminal), ("launcher", &self.launcher)] {
            if s.is_empty() || !safe(s) {
                return Err(format!("{n}: vide ou caractère interdit"));
            }
        }
        let kb_ok = |s: &str| {
            s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ','))
        };
        if self.keyboard_layout.is_empty()
            || !kb_ok(&self.keyboard_layout)
            || !kb_ok(&self.keyboard_variant)
        {
            return Err(
                "keyboard_layout/keyboard_variant : lettres, chiffres, _ - , uniquement".into(),
            );
        }
        // Le nom finit dans une commande shell : uniquement des caractères de nom de dossier d'icônes.
        if !self
            .cursor_theme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return Err("cursor_theme : lettres, chiffres, _ - . uniquement".into());
        }
        if self.workspace_count > 20 {
            return Err("workspace_count doit être entre 0 et 20".into());
        }
        workspace_names(&self.workspace_names)?;
        if !matches!(self.app_scheme.as_str(), "auto" | "dark" | "light") {
            return Err("app_scheme : auto, dark ou light".into());
        }
        if !(8..=128).contains(&self.cursor_size) {
            return Err("cursor_size doit être entre 8 et 128".into());
        }
        for m in &self.monitors {
            if !safe(&m.name) || !safe(&m.mode) || !safe(&m.position) {
                return Err("monitors: caractère interdit".into());
            }
            if !(0.25..=4.0).contains(&m.scale) {
                return Err(format!("monitors {}: scale entre 0.25 et 4", m.name));
            }
        }
        for b in &self.binds {
            if b.key.is_empty() || !safe(&b.key) || !safe(&b.mods) || !safe(&b.arg) {
                return Err(format!("bind {}: vide ou caractère interdit", b.key));
            }
            let needs_arg = matches!(
                b.action,
                BindAction::Exec | BindAction::Workspace | BindAction::MoveToWorkspace
            );
            if needs_arg && b.arg.is_empty() {
                return Err(format!("bind {}: arg requis", b.key));
            }
            if matches!(b.action, BindAction::Focus | BindAction::MoveWindow)
                && !matches!(b.arg.as_str(), "left" | "right" | "up" | "down")
            {
                return Err(format!("bind {}: arg = left, right, up ou down", b.key));
            }
        }
        Ok(())
    }
}

// ───────────────────────── bar.toml ─────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarPosition {
    #[default]
    Top,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BarCfg {
    pub enabled: bool,
    pub position: BarPosition,
    pub height: u32,
    /// Modules Ironbar natifs (`workspaces`, `clock`, `tray`, `volume`…) ou `widget:<nom>`
    /// pour un widget Hyprsimple.
    pub left: Vec<String>,
    pub center: Vec<String>,
    pub right: Vec<String>,
}
impl Default for BarCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            position: BarPosition::Top,
            height: 32,
            left: vec!["workspaces".into()],
            center: vec!["clock".into()],
            right: vec!["tray".into()],
        }
    }
}
impl Component for BarCfg {
    const FILE: &'static str = "bar";
    fn validate(&self) -> Result<(), String> {
        if !(16..=96).contains(&self.height) {
            return Err("height doit être entre 16 et 96".into());
        }
        for m in self.left.iter().chain(&self.center).chain(&self.right) {
            let name = m.strip_prefix("widget:").unwrap_or(m);
            if !is_name(name) {
                return Err(format!("module invalide « {m} »"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn window_binds_are_added_once_and_never_override() {
        let old =
            "binds = [{ mods = \"SUPER\", key = \"s\", action = \"exec\", arg = \"steam\" }]\n";
        let h = HyprlandCfg::parse(old).unwrap();
        let s: Vec<_> = h
            .binds
            .iter()
            .filter(|b| b.mods == "SUPER" && b.key.eq_ignore_ascii_case("s"))
            .collect();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].arg, "steam");
        assert!(h.binds.iter().any(|b| b.action == BindAction::Focus));
        // Supprimé par l'utilisateur après la mise à jour : il ne revient pas.
        let mut edited = h.clone();
        edited.binds.retain(|b| b.action != BindAction::Focus);
        let again = HyprlandCfg::parse(&edited.render().unwrap()).unwrap();
        assert!(!again.binds.iter().any(|b| b.action == BindAction::Focus));
        HyprlandCfg::default().validate().unwrap();
    }

    #[test]
    fn old_hyprland_file_gets_media_binds_without_overriding_user_choices() {
        let old = "binds = [{ mods = \"\", key = \"XF86AudioMute\", action = \"exec\", arg = \"mon-mute\" }]\n";
        let h = HyprlandCfg::parse(old).unwrap();
        let mute: Vec<_> = h
            .binds
            .iter()
            .filter(|b| b.key == "XF86AudioMute")
            .collect();
        assert_eq!(mute.len(), 1);
        assert_eq!(mute[0].arg, "mon-mute");
        assert!(h.binds.iter().any(|b| b.key == "XF86AudioRaiseVolume"));
        assert!(h.binds.iter().any(|b| b.key == "XF86MonBrightnessDown"));
        // Une config neuve les contient aussi, et le tout valide.
        let d = HyprlandCfg::default();
        assert!(d.binds.iter().any(|b| b.key == "XF86AudioLowerVolume"));
        d.validate().unwrap();
    }

    #[test]
    fn old_screenshot_command_is_renamed() {
        let mut c = HyprlandCfg::default();
        for b in c.binds.iter_mut().filter(|b| b.key == "Print") {
            b.arg = b.arg.replace("hyprshot", "hyprsimple-shot");
        }
        c.migrate();
        let args: Vec<&str> = c
            .binds
            .iter()
            .filter(|b| b.key == "Print")
            .map(|b| b.arg.as_str())
            .collect();
        assert_eq!(
            args,
            ["hyprshot region", "hyprshot screen", "hyprshot window"]
        );
    }

    #[test]
    fn old_hyprland_file_gets_screenshot_binds() {
        let h = HyprlandCfg::parse("binds = []\n").unwrap();
        assert!(h
            .binds
            .iter()
            .any(|b| b.key == "Print" && b.arg == "hyprshot region"));
        let again = HyprlandCfg::parse(&h.render().unwrap()).unwrap();
        assert_eq!(again.binds.iter().filter(|b| b.key == "Print").count(), 3);
    }

    #[test]
    fn workspace_names_parse_and_reject() {
        assert_eq!(
            workspace_names("1=Web, 3 = Code").unwrap(),
            vec![(1, "Web".to_string()), (3, "Code".to_string())]
        );
        assert!(workspace_names("").unwrap().is_empty());
        for bad in ["Web", "0=a", "100=a", "1=", "1=a,1=b", "1=a\"b"] {
            assert!(workspace_names(bad).is_err(), "{bad}");
        }
        assert!(HyprlandCfg::parse("workspace_count = 21").is_err());
        assert!(HyprlandCfg::parse("workspace_names = \"x\"").is_err());
    }

    #[test]
    fn window_mode_defaults_to_tiling_and_roundtrips() {
        let h = HyprlandCfg::parse("").unwrap();
        assert_eq!(h.window_mode, WindowMode::Tiling);
        let f = HyprlandCfg::parse("window_mode = \"floating\"").unwrap();
        assert_eq!(f.window_mode, WindowMode::Floating);
        assert_eq!(HyprlandCfg::parse(&f.render().unwrap()).unwrap(), f);
        assert!(HyprlandCfg::parse("window_mode = \"tabbed\"").is_err());
        assert_eq!(WindowMode::Tiling.toggled(), WindowMode::Floating);
    }

    use super::*;

    #[test]
    fn defaults_are_valid() {
        CoreCfg::default().validate().unwrap();
        WallpaperCfg::default().validate().unwrap();
        ThemeCfg::default().validate().unwrap();
        HyprlandCfg::default().validate().unwrap();
        BarCfg::default().validate().unwrap();
    }

    #[test]
    fn defaults_roundtrip_through_toml() {
        let t = ThemeCfg::default();
        assert_eq!(ThemeCfg::parse(&t.render().unwrap()).unwrap(), t);
        let h = HyprlandCfg::default();
        assert_eq!(HyprlandCfg::parse(&h.render().unwrap()).unwrap(), h);
        let w = WallpaperCfg::default();
        assert_eq!(WallpaperCfg::parse(&w.render().unwrap()).unwrap(), w);
    }

    #[test]
    fn rejects_unknown_keys_and_bad_values() {
        assert!(ThemeCfg::parse("couleur = 1").is_err());
        assert!(ThemeCfg::parse("accent = 'rouge'").is_err());
        assert!(WallpaperCfg::parse("fps = 241").is_err());
        assert_eq!(
            WallpaperCfg::parse("fps = 0").unwrap().default.max_fps(),
            240
        );
        assert!(HyprlandCfg::parse("terminal = 'a\"b'").is_err());
        assert!(BarCfg::parse("height = 3").is_err());
    }

    #[test]
    fn wallpaper_per_output_and_kind() {
        let c =
            WallpaperCfg::parse("path = '/a/b.png'\n[outputs.DP-1]\npath = '/a/v.mp4'\nfps = 60")
                .unwrap();
        assert_eq!(c.for_output("HDMI-A-1").resolved_kind(), Some(Kind::Image));
        assert_eq!(c.for_output("DP-1").resolved_kind(), Some(Kind::Video));
        assert_eq!(c.for_output("DP-1").fps, 60);
        assert_eq!(Source::default().resolved_kind(), None);
    }

    #[test]
    fn missing_file_gives_defaults() {
        let d = std::env::temp_dir().join("hs-nonexistent-cfg-dir");
        assert_eq!(ThemeCfg::load_from(&d).unwrap(), ThemeCfg::default());
    }
}
