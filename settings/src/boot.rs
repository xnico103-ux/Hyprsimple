//! Démarrage et sessions : thèmes Plymouth installés, sessions de connexion installées.
//! Les analyseurs sont purs (testés) ; seuls `list_*` et `set_plymouth` touchent au système.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlymouthTheme {
    pub id: String,
    pub name: String,
    pub description: String,
    pub module: String,
    /// Couleur de fond (r, g, b) lue dans le script du thème quand il la fixe.
    pub background: Option<(u8, u8, u8)>,
    pub preview: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Session {
    pub name: String,
    pub comment: String,
    pub exec: String,
    pub kind: &'static str,
}

fn ini(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            inside = l == format!("[{section}]");
        } else if inside {
            if let Some((k, v)) = l.split_once('=') {
                if k.trim() == key {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

/// Lit un fichier `.desktop` de session. `None` si la session est cachée.
pub fn parse_session(text: &str, kind: &'static str) -> Option<Session> {
    let get = |k| ini(text, "Desktop Entry", k);
    if get("Hidden").is_some_and(|v| v == "true") || get("NoDisplay").is_some_and(|v| v == "true") {
        return None;
    }
    Some(Session {
        name: get("Name")?,
        comment: get("Comment").unwrap_or_default(),
        exec: get("Exec").unwrap_or_default(),
        kind,
    })
}

/// `.plymouth` + script optionnel du thème.
pub fn parse_theme(id: &str, plymouth: &str, script: &str) -> PlymouthTheme {
    let get = |k| ini(plymouth, "Plymouth Theme", k);
    PlymouthTheme {
        id: id.to_string(),
        name: get("Name").unwrap_or_else(|| id.to_string()),
        description: get("Description").unwrap_or_default(),
        module: get("ModuleName").unwrap_or_default(),
        background: script_background(script),
        preview: None,
    }
}

/// `Window.SetBackgroundTopColor(0.07, 0.07, 0.11);` → (18, 18, 28).
pub fn script_background(script: &str) -> Option<(u8, u8, u8)> {
    let l = script
        .lines()
        .find(|l| l.contains("SetBackgroundTopColor") && !l.trim_start().starts_with('#'))?;
    let inner = l.split_once('(')?.1.split_once(')')?.0;
    let v: Vec<f32> = inner
        .split(',')
        .filter_map(|x| x.trim().parse().ok())
        .collect();
    let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    (v.len() >= 3).then(|| (c(v[0]), c(v[1]), c(v[2])))
}

/// `Theme=name` de plymouthd.conf.
pub fn current_theme(conf: &str) -> Option<String> {
    ini(conf, "Daemon", "Theme")
}

/// Un nom de thème sûr à passer à une commande : pas d'option, pas de chemin.
pub fn valid_theme_id(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['-', '.'])
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
}

pub fn list_plymouth(root: &Path) -> Vec<PlymouthTheme> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else {
        return out;
    };
    for e in rd.flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        let dir = e.path();
        let Ok(p) = std::fs::read_to_string(dir.join(format!("{id}.plymouth"))) else {
            continue;
        };
        let script_name = ini(&p, "script", "ScriptFile").unwrap_or_default();
        let script = std::fs::read_to_string(&script_name).unwrap_or_default();
        let mut t = parse_theme(&id, &p, &script);
        t.preview = ["preview.png", "screenshot.png", "logo.png", "watermark.png"]
            .iter()
            .map(|n| dir.join(n))
            .find(|f| f.is_file());
        out.push(t);
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn list_sessions(roots: &[(&Path, &'static str)]) -> Vec<Session> {
    let mut out = Vec::new();
    for (dir, kind) in roots {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<_> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
            .collect();
        files.sort();
        for f in files {
            if let Some(s) = std::fs::read_to_string(&f)
                .ok()
                .and_then(|t| parse_session(&t, kind))
            {
                out.push(s);
            }
        }
    }
    out
}

/// État du service de secrets (`org.freedesktop.secrets`) : celui qu'utilisent Discord, les
/// lanceurs Minecraft, Git, etc. pour ranger les mots de passe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Secrets {
    /// Aucun fournisseur (gnome-keyring, KWallet…) n'est installé.
    Absent,
    /// Installé : D-Bus le démarre au premier besoin, rien ne tourne en attendant.
    Activatable,
    /// En cours d'exécution.
    Running,
}

/// Lit la sortie de `busctl --user list` : colonnes `NAME PID PROCESS USER CONNECTION …`.
/// Un nom seulement « activable » a `-` à la place du PID.
pub fn parse_secrets(busctl: &str) -> Secrets {
    for l in busctl.lines() {
        let mut f = l.split_whitespace();
        if f.next() == Some("org.freedesktop.secrets") {
            return match f.next() {
                Some("-") | None => Secrets::Activatable,
                Some(_) => Secrets::Running,
            };
        }
    }
    Secrets::Absent
}

/// Interroge le bus de session (lecture seule, ne démarre rien).
pub fn secrets_state() -> Secrets {
    let mut cmd = std::process::Command::new("busctl");
    cmd.args(["--user", "list", "--no-pager"]);
    match protocols::proc::output(&mut cmd, std::time::Duration::from_secs(3)) {
        Ok(o) => parse_secrets(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => Secrets::Absent,
    }
}

/// Texte affiché dans la carte « Trousseau ».
pub fn secrets_text(s: Secrets) -> &'static str {
    match s {
        Secrets::Absent => "Aucun trousseau détecté : les applications ne peuvent pas ranger tes mots de passe de façon chiffrée. Pour en installer un : ./install-all.sh --keyring",
        Secrets::Activatable => "Un trousseau est installé. Il se lance tout seul quand une application en a besoin ; aucun processus ne tourne en attendant.",
        Secrets::Running => "Un trousseau est actif : les applications compatibles (Discord, Git, lanceurs de jeux…) peuvent y ranger leurs identifiants.",
    }
}

/// Première ligne du fichier qui désactive le trousseau : sert à ne toucher qu'à NOTRE fichier.
const OVERRIDE_MARK: &str = "# Généré par Hyprsimple";

/// Fichier de service D-Bus utilisateur qui prend la place de celui du système pour le nom
/// `org.freedesktop.secrets` : il lance `false` au lieu du trousseau. Rien n'est désinstallé.
pub fn secrets_override_path() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from(".local/share"));
    data.join("dbus-1/services/org.freedesktop.secrets.service")
}

fn override_content() -> String {
    format!(
        "{OVERRIDE_MARK} : trousseau désactivé. Réactive-le dans les réglages (page Démarrage) ou supprime ce fichier.\n[D-BUS Service]\nName=org.freedesktop.secrets\nExec=/bin/false\n"
    )
}

/// Le trousseau est-il désactivé par Hyprsimple ?
pub fn secrets_disabled_at(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|t| t.starts_with(OVERRIDE_MARK))
}

