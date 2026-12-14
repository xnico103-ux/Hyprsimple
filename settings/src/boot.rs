//! Démarrage : thèmes Plymouth, état de Plymouth, trousseau. Les sessions et le gestionnaire de
//! connexion sont dans `login`, l'initramfs dans `initramfs`.
//! Les analyseurs sont purs (testés) ; seuls `list_plymouth`, `plymouth_state` et les actions
//! administrateur touchent au système.
use crate::initramfs::{self, Generator, HookState};
use crate::sysconf::{find_in_path, ini, read_conf_dir};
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
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("création du dossier impossible : {e}"))?;
    }
    std::fs::write(path, override_content()).map_err(|e| format!("écriture impossible : {e}"))
}

pub const PLYMOUTH_DIR: &str = "/usr/share/plymouth/themes";
pub const PLYMOUTH_CONF: &str = "/etc/plymouth/plymouthd.conf";
const MKINITCPIO_CONF: &str = "/etc/mkinitcpio.conf";
const MKINITCPIO_DROPINS: &str = "/etc/mkinitcpio.conf.d";

// ---------- droits administrateur : popup « hyprsimple-askpass » ----------

/// Programme de mot de passe : à côté de ce binaire s'il y est, sinon dans le PATH.
fn askpass_path() -> Option<PathBuf> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("hyprsimple-askpass")))
        .filter(|p| p.exists());
    beside.or_else(|| find_in_path("hyprsimple-askpass"))
}

/// Lance `sh -c <script> sh <args…>` en administrateur. La fenêtre de mot de passe de Hyprsimple
/// (`sudo -A` + `hyprsimple-askpass`) s'ouvre si un mot de passe est nécessaire ; à défaut de sudo
/// ou du popup, repli sur `pkexec` (qui exige un agent d'authentification dans la session).
/// `script` est un texte FIXE écrit dans ce fichier : jamais de valeur extérieure dedans, elles
/// passent en arguments (`$1`, `$2`…). `stdin` est transmis au script tel quel.
pub fn run_admin(
    reason: &str,
    script: &str,
    args: &[&str],
    stdin: Option<&str>,
) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut cmd;
    if let (Some(ap), Some(_)) = (askpass_path(), find_in_path("sudo")) {
        cmd = Command::new("sudo");
        cmd.args(["-A", "--", "sh", "-c", script, "sh"]);
        cmd.env("SUDO_ASKPASS", ap)
            .env("HYPRSIMPLE_ASKPASS_REASON", reason);
    } else if find_in_path("pkexec").is_some() {
        cmd = Command::new("pkexec");
        cmd.args(["sh", "-c", script, "sh"]);
    } else {
        return Err(
            "ni sudo (avec hyprsimple-askpass) ni pkexec : impossible de demander les droits"
                .into(),
        );
    }
    cmd.args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("lancement impossible : {e}"))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes()); // fermé en quittant la portée : le script voit la fin
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("attente impossible : {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let summary = failure_summary(&String::from_utf8_lossy(&out.stderr));
    Err(if summary.is_empty() {
        "refusé ou annulé".to_string()
    } else {
        format!("refusé ou échoué ({summary})")
    })
}

