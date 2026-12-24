//! Aide-mémoire des raccourcis (Super + F1) : la liste réelle de `hyprland.toml`, en clair,
//! affichée par fuzzel. Rien ne reste lancé une fois la fenêtre fermée.
use protocols::config::{Bind, BindAction, Component, HyprlandCfg, ThemeCfg, SCRATCHPAD};
use std::io::Write;
use std::process::{Command, ExitCode, Stdio};

fn key_name(key: &str) -> &str {
    match key {
        "Return" => "Entrée",
        "Escape" => "Échap",
        "Print" => "Impr. écran",
        "left" => "←",
        "right" => "→",
        "up" => "↑",
        "down" => "↓",
        "mouse_down" => "Molette bas",
        "mouse_up" => "Molette haut",
        "XF86AudioRaiseVolume" => "Volume +",
        "XF86AudioLowerVolume" => "Volume −",
        "XF86AudioMute" => "Touche muet",
        "XF86AudioMicMute" => "Touche micro",
        "XF86AudioPlay" => "Touche lecture",
        "XF86AudioPause" => "Touche pause",
        "XF86AudioNext" => "Piste suivante",
        "XF86AudioPrev" => "Piste précédente",
        "XF86MonBrightnessUp" => "Luminosité +",
        "XF86MonBrightnessDown" => "Luminosité −",
        k => k,
    }
}

fn keys(b: &Bind) -> String {
    let mut parts: Vec<&str> = b
        .mods
        .split_whitespace()
        .map(|m| match m.to_ascii_uppercase().as_str() {
            "SUPER" => "Super",
            "SHIFT" => "Maj",
            "CTRL" => "Ctrl",
            "ALT" => "Alt",
            _ => m,
        })
        .collect();
    parts.push(key_name(&b.key));
    parts.join(" + ")
}

fn direction(d: &str) -> &str {
    match d {
        "left" => "à gauche",
        "right" => "à droite",
        "up" => "en haut",
        "down" => "en bas",
        d => d,
    }
}

/// Ce que fait le raccourci. Une commande inconnue est montrée telle quelle.
fn describe(b: &Bind) -> String {
    let arg = b.arg.as_str();
    let drawer = format!("special:{SCRATCHPAD}");
    match b.action {
        BindAction::Close => "Fermer la fenêtre".into(),
        BindAction::Fullscreen => "Plein écran".into(),
        BindAction::Float => "Fenêtre flottante / mosaïque".into(),
        BindAction::Exit => "Quitter la session".into(),
        BindAction::Workspace => match arg {
            "e+1" => "Bureau suivant".into(),
            "e-1" => "Bureau précédent".into(),
            n => format!("Aller au bureau {n}"),
        },
        BindAction::MoveToWorkspace if arg == drawer => "Ranger la fenêtre dans le tiroir".into(),
        BindAction::MoveToWorkspace => format!("Envoyer la fenêtre au bureau {arg}"),
        BindAction::Focus => format!("Aller à la fenêtre {}", direction(arg)),
        BindAction::MoveWindow => format!("Déplacer la fenêtre {}", direction(arg)),
        BindAction::Scratchpad => "Montrer / cacher le tiroir".into(),
        BindAction::Exec => match arg {
            "$terminal" => "Terminal".into(),
            "$launcher" => "Lanceur d'applications".into(),
            "hyprsimple-panel" => "Panneau rapide".into(),
            "hyprsimple-panel lock" => "Verrouiller".into(),
            "hyprsimple-monitor" => "Moniteur système".into(),
            "hyprsimple-core windows toggle" => "Tout en mosaïque / flottant".into(),
            "hyprsimple-core kill-active" => "Forcer la fermeture (appli figée)".into(),
            "hyprsimple-core shortcuts" => "Cette aide".into(),
            "hyprsimple-shot region" => "Capture d'une zone".into(),
            "hyprsimple-shot screen" => "Capture de l'écran".into(),
            "hyprsimple-shot window" => "Capture de la fenêtre".into(),
            a if a.starts_with("playerctl ") => "Lecture multimédia".into(),
            a => match b.key.as_str() {
                "XF86AudioRaiseVolume" => "Monter le son".into(),
                "XF86AudioLowerVolume" => "Baisser le son".into(),
                "XF86AudioMute" => "Couper / remettre le son".into(),
                "XF86AudioMicMute" => "Couper / remettre le micro".into(),
                "XF86MonBrightnessUp" => "Augmenter la luminosité".into(),
                "XF86MonBrightnessDown" => "Baisser la luminosité".into(),
                _ => a.into(),
            },
        },
    }
}

fn lines(binds: &[Bind]) -> Vec<String> {
    binds
        .iter()
        .map(|b| format!("{:<28}{}", keys(b), describe(b)))
        .collect()
}

/// Les colonnes sont alignées avec des espaces : il faut une police à chasse fixe. Celle du
/// thème n'est prise que si elle est installée (fontconfig la remplacerait sinon par une police
/// proportionnelle) ; à défaut, `monospace`.
fn font(theme: &ThemeCfg) -> String {
    // « : » ouvre les options de police de fuzzel.
    let wanted = theme.font_mono.replace(':', "");
    let installed = Command::new("fc-match")
        .args(["-f", "%{family}", &wanted])
        .output()
        .is_ok_and(|o| same_family(&String::from_utf8_lossy(&o.stdout), &wanted));
    let family = if installed { &wanted } else { "monospace" };
    format!("{family}:size=12")
}

/// `fc-match` répond par une liste de noms (`Fira Code,Fira Code Light`).
fn same_family(answer: &str, wanted: &str) -> bool {
    answer
        .split(',')
        .any(|f| f.trim().eq_ignore_ascii_case(wanted))
}

pub fn show() -> ExitCode {
    let cfg = HyprlandCfg::load().unwrap_or_default();
    let ini = protocols::config::config_dir().join("generated/fuzzel.ini");
    let mut cmd = Command::new("fuzzel");
    if ini.is_file() {
        cmd.arg("--config").arg(ini);
    }
    let Ok(mut child) = cmd
        .args(["--dmenu", "--width", "70", "--lines", "20"])
        .arg("--font")
        .arg(font(&ThemeCfg::load().unwrap_or_default()))
        .args(["--prompt", "Raccourcis  "])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
    else {
        eprintln!("hyprsimple-core: fuzzel introuvable");
        return ExitCode::FAILURE;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(lines(&cfg.binds).join("\n").as_bytes());
    }
    // Échap fait sortir fuzzel en erreur : ce n'est pas une panne.
    let _ = child.wait();
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_font_is_not_mistaken_for_the_wanted_one() {
        assert!(same_family("Fira Code,Fira Code Light", "fira code"));
        assert!(!same_family("Inter", "JetBrains Mono"));
    }

    #[test]
    fn every_default_shortcut_is_described_in_plain_words() {
        let out = lines(&HyprlandCfg::default().binds).join("\n");
        for raw in [
            "$terminal",
            "hyprsimple-",
            "playerctl",
            "wpctl",
            "XF86",
            "SUPER",
        ] {
            assert!(!out.contains(raw), "{raw} :\n{out}");
        }
        assert!(out.contains("Super + Maj + ←"), "{out}");
        assert!(out.contains("Super + F1"), "{out}");
    }
}