/// Active ou désactive le trousseau pour cet utilisateur, sans droits administrateur.
/// Prend effet à la prochaine connexion. Refuse d'écraser ou de supprimer un fichier qui
/// n'est pas le nôtre.
pub fn set_secrets_enabled_at(path: &Path, enabled: bool) -> Result<(), String> {
    let ours = secrets_disabled_at(path);
    if enabled {
        if ours {
            std::fs::remove_file(path).map_err(|e| format!("suppression impossible : {e}"))?;
        }
        return Ok(());
    }
    if path.exists() && !ours {
        return Err(format!(
            "{} existe déjà et n'est pas de Hyprsimple : je n'y touche pas",
            path.display()
        ));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("création du dossier impossible : {e}"))?;
    }
    std::fs::write(path, override_content()).map_err(|e| format!("écriture impossible : {e}"))
}

pub const PLYMOUTH_DIR: &str = "/usr/share/plymouth/themes";
pub const PLYMOUTH_CONF: &str = "/etc/plymouth/plymouthd.conf";

// ---------- droits administrateur : popup « hyprsimple-askpass » ----------

/// Programme de mot de passe : à côté de ce binaire s'il y est, sinon dans le PATH.
fn askpass_path() -> Option<PathBuf> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("hyprsimple-askpass")))
        .filter(|p| p.exists());
    beside.or_else(|| find_in_path("hyprsimple-askpass"))
}

