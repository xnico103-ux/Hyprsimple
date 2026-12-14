//! Initramfs : ce que la configuration de mkinitcpio / dracut permet de dire sur Plymouth.
//! Tout ce qui décide est pur (texte en entrée) donc testé ; seule `gpu_drivers` lit la machine.
//!
//!
//! Quel hook Plymouth ? Je ne le décide pas d'après une doc qui vieillit : je regarde ce que le
//! système fournit (`/usr/lib/initcpio/install/<hook>`). Sur CachyOS à jour il n'y a que `plymouth`
//! et `plymouth-shutdown` : `sd-plymouth` et `plymouth-encrypt` y sont introuvables, et nommer un hook
//! introuvable fait échouer toute la construction (« Hook 'sd-plymouth' cannot be found »). Les
//! anciennes versions de la doc Arch demandaient `sd-plymouth` avec systemd ; leur avis ne compte que
//! si ce hook existe vraiment.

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
    lines
        .iter()
        .rposition(|l| l.trim_start().starts_with(&prefix))
}

/// Les mots d'une ligne `NOM=(…)` ; `None` si la forme n'est pas celle d'une ligne unique.
fn parse_assign<'a>(
    lines: &[&'a str],
    name: &str,
) -> Result<Option<(Assign, Vec<&'a str>)>, String> {
    let Some(idx) = find_assign(lines, name) else {
        return Ok(None);
    };
    let body = lines[idx]
        .trim_start()
        .strip_prefix(name)
        .and_then(|b| b.strip_prefix('='))
        .unwrap_or("")
        .trim();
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
    Ok(Some((
        Assign {
            line: idx,
            open,
            close,
        },
        inner.split_whitespace().collect(),
    )))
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

/// Hooks de la famille Plymouth.
const FAMILY: [&str; 3] = ["plymouth", "sd-plymouth", "plymouth-encrypt"];

/// Le hook à utiliser d'après ce que le système fournit : `plymouth` s'il existe (c'est le hook
/// actuel, qui sert aussi avec systemd), sinon `sd-plymouth` (anciens systèmes). `None` : aucun.
fn pick_hook(installed: &dyn Fn(&str) -> bool) -> Option<&'static str> {
    ["plymouth", "sd-plymouth"]
        .into_iter()
        .find(|h| installed(h))
}

/// Hooks de la famille Plymouth nommés dans HOOKS mais que le système ne fournit pas.
fn missing_hooks<'a>(tokens: &[&'a str], installed: &dyn Fn(&str) -> bool) -> Vec<&'a str> {
    tokens
        .iter()
        .copied()
        .filter(|t| FAMILY.contains(t) && !installed(t))
        .collect()
}

/// Un hook de `/usr/lib/initcpio/install` (ou `/etc/initcpio/install`) existe-t-il ?
pub fn hook_installed(name: &str) -> bool {
    ["/usr/lib/initcpio/install", "/etc/initcpio/install"]
        .iter()
        .any(|d| std::path::Path::new(d).join(name).exists())
}

/// Calcule le nouveau `mkinitcpio.conf` avec le bon hook Plymouth au bon endroit.
/// `Ok(None)` : déjà en place et bien placé. `Err` : cas non automatisé (message pour l'utilisateur).
/// `installed` : ce hook est-il fourni par le système ? Ajout : juste après `systemd` (ou après `udev`
/// sans systemd). Un hook Plymouth introuvable est remplacé sur place par celui qui existe. Disque
/// chiffré ou ZFS : ordre délicat, donc refus d'ajouter.
pub fn hooks_edit(conf: &str, installed: &dyn Fn(&str) -> bool) -> Result<Option<String>, String> {
    let lines: Vec<&str> = conf.lines().collect();
    let Some((a, mut tokens)) = parse_assign(&lines, "HOOKS")? else {
        return Err("aucune ligne HOOKS= dans mkinitcpio.conf".into());
    };
    let missing = missing_hooks(&tokens, installed);
    if missing.contains(&"plymouth-encrypt") {
        return Err("« plymouth-encrypt » est introuvable sur ce système : à remplacer à la main par « encrypt » et « plymouth » (wiki Arch « Plymouth »)".into());
    }
    if !missing.is_empty() {
        let Some(good) = pick_hook(installed) else {
            return Err("aucun hook Plymouth dans /usr/lib/initcpio/install : le paquet plymouth est-il complet ?".into());
        };
        // Même place, hook qui existe ; s'il y était déjà, on ne le double pas.
        let had = tokens.contains(&good);
        tokens = tokens
            .into_iter()
            .filter(|t| !(had && missing.contains(t)))
            .map(|t| if missing.contains(&t) { good } else { t })
            .collect();
        if let Some(p) = hooks_problem(&tokens) {
            return Err(p);
        }
        return Ok(Some(render_hooks(conf, &lines, &a, &tokens)));
    }
    if tokens.iter().any(|t| FAMILY.contains(t)) {
        return hooks_problem(&tokens).map_or(Ok(None), Err);
    }
    if tokens
        .iter()
        .any(|t| matches!(*t, "encrypt" | "sd-encrypt" | "zfs"))
    {
        return Err("disque chiffré ou ZFS : l'ordre des hooks est délicat, je ne le modifie pas (voir le wiki Arch « Plymouth »)".into());
    }
    let Some(good) = pick_hook(installed) else {
        return Err("aucun hook Plymouth dans /usr/lib/initcpio/install : le paquet plymouth est-il complet ?".into());
    };
    let after = if tokens.contains(&"systemd") {
        "systemd"
    } else {
        "udev"
    };
    let Some(pos) = tokens.iter().position(|t| *t == after) else {
        return Err(format!(
            "pas de hook « {after} » dans HOOKS : je ne devine pas où placer Plymouth"
        ));
    };
    tokens.insert(pos + 1, good);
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
    matches!(parse_assign(&lines, "HOOKS"), Ok(Some((_, t))) if t.iter().any(|h| FAMILY.contains(h)))
}

