//! Écran de connexion : quel gestionnaire (SDDM, GDM, greetd, Ly…) démarre, lesquels sont installés,
//! quelles sessions il propose, et ce qui peut le rendre incohérent avec Hyprsimple.
//! Plusieurs gestionnaires peuvent être installés ; un seul démarre : celui vers lequel pointe
//! `/etc/systemd/system/display-manager.service` (doc systemd.special et wiki Arch « Display manager »).
//! Les décisions sont pures (texte en entrée, testées) ; `login_state` et `sessions` lisent la machine.
use crate::sysconf::{find_in_path, ini, read_conf_dir};
use std::path::{Path, PathBuf};

/// Un gestionnaire de connexion que je sais reconnaître.
#[derive(Debug, PartialEq, Eq)]
pub struct Known {
    /// Nom de l'unité systemd, sans `.service`, `@…` ni `-plymouth`.
    pub id: &'static str,
    pub name: &'static str,
    /// Fichier de `/etc/pam.d` où le déverrouillage du trousseau se branche (GDM le fait seul).
    pub pam: Option<&'static str>,
}

pub const KNOWN: [Known; 6] = [
    Known {
        id: "sddm",
        name: "SDDM",
        pam: Some("sddm"),
    },
    Known {
        id: "gdm",
        name: "GDM",
        pam: None,
    },
    Known {
        id: "lightdm",
        name: "LightDM",
        pam: Some("lightdm"),
    },
    Known {
        id: "greetd",
        name: "greetd",
        pam: Some("greetd"),
    },
    Known {
        id: "ly",
        name: "Ly",
        pam: Some("ly"),
    },
    Known {
        id: "lxdm",
        name: "LXDM",
        pam: Some("lxdm"),
    },
];

/// Gestionnaire correspondant à un nom d'unité : `sddm.service`, `ly@tty2.service` (modèle) ou
/// `sddm-plymouth.service` (variante qui évite le scintillement) donnent tous le leur.
pub fn known_from_unit(unit: &str) -> Option<&'static Known> {
    let stem = unit.strip_suffix(".service").unwrap_or(unit);
    let stem = stem.split('@').next().unwrap_or(stem);
    let stem = stem.strip_suffix("-plymouth").unwrap_or(stem);
    KNOWN.iter().find(|k| k.id == stem)
}

fn is_plymouth_variant(unit: &str) -> bool {
    unit.strip_suffix(".service")
        .unwrap_or(unit)
        .ends_with("-plymouth")
}

/// Ce qui, dans la configuration de SDDM, change ce qu'on voit à la connexion.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SddmCfg {
    pub autologin_user: String,
    pub autologin_session: String,
    pub wayland_dirs: Vec<String>,
}

/// Fichiers de configuration dans l'ordre de lecture de SDDM : le dernier qui définit une clé gagne
/// (`/usr/lib/sddm/sddm.conf.d`, puis `/etc/sddm.conf.d`, puis `/etc/sddm.conf`; page man sddm.conf).
pub fn parse_sddm(texts: &[&str]) -> SddmCfg {
    let last = |section: &str, key: &str| {
        texts
            .iter()
            .rev()
            .find_map(|t| ini(t, section, key))
            .unwrap_or_default()
    };
    let wayland_dirs = last("Wayland", "SessionDir")
        .split(',')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(String::from)
        .collect();
    SddmCfg {
        autologin_user: last("Autologin", "User"),
        autologin_session: last("Autologin", "Session"),
        wayland_dirs,
    }
}