/// Cherche un exécutable dans le PATH et les dossiers « sbin » (souvent absents du PATH d'un utilisateur).
fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/usr/sbin", "/usr/bin", "/sbin", "/bin"].map(PathBuf::from))
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// Lance `sh -c <script> sh <args…>` en administrateur. La fenêtre de mot de passe de Hyprsimple
/// (`sudo -A` + `hyprsimple-askpass`) s'ouvre si un mot de passe est nécessaire ; à défaut de sudo
/// ou du popup, repli sur `pkexec` (qui exige un agent d'authentification dans la session).
/// `script` est un texte FIXE écrit dans ce fichier : jamais de valeur extérieure dedans, elles
/// passent en arguments (`$1`, `$2`…). `stdin` est transmis au script tel quel.
pub fn run_admin(reason: &str, script: &str, args: &[&str], stdin: Option<&str>) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut cmd;
    if let (Some(ap), Some(_)) = (askpass_path(), find_in_path("sudo")) {
        cmd = Command::new("sudo");
        cmd.args(["-A", "--", "sh", "-c", script, "sh"]);
        cmd.env("SUDO_ASKPASS", ap).env("HYPRSIMPLE_ASKPASS_REASON", reason);
    } else if find_in_path("pkexec").is_some() {
        cmd = Command::new("pkexec");
        cmd.args(["sh", "-c", script, "sh"]);
    } else {
        return Err("ni sudo (avec hyprsimple-askpass) ni pkexec : impossible de demander les droits".into());
    }
    cmd.args(args)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("lancement impossible : {e}"))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes()); // fermé en quittant la portée : le script voit la fin
    }
    let out = child.wait_with_output().map_err(|e| format!("attente impossible : {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let last = err.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("");
    Err(if last.is_empty() {
        "refusé ou annulé".to_string()
    } else {
        format!("refusé ou échoué ({last})")
    })
}

/// Change le thème par défaut (fenêtre de mot de passe Hyprsimple). N'écrit pas l'initramfs.
pub fn set_plymouth(id: &str) -> Result<(), String> {
    if !valid_theme_id(id) {
        return Err("nom de thème invalide".into());
    }
    run_admin(
        "Choisir le thème de l'écran de démarrage (Plymouth).",
        "plymouth-set-default-theme \"$1\"",
        &[id],
        None,
    )
}

// ---------- Plymouth : état réel et activation ----------

/// Outil qui fabrique l'initramfs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Generator {
    Mkinitcpio,
    Dracut,
    Other,
}

