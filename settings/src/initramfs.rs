//! Initramfs : ce que la configuration de mkinitcpio / dracut permet de dire sur Plymouth.
//! Tout ce qui décide est pur (texte en entrée) donc testé ; seule `gpu_drivers` lit la machine.
//!
//! Le hook s'appelle `plymouth`, avec ou sans le hook `systemd`. `sd-plymouth` et `plymouth-encrypt`
//! sont obsolètes : sur un système à jour (testé sur CachyOS) seuls `plymouth` et `plymouth-shutdown`
//! existent, et demander `sd-plymouth` fait échouer toute la construction (« Hook 'sd-plymouth'
//! cannot be found »). Les anciennes versions de la doc Arch disaient l'inverse.

/// Outil qui fabrique l'initramfs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Generator {
    Mkinitcpio,
    Dracut,
    /// Les deux sont installés : rien ne dit lequel sert (je ne devine pas).
    Both,
    Other,
}

/// `has_conf` : `/etc/mkinitcpio.conf` existe ; `has_dracut` : la commande `dracut` existe.
pub fn detect_generator(has_conf: bool, has_dracut: bool) -> Generator {
    match (has_conf, has_dracut) {
        (true, true) => Generator::Both,
        (true, false) => Generator::Mkinitcpio,
        (false, true) => Generator::Dracut,
        (false, false) => Generator::Other,
    }
}

impl Generator {
    /// Peut-on reconstruire l'initramfs sans hésiter sur l'outil à utiliser ?
    pub fn is_unambiguous(self) -> bool {
        matches!(self, Generator::Mkinitcpio | Generator::Dracut)
    }
}

/// Le hook `plymouth` est-il dans `HOOKS` de mkinitcpio ?
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookState {
    Present,
    Missing,
    /// Un hook obsolète (`sd-plymouth`) est là : il faut `plymouth`. Corrigeable sur place.
    Wrong(String),
    /// Cas que je n'automatise pas (disque chiffré, format inhabituel, ordre faux) : à faire à la main.
    Manual(String),
    NotApplicable,
}

/// Une affectation `NOM=(a b c)` (ou entre guillemets) sur une seule ligne.
struct Assign {
    /// Numéro de la ligne dans le texte.
    line: usize,
    open: char,
    close: char,
}

fn find_assign(lines: &[&str], name: &str) -> Option<usize> {
    let prefix = format!("{name}=");
    lines.iter().rposition(|l| l.trim_start().starts_with(&prefix))
}

/// Les mots d'une ligne `NOM=(…)` ; `None` si la forme n'est pas celle d'une ligne unique.
fn parse_assign<'a>(lines: &[&'a str], name: &str) -> Result<Option<(Assign, Vec<&'a str>)>, String> {
    let Some(idx) = find_assign(lines, name) else {
        return Ok(None);
    };
    let body = lines[idx].trim_start().strip_prefix(name).and_then(|b| b.strip_prefix('=')).unwrap_or("").trim();
    let (open, close) = match body.chars().next() {
        Some('(') => ('(', ')'),
        Some('"') => ('"', '"'),
        Some('\'') => ('\'', '\''),
        _ => return Err(format!("ligne {name}= de forme inhabituelle")),
    };
    let inner = body[1..]
        .strip_suffix(close)
        .or_else(|| body[1..].split(close).next())
        .filter(|_| body[1..].contains(close))
        .ok_or_else(|| format!("{name}= sur plusieurs lignes ou de forme inhabituelle"))?;
    Ok(Some((Assign { line: idx, open, close }, inner.split_whitespace().collect())))
}

/// Un ordre que la doc Arch déconseille : `plymouth` doit venir après `udev`.
fn hooks_problem(tokens: &[&str]) -> Option<String> {
    let pos = |n: &str| tokens.iter().position(|t| *t == n);
    for hook in ["plymouth", "plymouth-encrypt"] {
        if let (Some(h), Some(u)) = (pos(hook), pos("udev")) {
            if h < u {
                return Some(format!("« {hook} » doit venir après « udev » dans HOOKS"));
            }
        }
    }
    None
}

/// Hooks Plymouth obsolètes encore présents (qui n'existent plus sur un système à jour).
fn has_deprecated(tokens: &[&str]) -> bool {
    tokens.contains(&"sd-plymouth")
}