/// État du hook en tenant compte de `/etc/mkinitcpio.conf.d/*.conf` : mkinitcpio lit le fichier
/// principal puis ces fichiers par ordre alphabétique, et la dernière ligne `HOOKS=` l'emporte.
/// `dropins` : (nom, contenu), déjà triés. Un `HOOKS=` dans un fichier annexe n'est jamais modifié
/// automatiquement (le fichier principal ne servirait à rien).
pub fn hooks_state(
    main: &str,
    dropins: &[(String, String)],
    installed: &dyn Fn(&str) -> bool,
) -> HookState {
    let defines_hooks = |t: &str| find_assign(&t.lines().collect::<Vec<_>>(), "HOOKS").is_some();
    let missing_text = |t: &str| {
        let lines: Vec<&str> = t.lines().collect();
        match parse_assign(&lines, "HOOKS") {
            Ok(Some((_, tokens))) => missing_hooks(&tokens, installed).join(", "),
            _ => String::new(),
        }
    };
    if let Some((name, text)) = dropins.iter().rev().find(|(_, t)| defines_hooks(t)) {
        return match hooks_edit(text, installed) {
            Ok(None) => HookState::Present,
            Ok(Some(_)) if has_plymouth_hook(text) => HookState::Manual(format!(
                "{name} : hook introuvable sur ce système ({}), remplace-le par « plymouth » dans HOOKS",
                missing_text(text)
            )),
            Ok(Some(_)) => HookState::Manual(format!(
                "HOOKS est défini dans /etc/mkinitcpio.conf.d/{name} (et pas dans mkinitcpio.conf) : ajoute-y le hook « plymouth » toi-même"
            )),
            Err(e) => HookState::Manual(format!("{name} : {e}")),
        };
    }
    match hooks_edit(main, installed) {
        Ok(None) => HookState::Present,
        Ok(Some(_)) if has_plymouth_hook(main) => HookState::Wrong(format!(
            "« {} » est introuvable sur ce système, la construction de l'initramfs échouerait",
            missing_text(main)
        )),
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
    drivers
        .iter()
        .filter(|d| !modules.contains(&d.as_str()))
        .cloned()
        .collect()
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
        if !name
            .strip_prefix("card")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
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

    /// Un CachyOS à jour : seuls `plymouth` et `plymouth-shutdown` existent (relevé sur la machine de Nix).
    fn modern(h: &str) -> bool {
        matches!(h, "plymouth" | "plymouth-shutdown")
    }
    /// Un système plus ancien : les trois hooks existent.
    fn legacy(h: &str) -> bool {
        matches!(h, "plymouth" | "sd-plymouth" | "plymouth-encrypt")
    }
    fn nothing(_: &str) -> bool {
        false
    }

    #[test]
    fn hook_goes_after_udev_or_systemd_and_never_into_encrypted_setups() {
        let base = "# conf\nMODULES=()\nHOOKS=(base udev autodetect modconf block filesystems fsck)\nCOMPRESSION=\"zstd\"\n";
        let out = hooks_edit(base, &modern).unwrap().unwrap();
        assert!(
            out.contains("HOOKS=(base udev plymouth autodetect modconf block filesystems fsck)\n")
        );
        assert!(out.starts_with("# conf\nMODULES=()\n") && out.ends_with("COMPRESSION=\"zstd\"\n"));
        assert_eq!(out.lines().count(), base.lines().count());
        // Déjà là : rien à faire (idempotent).
        assert_eq!(hooks_edit(&out, &modern).unwrap(), None);
        // Avec systemd : après systemd, avec le hook que le système fournit.
        let sd = hooks_edit(
            "HOOKS=(base systemd autodetect block filesystems)\n",
            &modern,
        )
        .unwrap()
        .unwrap();
        assert!(sd.contains("HOOKS=(base systemd plymouth autodetect block filesystems)"));
        // Ancienne forme avec guillemets.
        let q = hooks_edit("HOOKS=\"base udev filesystems\"\n", &modern)
            .unwrap()
            .unwrap();
        assert!(q.contains("HOOKS=\"base udev plymouth filesystems\""));
        // Une ligne commentée ne compte pas ; la dernière ligne active gagne.
        let c = hooks_edit("#HOOKS=(base udev)\nHOOKS=(base udev block)\n", &modern)
            .unwrap()
            .unwrap();
        assert!(c.starts_with("#HOOKS=(base udev)\nHOOKS=(base udev plymouth block)"));
        // Refus : chiffré, ZFS, pas d'udev, pas de HOOKS, forme inhabituelle, aucun hook fourni.
        for bad in [
            "HOOKS=(base udev encrypt filesystems)\n",
            "HOOKS=(base systemd sd-encrypt filesystems)\n",
            "HOOKS=(base udev zfs filesystems)\n",
            "HOOKS=(base filesystems)\n",
            "MODULES=()\n",
            "HOOKS=(base udev\n  filesystems)\n",
            "HOOKS=base\n",
        ] {
            assert!(hooks_edit(bad, &modern).is_err(), "{bad}");
        }
        assert!(hooks_edit("HOOKS=(base udev block)\n", &nothing).is_err());
    }

    #[test]
    fn the_hook_comes_from_what_the_system_provides_not_from_a_guess() {
        // Système ancien avec les deux : « plymouth » (le hook actuel) ; seul sd-plymouth : lui.
        let c = "HOOKS=(base systemd block)\n";
        assert!(hooks_edit(c, &legacy)
            .unwrap()
            .unwrap()
            .contains("systemd plymouth block"));
        let only_sd = |h: &str| h == "sd-plymouth";
        assert!(hooks_edit(c, &only_sd)
            .unwrap()
            .unwrap()
            .contains("systemd sd-plymouth block"));
    }

    #[test]
    fn badly_placed_or_unavailable_hooks_are_reported() {
        // Bien placé, avec ou sans systemd : rien à signaler (c'est la ligne d'un CachyOS à jour).
        assert_eq!(
            hooks_edit("HOOKS=(base udev plymouth block)\n", &modern),
            Ok(None)
        );
        assert_eq!(
            hooks_edit(
                "HOOKS=(base systemd sd-vconsole plymouth filesystems)\n",
                &modern
            ),
            Ok(None)
        );
        // Avant udev : refus (même avec les trois hooks installés). « plymouth-encrypt » introuvable : à la main.
        for (bad, inst) in [
            (
                "HOOKS=(base plymouth udev block)\n",
                &modern as &dyn Fn(&str) -> bool,
            ),
            ("HOOKS=(plymouth-encrypt base udev block)\n", &modern),
            ("HOOKS=(base plymouth-encrypt udev block)\n", &legacy),
        ] {
            assert!(hooks_edit(bad, inst).is_err(), "{bad}");
        }
        // Sur un système ancien où plymouth-encrypt existe, il reste accepté.
        assert_eq!(
            hooks_edit("HOOKS=(base udev plymouth-encrypt block)\n", &legacy),
            Ok(None)
        );
    }

    #[test]
    fn unavailable_sd_plymouth_is_replaced_in_place() {
        // La ligne que mon ancienne version avait écrite : « sd-plymouth » n'existe pas sur ce système,
        // la construction échouait. Retour au même endroit avec le hook qui existe, le reste intact.
        let conf = "# x\nHOOKS=(base systemd autodetect microcode kms modconf block keyboard sd-vconsole sd-plymouth filesystems fsck)\nCOMPRESSION=\"zstd\"\n";
        let out = hooks_edit(conf, &modern).unwrap().unwrap();
        assert!(out.contains("HOOKS=(base systemd autodetect microcode kms modconf block keyboard sd-vconsole plymouth filesystems fsck)\n"));
        assert!(out.starts_with("# x\n") && out.ends_with("COMPRESSION=\"zstd\"\n"));
        // Idempotent ; et l'état est « inadapté » avant, « présent » après.
        assert_eq!(hooks_edit(&out, &modern), Ok(None));
        assert_eq!(hooks_state(&out, &[], &modern), HookState::Present);
        assert!(
            matches!(hooks_state(conf, &[], &modern), HookState::Wrong(m) if m.contains("sd-plymouth") && m.contains("introuvable"))
        );
        // Sur un système où sd-plymouth existe, la même ligne est acceptée telle quelle.
        assert_eq!(hooks_edit(conf, &legacy), Ok(None));
        // « plymouth » déjà là en plus : pas de doublon.
        let dup = hooks_edit("HOOKS=(base systemd sd-plymouth plymouth block)\n", &modern)
            .unwrap()
            .unwrap();
        assert!(dup.contains("HOOKS=(base systemd plymouth block)"));
        // Dans un fichier annexe : jamais modifié automatiquement.
        let d = [(
            "10.conf".to_string(),
            "HOOKS=(base systemd sd-plymouth)\n".to_string(),
        )];
        assert!(
            matches!(hooks_state("HOOKS=(base udev)\n", &d, &modern), HookState::Manual(m) if m.contains("10.conf"))
        );
    }

    #[test]
    fn hooks_in_a_dropin_win_over_the_main_file() {
        let main = "HOOKS=(base udev autodetect)\n";
        let drop = |n: &str, t: &str| (n.to_string(), t.to_string());
        assert_eq!(hooks_state(main, &[], &modern), HookState::Missing);
        // Le fichier annexe a déjà le hook : présent, même si le principal ne l'a pas.
        let with = [drop("10-hooks.conf", "HOOKS=(base udev plymouth)\n")];
        assert_eq!(hooks_state(main, &with, &modern), HookState::Present);
        // Le fichier annexe redéfinit HOOKS sans Plymouth : je ne touche pas au fichier principal.
        let without = [drop("10-hooks.conf", "HOOKS=(base udev)\n")];
        assert!(
            matches!(hooks_state("HOOKS=(base udev plymouth)\n", &without, &modern), HookState::Manual(m) if m.contains("10-hooks.conf"))
        );
        // Plusieurs annexes : la dernière qui définit HOOKS décide ; les autres fichiers sont ignorés.
        let two = [
            drop("10-a.conf", "HOOKS=(base udev)\n"),
            drop("20-b.conf", "HOOKS=(base udev plymouth)\n"),
            drop("30-c.conf", "MODULES=(amdgpu)\n"),
        ];
        assert_eq!(hooks_state(main, &two, &modern), HookState::Present);
    }

    #[test]
    fn generator_is_not_guessed_when_both_exist() {
        assert_eq!(detect_generator(true, false), Generator::Mkinitcpio);
        assert_eq!(detect_generator(false, true), Generator::Dracut);
        assert_eq!(detect_generator(true, true), Generator::Both);
        assert_eq!(detect_generator(false, false), Generator::Other);
        assert!(
            Generator::Dracut.is_unambiguous()
                && !Generator::Both.is_unambiguous()
                && !Generator::Other.is_unambiguous()
        );
    }

    #[test]
    fn early_graphics_driver_is_only_asked_when_nothing_else_loads_it() {
        let d = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let no_kms = "MODULES=()\nHOOKS=(base udev autodetect modconf block filesystems)\n";
        assert_eq!(missing_kms_modules(no_kms, &d(&["amdgpu"])), d(&["amdgpu"]));
        // Hook kms : il embarque les pilotes.
        assert!(
            missing_kms_modules("HOOKS=(base udev autodetect kms block)\n", &d(&["amdgpu"]))
                .is_empty()
        );
        // Pilote déjà dans MODULES (annexe bout à bout : la dernière ligne gagne).
        assert!(
            missing_kms_modules("MODULES=(amdgpu)\nHOOKS=(base udev)\n", &d(&["amdgpu"]))
                .is_empty()
        );
        let both = "MODULES=()\nHOOKS=(base udev)\nMODULES=(i915)\n";
        assert_eq!(
            missing_kms_modules(both, &d(&["amdgpu", "i915"])),
            d(&["amdgpu"])
        );
        // MODULES sur plusieurs lignes : je ne devine pas.
        assert!(missing_kms_modules(
            "MODULES=(\n amdgpu\n)\nHOOKS=(base udev)\n",
            &d(&["amdgpu"])
        )
        .is_empty());
    }
}