/// Le hook `plymouth` est-il dans `HOOKS` de mkinitcpio ?
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookState {
    Present,
    Missing,
    /// Cas que je n'automatise pas (disque chiffré, format inhabituel) : à faire à la main.
    Manual(String),
    NotApplicable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlymouthState {
    pub installed: bool,
    pub theme: Option<String>,
    pub generator: Generator,
    pub hook: HookState,
    pub splash: bool,
    pub hint: &'static str,
}

/// Calcule le nouveau `mkinitcpio.conf` avec le hook Plymouth au bon endroit.
/// `Ok(None)` : déjà en place. `Err` : cas non automatisé (message pour l'utilisateur).
/// Règles de la doc Arch : `plymouth` après `base udev` ; avec le hook `systemd`, `sd-plymouth`
/// après `systemd`. Disque chiffré ou ZFS : ordre et variantes délicats, donc refus.
pub fn hooks_edit(conf: &str) -> Result<Option<String>, String> {
    let lines: Vec<&str> = conf.lines().collect();
    let Some(idx) = lines.iter().rposition(|l| l.trim_start().starts_with("HOOKS=")) else {
        return Err("aucune ligne HOOKS= dans mkinitcpio.conf".into());
    };
    let line = lines[idx];
    let body = line.trim_start().strip_prefix("HOOKS=").unwrap_or("").trim();
    let (open, close) = match body.chars().next() {
        Some('(') => ('(', ')'),
        Some('"') => ('"', '"'),
        Some('\'') => ('\'', '\''),
        _ => return Err("ligne HOOKS= de forme inhabituelle".into()),
    };
    let inner = body[1..]
        .strip_suffix(close)
        .or_else(|| body[1..].split(close).next())
        .filter(|_| body[1..].contains(close))
        .ok_or("HOOKS= sur plusieurs lignes ou de forme inhabituelle")?;
    let mut tokens: Vec<&str> = inner.split_whitespace().collect();
    if tokens.iter().any(|t| matches!(*t, "plymouth" | "sd-plymouth" | "plymouth-encrypt")) {
        return Ok(None);
    }
    if tokens.iter().any(|t| matches!(*t, "encrypt" | "sd-encrypt" | "zfs")) {
        return Err("disque chiffré ou ZFS : l'ordre des hooks est délicat, je ne le modifie pas (voir le wiki Arch « Plymouth »)".into());
    }
    let (after, add) = if tokens.contains(&"systemd") {
        ("systemd", "sd-plymouth")
    } else {
        ("udev", "plymouth")
    };
    let Some(pos) = tokens.iter().position(|t| *t == after) else {
        return Err(format!("pas de hook « {after} » dans HOOKS : je ne devine pas où placer Plymouth"));
    };
    tokens.insert(pos + 1, add);
    let mut out = lines[..idx].join("\n");
    if idx > 0 {
        out.push('\n');
    }
    out.push_str(&format!("HOOKS={open}{}{close}", tokens.join(" ")));
    for l in &lines[idx + 1..] {
        out.push('\n');
        out.push_str(l);
    }
    if conf.ends_with('\n') {
        out.push('\n');
    }
    Ok(Some(out))
}

/// Un mot entier est-il dans la ligne de commande du noyau ?
pub fn cmdline_has(cmdline: &str, word: &str) -> bool {
    cmdline.split_whitespace().any(|w| w == word)
}

/// Où ajouter « quiet splash » selon le chargeur de démarrage détecté (je ne le modifie pas moi-même).
pub fn bootloader_hint(exists: impl Fn(&str) -> bool) -> &'static str {
    if exists("/etc/default/grub") {
        "GRUB : ajoute « quiet splash » à GRUB_CMDLINE_LINUX_DEFAULT dans /etc/default/grub, puis : sudo grub-mkconfig -o /boot/grub/grub.cfg"
    } else if exists("/boot/loader/entries") || exists("/efi/loader/entries") || exists("/boot/efi/loader/entries") {
        "systemd-boot : ajoute « quiet splash » à la ligne « options » de ton entrée (dossier loader/entries de la partition de démarrage)."
    } else {
        "Ajoute « quiet splash » aux paramètres du noyau dans la configuration de ton chargeur de démarrage."
    }
}

/// État réel de Plymouth sur cette machine (lecture seule, sans droits).
pub fn plymouth_state() -> PlymouthState {
    let installed = find_in_path("plymouth-set-default-theme").is_some();
    let conf = std::fs::read_to_string(PLYMOUTH_CONF).unwrap_or_default();
    let theme = current_theme(&conf);
    let (generator, hook) = match std::fs::read_to_string("/etc/mkinitcpio.conf") {
        Ok(c) => (
            Generator::Mkinitcpio,
            match hooks_edit(&c) {
                Ok(None) => HookState::Present,
                Ok(Some(_)) => HookState::Missing,
                Err(e) => HookState::Manual(e),
            },
        ),
        Err(_) if find_in_path("dracut").is_some() => (Generator::Dracut, HookState::NotApplicable),
        Err(_) => (Generator::Other, HookState::NotApplicable),
    };
    let cmdline = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    PlymouthState {
        installed,
        theme,
        generator,
        hook,
        splash: cmdline_has(&cmdline, "splash"),
        hint: bootloader_hint(|p| Path::new(p).exists()),
    }
}