/// Calcule le nouveau `mkinitcpio.conf` avec le hook Plymouth au bon endroit.
/// `Ok(None)` : déjà en place et bien placé. `Err` : cas non automatisé (message pour l'utilisateur).
/// Ajout : `plymouth` juste après `systemd` (ou après `udev` sans systemd). `sd-plymouth` est remplacé
/// sur place par `plymouth`. Disque chiffré ou ZFS : ordre délicat, donc refus d'ajouter.
pub fn hooks_edit(conf: &str) -> Result<Option<String>, String> {
    let lines: Vec<&str> = conf.lines().collect();
    let Some((a, mut tokens)) = parse_assign(&lines, "HOOKS")? else {
        return Err("aucune ligne HOOKS= dans mkinitcpio.conf".into());
    };
    if tokens.contains(&"plymouth-encrypt") {
        return Err("« plymouth-encrypt » est obsolète : la doc demande « encrypt » et « plymouth » séparés, à faire à la main (wiki Arch « Plymouth »)".into());
    }
    if has_deprecated(&tokens) {
        // Même place, bon nom ; si « plymouth » y était déjà, on ne le double pas.
        let had = tokens.contains(&"plymouth");
        tokens = tokens.into_iter().filter(|t| !(had && *t == "sd-plymouth")).map(|t| if t == "sd-plymouth" { "plymouth" } else { t }).collect();
        if let Some(p) = hooks_problem(&tokens) {
            return Err(p);
        }
        return Ok(Some(render_hooks(conf, &lines, &a, &tokens)));
    }
    if tokens.contains(&"plymouth") {
        return hooks_problem(&tokens).map_or(Ok(None), Err);
    }
    if tokens.iter().any(|t| matches!(*t, "encrypt" | "sd-encrypt" | "zfs")) {
        return Err("disque chiffré ou ZFS : l'ordre des hooks est délicat, je ne le modifie pas (voir le wiki Arch « Plymouth »)".into());
    }
    let after = if tokens.contains(&"systemd") { "systemd" } else { "udev" };
    let Some(pos) = tokens.iter().position(|t| *t == after) else {
        return Err(format!("pas de hook « {after} » dans HOOKS : je ne devine pas où placer Plymouth"));
    };
    tokens.insert(pos + 1, "plymouth");
    Ok(Some(render_hooks(conf, &lines, &a, &tokens)))
}