fn read_sddm() -> SddmCfg {
    let mut texts: Vec<String> = Vec::new();
    for dir in ["/usr/lib/sddm/sddm.conf.d", "/etc/sddm.conf.d"] {
        texts.extend(read_conf_dir(Path::new(dir)).into_iter().map(|(_, t)| t));
    }
    texts.extend(std::fs::read_to_string("/etc/sddm.conf").ok());
    parse_sddm(&texts.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Dossiers de sessions Wayland que ce gestionnaire lit (Hyprsimple est 100 % Wayland : les
/// sessions X11 ne sont pas listées). Valeurs par défaut de la doc : SDDM lit `/usr/local/share`
/// puis `/usr/share` (réglable par `SessionDir`), Ly ajoute `/etc/ly/custom-sessions`.
pub fn session_dirs(dm: Option<&Known>, sddm: &SddmCfg) -> Vec<(PathBuf, &'static str)> {
    let wayland = |dirs: Vec<PathBuf>| dirs.into_iter().map(|d| (d, "Wayland")).collect::<Vec<_>>();
    match dm.map(|k| k.id) {
        Some("sddm") if !sddm.wayland_dirs.is_empty() => {
            wayland(sddm.wayland_dirs.iter().map(PathBuf::from).collect())
        }
        Some("sddm") => wayland(vec![
            "/usr/local/share/wayland-sessions".into(),
            "/usr/share/wayland-sessions".into(),
        ]),
        Some("ly") => {
            let mut v = wayland(vec!["/usr/share/wayland-sessions".into()]);
            v.push((PathBuf::from("/etc/ly/custom-sessions"), "Ly"));
            v
        }
        _ => wayland(vec!["/usr/share/wayland-sessions".into()]),
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Session {
    pub name: String,
    pub comment: String,
    pub exec: String,
    pub kind: &'static str,
    /// Nom du fichier `.desktop` (ce que SDDM écrit dans `Session=`).
    pub file: String,
    /// `TryExec` : programme qui doit exister pour que la session soit proposée.
    pub try_exec: Option<String>,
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
        file: String::new(),
        try_exec: get("TryExec").filter(|t| !t.is_empty()),
    })
}

/// Sessions des dossiers donnés. Un même nom de fichier dans plusieurs dossiers ne compte qu'une
/// fois (le premier dossier gagne) ; une session dont le `TryExec` n'existe pas est écartée,
/// comme les gestionnaires le font. `exists` : ce programme est-il installé ?
pub fn list_sessions(
    dirs: &[(PathBuf, &'static str)],
    exists: impl Fn(&str) -> bool,
) -> Vec<Session> {
    let mut out: Vec<Session> = Vec::new();
    for (dir, kind) in dirs {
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
            let file = f
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if out.iter().any(|s| s.file == file) {
                continue;
            }
            if let Some(mut s) = std::fs::read_to_string(&f)
                .ok()
                .and_then(|t| parse_session(&t, kind))
            {
                if s.try_exec.as_deref().is_some_and(|t| !exists(t)) {
                    continue;
                }
                s.file = file;
                out.push(s);
            }
        }
    }
    out
}

fn program_exists(name: &str) -> bool {
    if name.starts_with('/') {
        Path::new(name).exists()
    } else {
        find_in_path(name).is_some()
    }
}

/// Ce que la machine dit de l'écran de connexion.
#[derive(Debug, Default)]
pub struct LoginState {
    /// Nom de l'unité derrière `display-manager.service`, s'il y en a une.
    pub unit: Option<String>,
    pub active: Option<&'static Known>,
    pub installed: Vec<&'static Known>,
    pub sddm: SddmCfg,
    /// Gestionnaires dont le fichier PAM contient déjà le déverrouillage du trousseau.
    pub keyring_in: Vec<&'static Known>,
}

fn unit_installed(id: &str) -> bool {
    ["/usr/lib/systemd/system", "/etc/systemd/system"]
        .iter()
        .any(|d| {
            ["", "@"]
                .iter()
                .any(|at| Path::new(d).join(format!("{id}{at}.service")).exists())
        })
}

pub fn login_state() -> LoginState {
    let unit = std::fs::read_link("/etc/systemd/system/display-manager.service")
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
    let keyring_in = KNOWN
        .iter()
        .filter(|k| {
            k.pam.is_some_and(|p| {
                std::fs::read_to_string(Path::new("/etc/pam.d").join(p))
                    .is_ok_and(|t| t.contains("pam_gnome_keyring"))
            })
        })
        .collect();
    let active = unit.as_deref().and_then(known_from_unit);
    LoginState {
        unit,
        active,
        installed: KNOWN.iter().filter(|k| unit_installed(k.id)).collect(),
        // La configuration de SDDM ne compte que si c'est lui qui démarre.
        sddm: if active.is_some_and(|k| k.id == "sddm") {
            read_sddm()
        } else {
            SddmCfg::default()
        },
        keyring_in,
    }
}

/// Sessions que l'écran de connexion actif propose, d'après ses propres dossiers.
pub fn sessions(st: &LoginState) -> Vec<Session> {
    list_sessions(&session_dirs(st.active, &st.sddm), program_exists)
}

/// Le déverrouillage du trousseau est branché sur un autre gestionnaire que celui qui démarre :
/// il ne servirait plus à rien (le trousseau redemanderait son mot de passe).
fn keyring_mismatch(active: Option<&Known>, keyring_in: &[&Known]) -> Option<String> {
    let active = active?;
    active.pam?;
    if keyring_in.is_empty() || keyring_in.contains(&active) {
        return None;
    }
    let names: Vec<&str> = keyring_in.iter().map(|k| k.name).collect();
    Some(format!(
        "! Trousseau : le déverrouillage automatique est branché sur {} mais {} est le gestionnaire actif : relance ./install-keyring-unlock.sh (et --undo pour nettoyer l'ancien)",
        names.join(", "),
        active.name
    ))
}

/// Texte de la carte « Gestionnaire de connexion » : ce qui tourne, ce qui peut surprendre.
pub fn login_text(st: &LoginState) -> String {
    let mut t = match (&st.unit, st.active) {
        (None, _) => "✗ Aucun gestionnaire de connexion activé (display-manager.service absent) : démarrage en console, ou lancé autrement".to_string(),
        (Some(u), Some(k)) => format!("✓ Gestionnaire actif : {} ({u})", k.name),
        (Some(u), None) => format!("? Gestionnaire actif : {u} (non reconnu : sessions cherchées aux emplacements habituels)"),
    };
    if st.unit.as_deref().is_some_and(is_plymouth_variant) {
        t += "\n  Variante « -plymouth » de l'unité : elle laisse Plymouth finir avant l'écran de connexion (pas de scintillement).";
    }
    let others: Vec<&str> = st
        .installed
        .iter()
        .filter(|k| Some(**k) != st.active)
        .map(|k| k.name)
        .collect();
    if !others.is_empty() {
        t += &format!(
            "\n  Installés mais inactifs : {}. Un seul démarre ; pour en changer (droits administrateur) : systemctl disable <ancien>, puis systemctl enable --force <nouveau>.",
            others.join(", ")
        );
    }
    if st.active.is_some_and(|k| k.id == "sddm") && !st.sddm.autologin_session.is_empty() {
        let who = if st.sddm.autologin_user.is_empty() {
            String::new()
        } else {
            format!(" pour « {} »", st.sddm.autologin_user)
        };
        t += &format!(
            "\n! Connexion automatique SDDM{who} : session « {} ». L'écran de choix est sauté ; pour entrer dans Hyprland, change Session= dans /etc/sddm.conf.d/ (ou /etc/sddm.conf).",
            st.sddm.autologin_session
        );
    }
    if let Some(m) = keyring_mismatch(st.active, &st.keyring_in) {
        t += &format!("\n{m}");
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hs-login-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn unit_names_map_to_their_display_manager() {
        for u in [
            "sddm.service",
            "sddm",
            "sddm-plymouth.service",
            "ly@tty2.service",
            "ly@.service",
        ] {
            assert!(known_from_unit(u).is_some(), "{u}");
        }
        assert_eq!(known_from_unit("ly@tty2.service").unwrap().id, "ly");
        assert_eq!(known_from_unit("gdm-plymouth.service").unwrap().id, "gdm");
        assert!(known_from_unit("plasmalogin.service").is_none());
        assert!(
            is_plymouth_variant("sddm-plymouth.service") && !is_plymouth_variant("sddm.service")
        );
    }

    #[test]
    fn sddm_config_files_are_merged_last_wins() {
        let lib = "[Autologin]\nUser=a\nSession=plasma.desktop\n[Wayland]\nSessionDir=/x\n";
        let etc = "[Autologin]\nSession=hyprland.desktop\n";
        let c = parse_sddm(&[lib, etc]);
        assert_eq!(c.autologin_user, "a");
        assert_eq!(c.autologin_session, "hyprland.desktop");
        assert_eq!(c.wayland_dirs, ["/x"]);
        let c = parse_sddm(&["[Wayland]\nSessionDir=/a, /b\n[X11]\nSessionDir=/z\n"]);
        assert_eq!(c.wayland_dirs, ["/a", "/b"]);
        assert_eq!(parse_sddm(&[]), SddmCfg::default());
    }

    #[test]
    fn each_display_manager_reads_its_own_session_folders() {
        let sddm = KNOWN.iter().find(|k| k.id == "sddm");
        let d = session_dirs(sddm, &SddmCfg::default());
        assert!(d
            .iter()
            .any(|(p, k)| p == Path::new("/usr/local/share/wayland-sessions") && *k == "Wayland"));
        // Jamais de dossier X11.
        assert!(d
            .iter()
            .all(|(p, _)| !p.to_string_lossy().contains("xsessions")));
        // SessionDir de SDDM remplace les valeurs par défaut.
        let cfg = SddmCfg {
            wayland_dirs: vec!["/srv/ws".into()],
            ..SddmCfg::default()
        };
        let d = session_dirs(sddm, &cfg);
        assert!(
            d.iter().any(|(p, _)| p == Path::new("/srv/ws"))
                && !d
                    .iter()
                    .any(|(p, _)| p == Path::new("/usr/share/wayland-sessions"))
        );
        let ly = session_dirs(KNOWN.iter().find(|k| k.id == "ly"), &SddmCfg::default());
        assert!(ly
            .iter()
            .any(|(p, k)| p == Path::new("/etc/ly/custom-sessions") && *k == "Ly"));
        assert_eq!(session_dirs(None, &SddmCfg::default()).len(), 1);
    }

    #[test]
    fn session_files() {
        let t = "[Desktop Entry]\nName=Hyprland\nComment=An independent tiling Wayland compositor\nExec=Hyprland\nType=Application\n";
        let s = parse_session(t, "Wayland").unwrap();
        assert_eq!((s.name.as_str(), s.exec.as_str()), ("Hyprland", "Hyprland"));
        assert!(s.try_exec.is_none());
        assert!(parse_session("[Desktop Entry]\nName=X\nNoDisplay=true\n", "Wayland").is_none());
        assert!(parse_session("rien", "Wayland").is_none());
    }

    #[test]
    fn listing_dedupes_by_file_and_drops_missing_programs() {
        let a = tmp("a");
        let b = tmp("b");
        let w = |d: &PathBuf, f: &str, body: &str| std::fs::write(d.join(f), body).unwrap();
        w(
            &a,
            "hyprland.desktop",
            "[Desktop Entry]\nName=Hyprland\nExec=Hyprland\n",
        );
        w(
            &a,
            "gone.desktop",
            "[Desktop Entry]\nName=Gone\nExec=gone\nTryExec=absent-prog\n",
        );
        w(
            &a,
            "hidden.desktop",
            "[Desktop Entry]\nName=H\nNoDisplay=true\n",
        );
        w(
            &b,
            "hyprland.desktop",
            "[Desktop Entry]\nName=Autre\nExec=x\n",
        );
        w(
            &b,
            "plasma.desktop",
            "[Desktop Entry]\nName=Plasma\nExec=startplasma\nTryExec=present-prog\n",
        );
        let dirs = [
            (a.clone(), "Wayland"),
            (b.clone(), "Wayland"),
            (PathBuf::from("/inexistant"), "Wayland"),
        ];
        let l = list_sessions(&dirs, |p| p == "present-prog");
        let names: Vec<(&str, &str)> = l.iter().map(|s| (s.name.as_str(), s.kind)).collect();
        assert_eq!(names, [("Hyprland", "Wayland"), ("Plasma", "Wayland")]);
        assert_eq!(l[0].file, "hyprland.desktop");
        let _ = (std::fs::remove_dir_all(a), std::fs::remove_dir_all(b));
    }

    fn state(
        unit: Option<&str>,
        installed: &[&str],
        keyring: &[&str],
        sddm: SddmCfg,
    ) -> LoginState {
        let k = |id: &str| KNOWN.iter().find(|k| k.id == id).unwrap();
        LoginState {
            unit: unit.map(String::from),
            active: unit.and_then(known_from_unit),
            installed: installed.iter().map(|i| k(i)).collect(),
            sddm,
            keyring_in: keyring.iter().map(|i| k(i)).collect(),
        }
    }

    #[test]
    fn card_text_flags_what_can_surprise() {
        let ok = login_text(&state(
            Some("sddm.service"),
            &["sddm"],
            &["sddm"],
            SddmCfg::default(),
        ));
        assert_eq!(ok, "✓ Gestionnaire actif : SDDM (sddm.service)");
        assert!(login_text(&state(None, &[], &[], SddmCfg::default())).starts_with('✗'));
        assert!(login_text(&state(
            Some("plasmalogin.service"),
            &[],
            &[],
            SddmCfg::default()
        ))
        .starts_with('?'));
        // Plusieurs installés, un seul actif ; variante Plymouth.
        let t = login_text(&state(
            Some("sddm-plymouth.service"),
            &["sddm", "gdm", "greetd"],
            &[],
            SddmCfg::default(),
        ));
        assert!(t.contains("Installés mais inactifs : GDM, greetd") && t.contains("-plymouth"));
        // Connexion automatique : seulement si SDDM est bien celui qui démarre.
        let cfg = || SddmCfg {
            autologin_user: "nix".into(),
            autologin_session: "plasma.desktop".into(),
            ..SddmCfg::default()
        };
        let t = login_text(&state(Some("sddm.service"), &["sddm"], &[], cfg()));
        assert!(t.contains("Connexion automatique SDDM pour « nix » : session « plasma.desktop »"));
        assert!(
            !login_text(&state(Some("gdm.service"), &["gdm"], &[], cfg())).contains("automatique")
        );
    }

    #[test]
    fn keyring_lines_on_another_login_manager_are_reported() {
        let t = login_text(&state(
            Some("greetd.service"),
            &["sddm", "greetd"],
            &["sddm"],
            SddmCfg::default(),
        ));
        assert!(t.contains("branché sur SDDM mais greetd est le gestionnaire actif"));
        // Bon gestionnaire, aucun gestionnaire configuré, ou GDM (se débrouille seul) : silence.
        for (u, k) in [("sddm.service", "sddm"), ("sddm.service", "")] {
            let ks: Vec<&str> = if k.is_empty() { vec![] } else { vec![k] };
            assert!(
                !login_text(&state(Some(u), &["sddm"], &ks, SddmCfg::default()))
                    .contains("Trousseau")
            );
        }
        assert!(!login_text(&state(
            Some("gdm.service"),
            &["gdm", "sddm"],
            &["sddm"],
            SddmCfg::default()
        ))
        .contains("Trousseau"));
    }
}