/// Texte de la carte « Plymouth : état » : ce qui est fait, ce qui manque.
pub fn plymouth_text(s: &PlymouthState) -> String {
    let mark = |ok: bool| if ok { "✓" } else { "✗" };
    let mut t = format!("{} Plymouth installé\n", mark(s.installed));
    t += &format!(
        "{} Thème par défaut : {}\n",
        mark(s.theme.is_some()),
        s.theme.as_deref().unwrap_or("aucun choisi")
    );
    match &s.hook {
        HookState::Present => t += "✓ Hook plymouth dans l'initramfs (mkinitcpio)\n",
        HookState::Missing => t += "✗ Hook plymouth absent de /etc/mkinitcpio.conf (l'activation l'ajoute, avec copie de sauvegarde)\n",
        HookState::Manual(why) => t += &format!("! Hook plymouth à vérifier à la main : {why}\n"),
        HookState::NotApplicable => {
            t += if s.generator == Generator::Dracut {
                "✓ Initramfs par dracut : il inclut Plymouth tout seul\n"
            } else {
                "? Générateur d'initramfs non reconnu\n"
            }
        }
    }
    t += &format!(
        "{} « splash » dans la ligne de commande du noyau (au démarrage actuel)",
        mark(s.splash)
    );
    if !s.splash {
        t += &format!("\n   À faire à la main (chaque chargeur est différent) : {}", s.hint);
    }
    t
}

/// Script (texte fixe) : met le nouveau mkinitcpio.conf (reçu sur stdin) après copie de sauvegarde,
/// puis choisit le thème et reconstruit l'initramfs. Le fichier est écrit à côté PUIS déplacé :
/// une coupure en route ne laisse jamais un mkinitcpio.conf vide.
const ENABLE_WITH_CONF: &str = r#"set -e
f="$1"
n="$f.hyprsimple.new"
trap 'rm -f "$n"' EXIT
cat > "$n"
[ -s "$n" ]
grep -q '^HOOKS=' "$n"
[ -e "$f.hyprsimple.bak" ] || cp -a "$f" "$f.hyprsimple.bak"
mv "$n" "$f"
plymouth-set-default-theme -R "$2""#;

/// Script (texte fixe) : choisit le thème et reconstruit l'initramfs.
const ENABLE_REBUILD: &str = "plymouth-set-default-theme -R \"$1\"";

/// Choisit un thème. Si Plymouth est déjà prêt côté initramfs (hook présent, ou dracut), l'initramfs
/// est reconstruit dans la foulée (sans quoi le thème ne servirait pas au prochain démarrage) et on
/// renvoie `Ok(true)`. Sinon seul le thème est enregistré (`Ok(false)`) : « Activer Plymouth » fera le reste.
pub fn choose_plymouth(theme: &str) -> Result<bool, String> {
    if !valid_theme_id(theme) {
        return Err("nom de thème invalide".into());
    }
    let st = plymouth_state();
    if st.installed && matches!(st.hook, HookState::Present | HookState::NotApplicable) && st.generator != Generator::Other {
        run_admin(
            "Choisir le thème de l'écran de démarrage (Plymouth) et reconstruire l'initramfs, une minute environ.",
            ENABLE_REBUILD,
            &[theme],
            None,
        )
        .map(|()| true)
    } else {
        set_plymouth(theme).map(|()| false)
    }
}