/// Le texte de `conf` avec la ligne HOOKS réécrite (tout le reste est conservé tel quel).
fn render_hooks(conf: &str, lines: &[&str], a: &Assign, tokens: &[&str]) -> String {
    let mut out = lines[..a.line].join("\n");
    if a.line > 0 {
        out.push('\n');
    }
    out.push_str(&format!("HOOKS={}{}{}", a.open, tokens.join(" "), a.close));
    for l in &lines[a.line + 1..] {
        out.push('\n');
        out.push_str(l);
    }
    if conf.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn has_plymouth_hook(conf: &str) -> bool {
    let lines: Vec<&str> = conf.lines().collect();
    matches!(parse_assign(&lines, "HOOKS"), Ok(Some((_, t))) if t.iter().any(|h| matches!(*h, "plymouth" | "sd-plymouth" | "plymouth-encrypt")))
}

/// État du hook en tenant compte de `/etc/mkinitcpio.conf.d/*.conf` : mkinitcpio lit le fichier
/// principal puis ces fichiers par ordre alphabétique, et la dernière ligne `HOOKS=` l'emporte.
/// `dropins` : (nom, contenu), déjà triés. Un `HOOKS=` dans un fichier annexe n'est jamais modifié
/// automatiquement (le fichier principal ne servirait à rien).
pub fn hooks_state(main: &str, dropins: &[(String, String)]) -> HookState {
    let defines_hooks = |t: &str| find_assign(&t.lines().collect::<Vec<_>>(), "HOOKS").is_some();
    if let Some((name, text)) = dropins.iter().rev().find(|(_, t)| defines_hooks(t)) {
        return match hooks_edit(text) {
            Ok(None) => HookState::Present,
            Ok(Some(_)) if has_plymouth_hook(text) => HookState::Manual(format!(
                "{name} : « sd-plymouth » n'existe plus, remplace-le par « plymouth » dans HOOKS"
            )),
            Ok(Some(_)) => HookState::Manual(format!(
                "HOOKS est défini dans /etc/mkinitcpio.conf.d/{name} (et pas dans mkinitcpio.conf) : ajoute-y le hook « plymouth » toi-même"
            )),
            Err(e) => HookState::Manual(format!("{name} : {e}")),
        };
    }
    match hooks_edit(main) {
        Ok(None) => HookState::Present,
        Ok(Some(_)) if has_plymouth_hook(main) => {
            HookState::Wrong("« sd-plymouth » n'existe plus (la construction de l'initramfs échouerait) : le hook s'appelle « plymouth »".into())
        }
        Ok(Some(_)) => HookState::Missing,
        Err(e) => HookState::Manual(e),
    }
}

/// Pilotes graphiques chargés par le noyau qui manquent à l'initramfs. Rien à dire si le hook `kms`
/// est dans HOOKS (il embarque les pilotes tout seul), ou si MODULES est écrit sur plusieurs lignes
/// (je ne devine pas). `conf` : fichier principal puis annexes, bout à bout (la dernière ligne gagne).
pub fn missing_kms_modules(conf: &str, drivers: &[String]) -> Vec<String> {
    let lines: Vec<&str> = conf.lines().collect();
    if let Ok(Some((_, hooks))) = parse_assign(&lines, "HOOKS") {
        if hooks.contains(&"kms") {
            return Vec::new();
        }
    }
    let modules = match parse_assign(&lines, "MODULES") {
        Ok(Some((_, m))) => m,
        Ok(None) => Vec::new(),
        Err(_) => return Vec::new(),
    };
    drivers.iter().filter(|d| !modules.contains(&d.as_str())).cloned().collect()
}

/// Pilotes de cartes graphiques en service (`/sys/class/drm/cardN/device/driver`), sans doublon.
pub fn gpu_drivers() -> Vec<String> {
    const KNOWN: [&str; 6] = ["amdgpu", "radeon", "i915", "xe", "nouveau", "nvidia"];
    let mut out: Vec<String> = Vec::new();
    let Ok(rd) = std::fs::read_dir("/sys/class/drm") else {
        return out;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // « card0 », pas « card0-DP-1 » (sorties) ni « renderD128 ».
        if !name.strip_prefix("card").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        let drv = std::fs::read_link(e.path().join("device/driver"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        if let Some(d) = drv.filter(|d| KNOWN.contains(&d.as_str())) {
            if !out.contains(&d) {
                out.push(d);
            }
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_goes_after_udev_or_systemd_and_never_into_encrypted_setups() {
        let base = "# conf\nMODULES=()\nHOOKS=(base udev autodetect modconf block filesystems fsck)\nCOMPRESSION=\"zstd\"\n";
        let out = hooks_edit(base).unwrap().unwrap();
        assert!(out.contains("HOOKS=(base udev plymouth autodetect modconf block filesystems fsck)\n"));
        assert!(out.starts_with("# conf\nMODULES=()\n") && out.ends_with("COMPRESSION=\"zstd\"\n"));
        assert_eq!(out.lines().count(), base.lines().count());
        // Déjà là : rien à faire (idempotent).
        assert_eq!(hooks_edit(&out).unwrap(), None);
        // Hook systemd : le même hook « plymouth », placé après systemd (« sd-plymouth » n'existe plus).
        let sd = hooks_edit("HOOKS=(base systemd autodetect block filesystems)\n").unwrap().unwrap();
        assert!(sd.contains("HOOKS=(base systemd plymouth autodetect block filesystems)"));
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
    fn badly_placed_plymouth_hook_is_reported_not_accepted() {
        // Bien placé, avec ou sans systemd : rien à signaler (c'est la ligne d'un CachyOS à jour).
        assert_eq!(hooks_edit("HOOKS=(base udev plymouth block)\n"), Ok(None));
        assert_eq!(hooks_edit("HOOKS=(base systemd sd-vconsole plymouth filesystems)\n"), Ok(None));
        // Avant udev, ou « plymouth-encrypt » (obsolète) : rien d'automatique.
        for bad in [
            "HOOKS=(base plymouth udev block)\n",
            "HOOKS=(plymouth-encrypt base udev block)\n",
            "HOOKS=(base udev plymouth-encrypt block)\n",
        ] {
            assert!(hooks_edit(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn obsolete_sd_plymouth_is_replaced_in_place() {
        // La ligne que mon ancienne version avait écrite : « sd-plymouth » n'existe pas, la
        // construction échouait. Retour au même endroit avec le bon nom, le reste intact.
        let conf = "# x\nHOOKS=(base systemd autodetect microcode kms modconf block keyboard sd-vconsole sd-plymouth filesystems fsck)\nCOMPRESSION=\"zstd\"\n";
        let out = hooks_edit(conf).unwrap().unwrap();
        assert!(out.contains("HOOKS=(base systemd autodetect microcode kms modconf block keyboard sd-vconsole plymouth filesystems fsck)\n"));
        assert!(out.starts_with("# x\n") && out.ends_with("COMPRESSION=\"zstd\"\n"));
        // Idempotent : une fois corrigé, plus rien à faire ; et la ligne saine n'est pas « inadaptée ».
        assert_eq!(hooks_edit(&out), Ok(None));
        assert_eq!(hooks_state(&out, &[]), HookState::Present);
        assert!(matches!(hooks_state(conf, &[]), HookState::Wrong(m) if m.contains("n'existe plus")));
        // « plymouth » déjà là en plus : pas de doublon.
        let dup = hooks_edit("HOOKS=(base systemd sd-plymouth plymouth block)\n").unwrap().unwrap();
        assert!(dup.contains("HOOKS=(base systemd plymouth block)"));
        // Dans un fichier annexe : jamais modifié automatiquement.
        let d = [("10.conf".to_string(), "HOOKS=(base systemd sd-plymouth)\n".to_string())];
        assert!(matches!(hooks_state("HOOKS=(base udev)\n", &d), HookState::Manual(m) if m.contains("10.conf")));
    }

    #[test]
    fn hooks_in_a_dropin_win_over_the_main_file() {
        let main = "HOOKS=(base udev autodetect)\n";
        let drop = |n: &str, t: &str| (n.to_string(), t.to_string());
        assert_eq!(hooks_state(main, &[]), HookState::Missing);
        // Le fichier annexe a déjà le hook : présent, même si le principal ne l'a pas.
        let with = [drop("10-hooks.conf", "HOOKS=(base udev plymouth)\n")];
        assert_eq!(hooks_state(main, &with), HookState::Present);
        // Le fichier annexe redéfinit HOOKS sans Plymouth : je ne touche pas au fichier principal.
        let without = [drop("10-hooks.conf", "HOOKS=(base udev)\n")];
        assert!(matches!(hooks_state("HOOKS=(base udev plymouth)\n", &without), HookState::Manual(m) if m.contains("10-hooks.conf")));
        // Plusieurs annexes : la dernière qui définit HOOKS décide ; les autres fichiers sont ignorés.
        let two = [drop("10-a.conf", "HOOKS=(base udev)\n"), drop("20-b.conf", "HOOKS=(base udev plymouth)\n"), drop("30-c.conf", "MODULES=(amdgpu)\n")];
        assert_eq!(hooks_state(main, &two), HookState::Present);
    }

    #[test]
    fn generator_is_not_guessed_when_both_exist() {
        assert_eq!(detect_generator(true, false), Generator::Mkinitcpio);
        assert_eq!(detect_generator(false, true), Generator::Dracut);
        assert_eq!(detect_generator(true, true), Generator::Both);
        assert_eq!(detect_generator(false, false), Generator::Other);
        assert!(Generator::Dracut.is_unambiguous() && !Generator::Both.is_unambiguous() && !Generator::Other.is_unambiguous());
    }

    #[test]
    fn early_graphics_driver_is_only_asked_when_nothing_else_loads_it() {
        let d = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let no_kms = "MODULES=()\nHOOKS=(base udev autodetect modconf block filesystems)\n";
        assert_eq!(missing_kms_modules(no_kms, &d(&["amdgpu"])), d(&["amdgpu"]));
        // Hook kms : il embarque les pilotes.
        assert!(missing_kms_modules("HOOKS=(base udev autodetect kms block)\n", &d(&["amdgpu"])).is_empty());
        // Pilote déjà dans MODULES (annexe bout à bout : la dernière ligne gagne).
        assert!(missing_kms_modules("MODULES=(amdgpu)\nHOOKS=(base udev)\n", &d(&["amdgpu"])).is_empty());
        let both = "MODULES=()\nHOOKS=(base udev)\nMODULES=(i915)\n";
        assert_eq!(missing_kms_modules(both, &d(&["amdgpu", "i915"])), d(&["amdgpu"]));
        // MODULES sur plusieurs lignes : je ne devine pas.
        assert!(missing_kms_modules("MODULES=(\n amdgpu\n)\nHOOKS=(base udev)\n", &d(&["amdgpu"])).is_empty());
    }
}