/// Ce qu'on montre d'un échec : les lignes d'erreur (au plus les deux dernières) puis la toute
/// dernière ligne. La dernière seule masque souvent la cause (un « WARNING » final qui vient
/// après le vrai « ERROR »).
fn failure_summary(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let is_err = |l: &str| {
        let u = l.to_uppercase();
        u.contains("ERROR") || u.contains("ERREUR")
    };
    let errors: Vec<&str> = lines.iter().copied().filter(|l| is_err(l)).collect();
    let mut shown: Vec<&str> = errors[errors.len().saturating_sub(2)..].to_vec();
    if let Some(last) = lines.last() {
        if !shown.contains(last) {
            shown.push(last);
        }
    }
    let text = shown.join(" · ");
    if text.chars().count() > 300 {
        text.chars().take(300).collect::<String>() + "…"
    } else {
        text
    }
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

#[derive(Debug, Clone, PartialEq)]
pub struct PlymouthState {
    pub installed: bool,
    pub theme: Option<String>,
    pub generator: Generator,
    pub hook: HookState,
    pub splash: bool,
    pub hint: &'static str,
    /// Pilotes graphiques en service que l'initramfs ne charge pas tôt (voir `initramfs`).
    pub kms_missing: Vec<String>,
}

/// Un mot entier est-il dans la ligne de commande du noyau ?
pub fn cmdline_has(cmdline: &str, word: &str) -> bool {
    cmdline.split_whitespace().any(|w| w == word)
}

/// Où ajouter « quiet splash » selon le chargeur de démarrage détecté (je ne le modifie pas moi-même).
pub fn bootloader_hint(exists: impl Fn(&str) -> bool) -> &'static str {
    if exists("/etc/default/grub") {
        "GRUB : ajoute « quiet splash » à GRUB_CMDLINE_LINUX_DEFAULT dans /etc/default/grub, puis : sudo grub-mkconfig -o /boot/grub/grub.cfg"
    } else if exists("/etc/default/limine") || exists("/usr/bin/limine-mkinitcpio") {
        // limine.conf est généré (et /boot n'est lisible que par root : je ne peux pas l'ouvrir ici).
        "Limine (CachyOS) : dans /etc/default/limine, ajoute « quiet splash » à KERNEL_CMDLINE[default] (par exemple KERNEL_CMDLINE[default]+=\" quiet splash\"), puis lance sudo limine-mkinitcpio (limine.conf est généré : une modification directe serait écrasée)."
    } else if exists("/boot/limine.conf")
        || exists("/boot/limine/limine.conf")
        || exists("/efi/limine.conf")
        || exists("/boot/EFI/limine/limine.conf")
    {
        "Limine : ajoute « quiet splash » à la ligne « cmdline » de ton entrée dans limine.conf (si un outil génère ce fichier, par exemple avec /etc/default/limine, modifie sa source, sinon elle sera réécrite)."
    } else if exists("/etc/kernel/cmdline") {
        "Image unifiée (UKI) : ajoute « quiet splash » à /etc/kernel/cmdline, puis régénère l'image (reconstruction de l'initramfs)."
    } else if exists("/boot/loader/entries")
        || exists("/efi/loader/entries")
        || exists("/boot/efi/loader/entries")
    {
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
    let mkinitcpio = std::fs::read_to_string(MKINITCPIO_CONF).ok();
    let generator =
        initramfs::detect_generator(mkinitcpio.is_some(), find_in_path("dracut").is_some());
    let (hook, kms_missing) = match &mkinitcpio {
        Some(main) => {
            let dropins = read_conf_dir(Path::new(MKINITCPIO_DROPINS));
            // Fichier principal puis annexes bout à bout : la dernière ligne l'emporte, comme pour mkinitcpio.
            let all = std::iter::once(main.as_str())
                .chain(dropins.iter().map(|(_, t)| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n");
            (
                initramfs::hooks_state(main, &dropins, &initramfs::hook_installed),
                initramfs::missing_kms_modules(&all, &initramfs::gpu_drivers()),
            )
        }
        None => (HookState::NotApplicable, Vec::new()),
    };
    let cmdline = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    PlymouthState {
        installed,
        theme,
        generator,
        hook,
        splash: cmdline_has(&cmdline, "splash"),
        hint: bootloader_hint(|p| Path::new(p).exists()),
        kms_missing,
    }
}

/// Texte de la carte « Plymouth : état » : ce qui est fait, ce qui manque.
pub fn plymouth_text(s: &PlymouthState) -> String {
    let mark = |ok: bool| if ok { "✓" } else { "✗" };
    let mut t = format!("{} Plymouth installé\n", mark(s.installed));
    t += &format!(
        "{} Thème par défaut : {}\n",
        mark(s.theme.is_some()),
        s.theme
            .as_deref()
            .unwrap_or("aucun choisi, Plymouth prendra son thème par défaut")
    );
    match &s.hook {
        HookState::Present => t += "✓ Hook plymouth dans l'initramfs (mkinitcpio)\n",
        HookState::Missing => t += "✗ Hook plymouth absent de /etc/mkinitcpio.conf (l'activation l'ajoute, avec copie de sauvegarde)\n",
        HookState::Wrong(why) => t += &format!("✗ Hook plymouth inadapté : {why} (l'activation le remplace, avec copie de sauvegarde)\n"),
        HookState::Manual(why) => t += &format!("! Hook plymouth à vérifier à la main : {why}\n"),
        HookState::NotApplicable => {
            t += if s.generator == Generator::Dracut {
                "✓ Initramfs par dracut : il inclut Plymouth tout seul\n"
            } else {
                "? Générateur d'initramfs non reconnu\n"
            }
        }
    }
    if s.generator == Generator::Both {
        t += "! mkinitcpio ET dracut sont installés : je ne sais pas lequel fabrique ton initramfs. Après « Activer Plymouth », vérifie : lsinitcpio /boot/initramfs-linux.img | grep plymouth (mkinitcpio) ou lsinitrd | grep plymouth (dracut)\n";
    }
    if !s.kms_missing.is_empty() {
        t += &format!(
            "? Pilote graphique {} absent de l'initramfs : si le thème ou la saisie du mot de passe s'affiche mal au démarrage, ajoute-le à MODULES= dans mkinitcpio.conf (wiki Arch « Plymouth »)\n",
            s.kms_missing.join(", ")
        );
    }
    t += &format!(
        "{} « splash » dans la ligne de commande du noyau (au démarrage actuel)",
        mark(s.splash)
    );
    if !s.splash {
        t += &format!(
            "\n   À faire à la main (chaque chargeur est différent ; redémarre ensuite) : {}",
            s.hint
        );
    }
    t
}

/// Script (texte fixe) : met le nouveau mkinitcpio.conf (reçu sur stdin) après copie de sauvegarde,
/// puis choisit le thème et reconstruit l'initramfs. Le fichier est écrit à côté PUIS déplacé :
/// une coupure en route ne laisse jamais un mkinitcpio.conf vide.
/// Script (texte fixe, jamais construit à partir d'une saisie) : écrit le nouveau mkinitcpio.conf
/// reçu sur l'entrée standard (`$2` = fichier), puis lance la reconstruction passée dans `$REBUILD`.
/// Si la reconstruction échoue, le fichier est remis comme avant : pas de configuration cassée
/// laissée en place pour la prochaine mise à jour du noyau.
const WRITE_CONF_AND_REBUILD: &str = r#"set -e
f="$2"
n="$f.hyprsimple.new"
prev="$f.hyprsimple.prev"
trap 'rm -f "$n"' EXIT
cat > "$n"
[ -s "$n" ]
grep -q '^HOOKS=' "$n"
[ -e "$f.hyprsimple.bak" ] || cp -a "$f" "$f.hyprsimple.bak"
cp -a "$f" "$prev"
mv "$n" "$f"
if REBUILD; then
    rm -f "$prev"
else
    mv "$prev" "$f"
    echo "ERREUR : reconstruction échouée, mkinitcpio.conf remis comme avant" >&2
    exit 1
fi"#;

/// Commande de reconstruction (`$1` = thème), une seule expression pour pouvoir servir de condition.
/// Avec `limine-mkinitcpio-hook` (CachyOS + Limine), la voie documentée est `limine-mkinitcpio` :
/// elle refait l'initramfs ET met à jour les entrées de démarrage (empreintes comprises).
fn rebuild_command(limine: bool) -> &'static str {
    if limine {
        "plymouth-set-default-theme \"$1\" && limine-mkinitcpio"
    } else {
        "plymouth-set-default-theme -R \"$1\""
    }
}

/// Script : choisit le thème et reconstruit l'initramfs (arguments : thème).
fn rebuild_script(limine: bool) -> String {
    rebuild_command(limine).to_string()
}

/// Script : met le nouveau mkinitcpio.conf en place puis reconstruit (arguments : thème, fichier).
fn write_conf_script(limine: bool) -> String {
    WRITE_CONF_AND_REBUILD.replace("REBUILD;", &format!("{};", rebuild_command(limine)))
}

fn uses_limine() -> bool {
    find_in_path("limine-mkinitcpio").is_some()
}

/// Choisit un thème. Si Plymouth est déjà prêt côté initramfs (hook présent, ou dracut), l'initramfs
/// est reconstruit dans la foulée (sans quoi le thème ne servirait pas au prochain démarrage) et on
/// renvoie `Ok(true)`. Sinon seul le thème est enregistré (`Ok(false)`) : « Activer Plymouth » fera le reste.
pub fn choose_plymouth(theme: &str) -> Result<bool, String> {
    if !valid_theme_id(theme) {
        return Err("nom de thème invalide".into());
    }
    let st = plymouth_state();
    if st.installed
        && matches!(st.hook, HookState::Present | HookState::NotApplicable)
        && st.generator.is_unambiguous()
    {
        run_admin(
            "Choisir le thème de l'écran de démarrage (Plymouth) et reconstruire l'initramfs, une minute environ.",
            &rebuild_script(uses_limine()),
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
    let reason =
        "Activer l'écran de démarrage (Plymouth) : reconstruire l'initramfs, une minute environ.";
    match st.hook {
        HookState::Manual(why) => Err(why),
        HookState::Missing | HookState::Wrong(_) => {
            let conf = std::fs::read_to_string("/etc/mkinitcpio.conf")
                .map_err(|e| format!("lecture de mkinitcpio.conf : {e}"))?;
            let new = initramfs::hooks_edit(&conf, &initramfs::hook_installed)?
                .ok_or("hook déjà présent")?;
            run_admin(
                reason,
                &write_conf_script(uses_limine()),
                &[theme, "/etc/mkinitcpio.conf"],
                Some(&new),
            )
        }
        HookState::Present | HookState::NotApplicable => {
            run_admin(reason, &rebuild_script(uses_limine()), &[theme], None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let off =
            format!("{head}org.freedesktop.portal.Desktop 812 xdg-desktop-por nix :1.5 - - -\n");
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
    fn kernel_cmdline_and_bootloader_hints() {
        assert!(cmdline_has("root=/dev/sda1 quiet splash rw", "splash"));
        assert!(!cmdline_has("root=/dev/sda1 nosplash=1 quiet", "splash"));
        assert!(bootloader_hint(|p| p == "/etc/default/grub").starts_with("GRUB"));
        assert!(bootloader_hint(|p| p == "/boot/loader/entries").starts_with("systemd-boot"));
        assert!(bootloader_hint(|p| p == "/boot/limine.conf").starts_with("Limine"));
        // CachyOS : /boot est illisible pour l'utilisateur, on reconnaît Limine par ses outils.
        assert!(
            bootloader_hint(|p| p == "/usr/bin/limine-mkinitcpio").contains("/etc/default/limine")
        );
        assert!(bootloader_hint(|p| p == "/etc/kernel/cmdline").starts_with("Image unifiée"));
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
            kms_missing: Vec::new(),
        };
        let t = plymouth_text(&st);
        assert!(t.contains("✓ Plymouth installé") && t.contains("✓ Thème par défaut : hyprsimple"));
        assert!(
            t.contains("✗ Hook plymouth absent") && t.contains("✗ « splash »") && t.contains("ICI")
        );
        let ok = PlymouthState {
            hook: HookState::Present,
            splash: true,
            ..st.clone()
        };
        assert!(!plymouth_text(&ok).contains('✗'));
        // Deux générateurs, pilote graphique à charger tôt : dit sans bloquer (pas de ✗).
        let both = PlymouthState {
            generator: Generator::Both,
            kms_missing: vec!["amdgpu".into()],
            ..ok
        };
        let t = plymouth_text(&both);
        assert!(t.contains("mkinitcpio ET dracut") && t.contains("amdgpu") && !t.contains('✗'));
    }

    #[test]
    fn admin_scripts_are_fixed_text() {
        // Aucune valeur extérieure n'est collée dans un script : seulement $1, $2.
        for limine in [false, true] {
            for s in [rebuild_script(limine), write_conf_script(limine)] {
                assert!(
                    !s.contains('{') && !s.contains("format") && !s.contains("REBUILD"),
                    "{s}"
                );
            }
        }
        // Limine : la commande documentée par CachyOS ; sinon celle de Plymouth. Dans les deux cas
        // une seule expression (elle sert de condition : un échec remet l'ancien fichier).
        assert!(
            rebuild_script(true).contains("&& limine-mkinitcpio")
                && !rebuild_script(true).contains(" -R ")
        );
        assert!(
            rebuild_script(false).contains("plymouth-set-default-theme -R")
                && !rebuild_script(false).contains("limine")
        );
        let w = write_conf_script(true);
        assert!(
            w.contains("if plymouth-set-default-theme \"$1\" && limine-mkinitcpio; then")
                && w.contains("mv \"$prev\" \"$f\"")
        );
    }

    /// Lance le vrai script (sh) avec de faux `plymouth-set-default-theme` / `limine-mkinitcpio`.
    fn run_write_conf(tag: &str, limine_ok: bool) -> (bool, String, bool) {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Command, Stdio};
        let d = std::env::temp_dir().join(format!("hs-wc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let fake = |name: &str, body: &str| {
            let p = d.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        fake("plymouth-set-default-theme", "exit 0");
        fake(
            "limine-mkinitcpio",
            if limine_ok {
                "exit 0"
            } else {
                "echo 'ERROR: Hook sd-plymouth cannot be found' >&2; exit 1"
            },
        );
        let conf = d.join("mkinitcpio.conf");
        std::fs::write(&conf, "HOOKS=(base udev)\n").unwrap();
        let mut c = Command::new("sh")
            .args([
                "-c",
                &write_conf_script(true),
                "sh",
                "theme",
                conf.to_str().unwrap(),
            ])
            .env("PATH", format!("{}:/usr/bin:/bin", d.display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin
            .take()
            .unwrap()
            .write_all(b"HOOKS=(base udev plymouth)\n")
            .unwrap();
        let out = c.wait_with_output().unwrap();
        let after = std::fs::read_to_string(&conf).unwrap();
        let bak = d.join("mkinitcpio.conf.hyprsimple.bak").exists();
        let _ = std::fs::remove_dir_all(&d);
        (out.status.success(), after, bak)
    }

    #[test]
    fn failed_rebuild_puts_the_old_config_back() {
        let (ok, after, bak) = run_write_conf("ok", true);
        assert!(ok && after == "HOOKS=(base udev plymouth)\n" && bak);
        let (ok, after, bak) = run_write_conf("ko", false);
        assert!(!ok, "la reconstruction a échoué : le script doit échouer");
        assert_eq!(
            after, "HOOKS=(base udev)\n",
            "l'ancien fichier doit revenir"
        );
        assert!(bak);
    }

    #[test]
    fn failure_shows_the_real_error_not_only_the_last_line() {
        // Le cas réel : le « ERROR » est suivi d'un « WARNING » final qui le masquait.
        let err = "  -> Running build hook: [sd-vconsole]\n==> ERROR: Hook 'sd-plymouth' cannot be found\n  -> Running build hook: [filesystems]\n==> WARNING: errors were encountered during the build.\n";
        let t = failure_summary(err);
        assert!(
            t.contains("Hook 'sd-plymouth' cannot be found") && t.contains("WARNING"),
            "{t}"
        );
        // Sans erreur nommée : la dernière ligne ; sans sortie : vide.
        assert_eq!(failure_summary("a\nb\n"), "b");
        assert_eq!(failure_summary(""), "");
        // Longueur bornée.
        assert!(failure_summary(&"x".repeat(1000)).chars().count() <= 301);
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