/// Active Plymouth : hook dans mkinitcpio si besoin, thème, reconstruction de l'initramfs.
/// Ne touche pas aux paramètres du noyau (propres à chaque chargeur de démarrage).
pub fn enable_plymouth(theme: &str) -> Result<(), String> {
    if !valid_theme_id(theme) {
        return Err("nom de thème invalide".into());
    }
    let st = plymouth_state();
    if !st.installed {
        return Err("Plymouth n'est pas installé : lance ./install-all.sh --plymouth".into());
    }
    let reason = "Activer l'écran de démarrage (Plymouth) : reconstruire l'initramfs, une minute environ.";
    match st.hook {
        HookState::Manual(why) => Err(why),
        HookState::Missing => {
            let conf = std::fs::read_to_string("/etc/mkinitcpio.conf").map_err(|e| format!("lecture de mkinitcpio.conf : {e}"))?;
            let new = hooks_edit(&conf)?.ok_or("hook déjà présent")?;
            run_admin(reason, ENABLE_WITH_CONF, &["/etc/mkinitcpio.conf", theme], Some(&new))
        }
        HookState::Present | HookState::NotApplicable => run_admin(reason, ENABLE_REBUILD, &[theme], None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_files() {
        let t = "[Desktop Entry]\nName=Hyprland\nComment=An independent tiling Wayland compositor\nExec=Hyprland\nType=Application\n";
        let s = parse_session(t, "wayland").unwrap();
        assert_eq!((s.name.as_str(), s.exec.as_str()), ("Hyprland", "Hyprland"));
        assert!(parse_session("[Desktop Entry]\nName=X\nNoDisplay=true\n", "x11").is_none());
        assert!(parse_session("rien", "x11").is_none());
    }

    #[test]
    fn plymouth_theme_parsing() {
        let p = "[Plymouth Theme]\nName=Hyprsimple\nDescription=Fond uni\nModuleName=script\n";
        let s = "# SetBackgroundTopColor(1,1,1)\nWindow.SetBackgroundTopColor(0.07, 0.07, 0.11);\n";
        let t = parse_theme("hyprsimple", p, s);
        assert_eq!(
            (t.name.as_str(), t.module.as_str()),
            ("Hyprsimple", "script")
        );
        assert_eq!(t.background, Some((18, 18, 28)));
        assert_eq!(parse_theme("x", "", "").name, "x");
        assert_eq!(
            current_theme("[Daemon]\nTheme=bgrt\nShowDelay=0\n").as_deref(),
            Some("bgrt")
        );
    }

    #[test]
    fn secrets_service_states() {
        let head = "NAME PID PROCESS USER CONNECTION UNIT SESSION DESCRIPTION\n";
        let off = format!("{head}org.freedesktop.portal.Desktop 812 xdg-desktop-por nix :1.5 - - -\n");
        assert_eq!(parse_secrets(&off), Secrets::Absent);
        let lazy = format!("{head}org.freedesktop.secrets - - - (activatable) - - -\n");
        assert_eq!(parse_secrets(&lazy), Secrets::Activatable);
        let on = format!("{head}org.freedesktop.secrets 4242 gnome-keyring-d nix :1.42 - - -\n");
        assert_eq!(parse_secrets(&on), Secrets::Running);
        assert_eq!(parse_secrets(""), Secrets::Absent);
        // Un nom voisin ne compte pas.
        assert_eq!(
            parse_secrets("org.freedesktop.secretsX 1 a b c\n"),
            Secrets::Absent
        );
    }

    #[test]
    fn keyring_switch_only_touches_our_file() {
        let dir = std::env::temp_dir().join(format!("hs-keyring-{}", std::process::id()));
        let f = dir.join("dbus-1/services/org.freedesktop.secrets.service");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!secrets_disabled_at(&f));
        set_secrets_enabled_at(&f, false).unwrap();
        assert!(secrets_disabled_at(&f));
        let t = std::fs::read_to_string(&f).unwrap();
        assert!(t.contains("Name=org.freedesktop.secrets") && t.contains("Exec=/bin/false"));
        set_secrets_enabled_at(&f, false).unwrap(); // idempotent
        set_secrets_enabled_at(&f, true).unwrap();
        assert!(!f.exists());
        set_secrets_enabled_at(&f, true).unwrap(); // rien à faire
        // Un fichier étranger n'est ni écrasé ni supprimé.
        std::fs::write(&f, "[D-BUS Service]\nName=x\n").unwrap();
        assert!(set_secrets_enabled_at(&f, false).is_err());
        set_secrets_enabled_at(&f, true).unwrap();
        assert!(f.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hook_goes_after_udev_or_systemd_and_never_into_encrypted_setups() {
        let base = "# conf\nMODULES=()\nHOOKS=(base udev autodetect modconf block filesystems fsck)\nCOMPRESSION=\"zstd\"\n";
        let out = hooks_edit(base).unwrap().unwrap();
        assert!(out.contains("HOOKS=(base udev plymouth autodetect modconf block filesystems fsck)\n"));
        assert!(out.starts_with("# conf\nMODULES=()\n") && out.ends_with("COMPRESSION=\"zstd\"\n"));
        assert_eq!(out.lines().count(), base.lines().count());
        // Déjà là : rien à faire (idempotent).
        assert_eq!(hooks_edit(&out).unwrap(), None);
        // Hook systemd : la variante sd-plymouth, placée après systemd.
        let sd = hooks_edit("HOOKS=(base systemd autodetect block filesystems)\n").unwrap().unwrap();
        assert!(sd.contains("HOOKS=(base systemd sd-plymouth autodetect block filesystems)"));
        // Ancienne forme avec guillemets.
        let q = hooks_edit("HOOKS=\"base udev filesystems\"\n").unwrap().unwrap();
        assert!(q.contains("HOOKS=\"base udev plymouth filesystems\""));
        // Une ligne commentée ne compte pas ; la dernière ligne active gagne.
        let c = hooks_edit("#HOOKS=(base udev)\nHOOKS=(base udev block)\n").unwrap().unwrap();
        assert!(c.starts_with("#HOOKS=(base udev)\nHOOKS=(base udev plymouth block)"));
        // Refus : chiffré, ZFS, pas d'udev, pas de HOOKS, forme inhabituelle.
        for bad in [
            "HOOKS=(base udev encrypt filesystems)\n",
            "HOOKS=(base systemd sd-encrypt filesystems)\n",
            "HOOKS=(base udev zfs filesystems)\n",
            "HOOKS=(base filesystems)\n",
            "MODULES=()\n",
            "HOOKS=(base udev\n  filesystems)\n",
            "HOOKS=base\n",
        ] {
            assert!(hooks_edit(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn kernel_cmdline_and_bootloader_hints() {
        assert!(cmdline_has("root=/dev/sda1 quiet splash rw", "splash"));
        assert!(!cmdline_has("root=/dev/sda1 nosplash=1 quiet", "splash"));
        assert!(bootloader_hint(|p| p == "/etc/default/grub").starts_with("GRUB"));
        assert!(bootloader_hint(|p| p == "/boot/loader/entries").starts_with("systemd-boot"));
        assert!(bootloader_hint(|_| false).starts_with("Ajoute"));
    }

    #[test]
    fn plymouth_status_text_says_what_is_missing() {
        let st = PlymouthState {
            installed: true,
            theme: Some("hyprsimple".into()),
            generator: Generator::Mkinitcpio,
            hook: HookState::Missing,
            splash: false,
            hint: "ICI",
        };
        let t = plymouth_text(&st);
        assert!(t.contains("✓ Plymouth installé") && t.contains("✓ Thème par défaut : hyprsimple"));
        assert!(t.contains("✗ Hook plymouth absent") && t.contains("✗ « splash »") && t.contains("ICI"));
        let ok = PlymouthState { hook: HookState::Present, splash: true, ..st };
        assert!(!plymouth_text(&ok).contains('✗'));
    }

    #[test]
    fn admin_scripts_are_fixed_text() {
        // Aucune valeur extérieure n'est collée dans un script : seulement $1, $2.
        for s in [ENABLE_WITH_CONF, ENABLE_REBUILD] {
            assert!(!s.contains('{') && !s.contains("format"));
        }
    }

    #[test]
    fn theme_ids_cannot_inject() {
        assert!(valid_theme_id("arch-charge"));
        assert!(!valid_theme_id("--reset"));
        assert!(!valid_theme_id("../x"));
        assert!(!valid_theme_id("a b"));
        assert!(!valid_theme_id(""));
    }
}
