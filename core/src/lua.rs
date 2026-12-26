//! Génère `hyprsimple/generated.lua` (config Lua de Hyprland ≥ 0.55) depuis `theme.toml`
//! et `hyprland.toml`. Toute la connaissance de la syntaxe `hl.*` est ici et seulement ici.
//!
//! Les valeurs ont déjà été validées par `protocols::config` (pas de guillemet, d'antislash
//! ni de saut de ligne) ; `q()` échappe malgré tout, par défense en profondeur.
use protocols::config::{BarCfg, BindAction, HyprlandCfg, ThemeCfg, WindowMode, SCRATCHPAD};
use std::fmt::Write;

fn q(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' | '\r' | '\0' => {}
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// `#rrggbb` ou `#rrggbbaa` → `rgba(rrggbbaa)` (format de couleur de Hyprland).
fn color(c: &str) -> String {
    let hex = c.trim_start_matches('#');
    if hex.len() == 6 {
        format!("rgba({hex}ff)")
    } else {
        format!("rgba({hex})")
    }
}

fn bind_keys(mods: &str, key: &str) -> String {
    let mut parts: Vec<&str> = mods.split_whitespace().collect();
    // Un chiffre devient un code de touche (1→10 … 9→18, 0→19) : en AZERTY, la rangée du haut
    // donne `&é"'(…` sans Maj, donc « SUPER + 1 » ne se déclencherait jamais (wiki Hyprland,
    // « Workspace bindings on non-QWERTY layouts »). Le code désigne la position physique.
    let code;
    let key = match key.as_bytes() {
        [d @ b'0'..=b'9'] => {
            code = format!(
                "code:{}",
                if *d == b'0' {
                    19
                } else {
                    9 + (*d - b'0') as u32
                }
            );
            code.as_str()
        }
        _ => key,
    };
    parts.push(key);
    parts.join(" + ")
}

/// Options Hyprland d'un raccourci. Les touches multimédia (XF86…) marchent aussi écran verrouillé
/// (`locked`) ; volume et luminosité se répètent quand on maintient la touche (`repeating`).
/// Valeurs de l'exemple Lua officiel de Hyprland.
fn bind_options(key: &str) -> &'static str {
    if !key.starts_with("XF86") {
        return "";
    }
    if key.contains("Volume") || key.contains("Brightness") {
        ", { locked = true, repeating = true }"
    } else {
        ", { locked = true }"
    }
}

/// Entoure de guillemets simples en neutralisant ceux du texte : le shell ne voit qu'un mot.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// `fuzzel` passe par `hyprsimple-core launcher` (voir `apps.rs`) : tous les .desktop (KDE, Flatpak…)
/// sans doublon (pas de liste de processus ni d'exécutables), et le terminal pour les applications qui
/// en demandent un. Une commande personnalisée est laissée telle quelle.
/// Il suit aussi le thème : `generated/fuzzel.ini` (voir `fuzzel.rs`).
fn launcher_command(launcher: &str, terminal: &str, icons: bool, descriptions: bool) -> String {
    if launcher.trim() == "fuzzel" {
        format!(
            "hyprsimple-core launcher {} \"${{XDG_CONFIG_HOME:-$HOME/.config}}/hyprsimple/generated/fuzzel.ini\"{}{}",
            shell_quote(terminal),
            if icons { " --icons" } else { "" },
            if descriptions { " --descriptions" } else { "" }
        )
    } else {
        launcher.to_string()
    }
}

/// Gestes du touchpad : trois doigts à l'horizontale pour changer de bureau (exemple officiel),
/// à la verticale pour le « tiroir ». Sans touchpad, Hyprland n'en fait rien.
///
/// Hors de `generate` : Hyprland refuse un second geste sur le même axe, ils ne sont donc ajoutés
/// que si la configuration de l'utilisateur n'en déclare aucun.
pub fn gestures() -> String {
    format!(
        "hl.gesture({{ fingers = 3, direction = \"horizontal\", action = \"workspace\" }})\n\
         hl.gesture({{ fingers = 3, direction = \"vertical\", action = \"special\", workspace_name = {} }})\n",
        q(SCRATCHPAD)
    )
}

/// Un fichier Lua de l'utilisateur (hors `hyprsimple/`) déclare-t-il déjà des gestes ?
pub fn user_has_gestures(hypr_dir: &std::path::Path, depth: u8) -> bool {
    let Ok(entries) = std::fs::read_dir(hypr_dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        let path = e.path();
        if path.is_dir() {
            depth > 0 && e.file_name() != "hyprsimple" && user_has_gestures(&path, depth - 1)
        } else {
            path.extension().is_some_and(|x| x == "lua")
                && std::fs::read_to_string(&path).is_ok_and(|t| {
                    // Une ligne en commentaire ne compte pas.
                    t.lines()
                        .any(|l| l.split("--").next().unwrap_or("").contains("hl.gesture"))
                })
        }
    })
}

pub fn generate(theme: &ThemeCfg, h: &HyprlandCfg, _bar: &BarCfg) -> String {
    let mut o = String::new();
    let w = &mut o;
    let _ = writeln!(
        w,
        "-- Fichier généré par Hyprsimple. Ne pas modifier : il est réécrit"
    );
    let _ = writeln!(w, "-- à chaque application d'une configuration.\n");
    let _ = writeln!(
        w,
        "local terminal = {}",
        q(&crate::system::terminal(&h.terminal))
    );
    let _ = writeln!(
        w,
        "local launcher = {}\n",
        q(&launcher_command(
            &h.launcher,
            &crate::system::terminal(&h.terminal),
            h.launcher_icons,
            h.launcher_descriptions
        ))
    );
    // Une session lancée depuis un gestionnaire de connexion n'a souvent pas ~/.local/bin dans son PATH :
    // sans cela ni le lanceur ni les raccourcis ne trouvent hyprset, hyprsimple-monitor…
    // (gardé par un test pour ne pas empiler le dossier à chaque rechargement).
    let _ = writeln!(
        w,
        "do\n  local bin = (os.getenv(\"HOME\") or \"\") .. \"/.local/bin\"\n  local path = os.getenv(\"PATH\") or \"/usr/local/bin:/usr/bin\"\n  if not path:find(bin, 1, true) then hl.env(\"PATH\", bin .. \":\" .. path) end\nend\n"
    );

    if h.monitors.is_empty() {
        let _ = writeln!(
            w,
            "hl.monitor({{ output = \"\", mode = \"preferred\", position = \"auto\", scale = \"auto\" }})"
        );
    }
    for m in &h.monitors {
        if m.disabled {
            let _ = writeln!(
                w,
                "hl.monitor({{ output = {}, disabled = true }})",
                q(&m.name)
            );
        } else {
            let _ = writeln!(
                w,
                "hl.monitor({{ output = {}, mode = {}, position = {}, scale = {} }})",
                q(&m.name),
                // « max » n'existe pas pour Hyprland : mode sûr au chargement, `core` règle ensuite.
                q(if m.mode.trim() == "max" {
                    "preferred"
                } else {
                    &m.mode
                }),
                q(&m.position),
                q(&format!("{}", m.scale))
            );
        }
    }

    let _ = writeln!(w, "\nhl.config({{");
    let _ = writeln!(w, "  general = {{");
    let _ = writeln!(w, "    gaps_in = {},", theme.gaps_in);
    let _ = writeln!(w, "    gaps_out = {},", theme.gaps_out);
    let _ = writeln!(w, "    border_size = {},", theme.border_size);
    // Avec une seconde couleur, la bordure active est un dégradé (syntaxe de l'exemple officiel).
    let active = if theme.accent2.is_empty() {
        q(&color(&theme.accent))
    } else {
        format!(
            "{{ colors = {{ {}, {} }}, angle = 45 }}",
            q(&color(&theme.accent)),
            q(&color(&theme.accent2))
        )
    };
    let _ = writeln!(w, "    [\"col.active_border\"] = {active},");
    let _ = writeln!(
        w,
        "    [\"col.inactive_border\"] = {},",
        q(&color(&theme.border_inactive))
    );
    let _ = writeln!(w, "    layout = {},", q(&h.layout));
    // Redimensionner une fenêtre flottante en saisissant son bord.
    let _ = writeln!(w, "    resize_on_border = true,");
    // Zone de saisie des bords élargie (15 px par défaut) : plus facile à attraper à la souris.
    let _ = writeln!(w, "    extend_border_grab_area = 20,");
    // Les fenêtres flottantes s'aimantent entre elles et aux bords de l'écran.
    let _ = writeln!(w, "    snap = {{ enabled = true }},");
    let _ = writeln!(w, "  }},");
    let _ = writeln!(
        w,
        "  input = {{ kb_layout = {}, kb_variant = {} }},",
        q(&crate::system::keyboard(&h.keyboard_layout)),
        q(&h.keyboard_variant)
    );
    let _ = writeln!(w, "  decoration = {{");
    let _ = writeln!(w, "    rounding = {},", theme.rounding);
    // Les fenêtres restent à 100 % : `active_opacity` agit sur toute la fenêtre, texte compris.
    // La transparence du fond est celle de chaque application (terminal, etc.) ; le flou, lui,
    // ne s'applique que derrière les pixels réellement transparents (`ignore_opacity`).
    let _ = writeln!(w, "    active_opacity = 1.0,");
    let _ = writeln!(w, "    inactive_opacity = 1.0,");
    // xray : les fenêtres flottantes ignorent les tuilées dans leur flou (moins de travail pour le GPU).
    let _ = writeln!(
        w,
        "    blur = {{ enabled = {}, xray = true, ignore_opacity = true }},",
        theme.blur
    );
    // Les ombres portées sont actives par défaut dans Hyprland (wiki, decoration.shadow) : un rendu
    // supplémentaire derrière chaque fenêtre, à chaque image. Purement décoratif, donc coupé.
    // Seule exception : le halo demandé par le thème, réservé à la fenêtre active.
    if theme.glow {
        let rgb = &theme.accent[..7];
        let _ = writeln!(
            w,
            "    shadow = {{ enabled = true, range = 16, render_power = 3, color = {}, color_inactive = \"rgba(00000000)\" }},",
            q(&color(&format!("{rgb}73")))
        );
    } else {
        let _ = writeln!(w, "    shadow = {{ enabled = false }},");
    }
    let _ = writeln!(w, "  }},");
    // Le fond d'écran est celui de `hyprsimple-wallpaper` : sans ces deux options, Hyprland affiche
    // son propre fond (logo, ou image aléatoire par défaut) tant que le service n'a pas démarré,
    // d'où un éclair à la connexion. Mêmes clés que l'exemple officiel `hyprland.lua` (qui garde
    // -1 = fond aléatoire et le logo) ; ici 0 = aucun fond par défaut.
    let vrr = match h.vrr.as_str() {
        "fullscreen" => 2,
        "games" => 3,
        _ => 0,
    };
    let _ = writeln!(
        w,
        "  misc = {{ force_default_wallpaper = 0, disable_hyprland_logo = true, vrr = {vrr} }},"
    );
    // 2 = « auto » : seulement pour une fenêtre plein écran déclarée comme jeu.
    let _ = writeln!(
        w,
        "  render = {{ direct_scanout = {} }},",
        if h.direct_scanout { 2 } else { 0 }
    );
    let _ = writeln!(w, "}})\n");

    // Bureaux virtuels : persistants (toujours présents) et/ou nommés.
    {
        let names = protocols::config::workspace_names(&h.workspace_names).unwrap_or_default();
        let mut ids: Vec<u32> = (1..=h.workspace_count).collect();
        ids.extend(
            names
                .iter()
                .map(|(i, _)| *i)
                .filter(|i| *i > h.workspace_count),
        );
        for id in ids {
            let mut rule = format!("workspace = {}", q(&id.to_string()));
            if id <= h.workspace_count {
                rule.push_str(", persistent = true");
            }
            if let Some((_, n)) = names.iter().find(|(i, _)| *i == id) {
                rule.push_str(&format!(", default_name = {}", q(n)));
            }
            let _ = writeln!(w, "hl.workspace_rule({{ {rule} }})");
        }
    }

    // Le flou de Hyprland ne touche que les fenêtres : barre et lanceur sont des « calques » et
    // demandent leur propre règle (wiki 0.57, Layer rules). Espaces de noms vérifiés : Ironbar
    // prend le nom de son paquet (`ironbar`), fuzzel `launcher` par défaut (man fuzzel, --namespace).
    // `ignore_alpha` : les pixels (presque) transparents, comme les marges d'une barre flottante,
    // ne sont pas floutés.
    if theme.blur {
        for (name, ns) in [("bar", "ironbar"), ("launcher", "launcher")] {
            let _ = writeln!(
                w,
                "hl.layer_rule({{ name = \"hyprsimple-{name}-blur\", match = {{ namespace = \"^{ns}$\" }}, blur = true, ignore_alpha = 0.2 }})"
            );
        }
    }

    if h.animations.enabled {
        let _ = writeln!(
            w,
            "hl.curve(\"hyprsimple\", {{ type = \"bezier\", points = {{ {{0.23, 1}}, {{0.32, 1}} }} }})"
        );
        let _ = writeln!(
            w,
            "hl.animation({{ leaf = \"global\", enabled = true, speed = {}, bezier = \"hyprsimple\" }})",
            h.animations.speed
        );
    } else {
        let _ = writeln!(w, "hl.animation({{ leaf = \"global\", enabled = false }})");
    }

    if h.window_mode == WindowMode::Floating {
        let _ = writeln!(
            w,
            "\n-- Mode fenêtres flottantes : toute nouvelle fenêtre s'ouvre flottante."
        );
        let _ = writeln!(
            w,
            "hl.window_rule({{ name = \"hyprsimple-floating\", match = {{ class = \".*\" }}, float = true }})"
        );
    }

    // Déplacer / redimensionner à la souris (Super + clic gauche / droit), tiling ou flottant.
    let _ = writeln!(
        w,
        "\nhl.bind(\"SUPER + mouse:272\", hl.dsp.window.drag(), {{ mouse = true }})"
    );
    let _ = writeln!(
        w,
        "hl.bind(\"SUPER + mouse:273\", hl.dsp.window.resize(), {{ mouse = true }})"
    );

    // Mode redimensionnement au clavier : Super + R, puis les flèches (ou h/j/k/l), Échap pour sortir.
    let _ = writeln!(w, "hl.bind(\"SUPER + R\", hl.dsp.submap(\"resize\"))");
    let _ = writeln!(w, "hl.define_submap(\"resize\", function()");
    for (k, x, y) in [
        ("right", 20, 0),
        ("left", -20, 0),
        ("up", 0, -20),
        ("down", 0, 20),
        ("l", 20, 0),
        ("h", -20, 0),
        ("k", 0, -20),
        ("j", 0, 20),
    ] {
        let _ = writeln!(w, "  hl.bind(\"{k}\", hl.dsp.window.resize({{ x = {x}, y = {y}, relative = true }}), {{ repeating = true }})");
    }
    let _ = writeln!(w, "  hl.bind(\"Escape\", hl.dsp.submap(\"reset\"))");
    let _ = writeln!(w, "  hl.bind(\"Return\", hl.dsp.submap(\"reset\"))");
    let _ = writeln!(w, "end)\n");

    // Les sélecteurs de fichiers (zenity, kdialog) s'ouvrent sans fenêtre parente : flottants.
    let _ = writeln!(
        w,
        "hl.window_rule({{ name = \"hyprsimple-dialogs\", match = {{ class = \"^(zenity|yad|kdialog)$\" }}, float = true }})"
    );
    // Hyprshot (bouton de capture) s'ouvre en popup flottant, pas en tuile.
    let _ = writeln!(
        w,
        "hl.window_rule({{ name = \"hyprsimple-hyprshot\", match = {{ class = \"^hyprsimple-capture$\" }}, float = true }})"
    );
    // Popup de mot de passe administrateur (Plymouth…) : même technique que Hyprshot.
    let _ = writeln!(
        w,
        "hl.window_rule({{ name = \"hyprsimple-askpass\", match = {{ class = \"^hyprsimple-askpass$\" }}, float = true }})"
    );
    // Une fenêtre en plein écran (jeu, vidéo) empêche verrouillage et extinction par Hypridle :
    // la plupart des jeux (Minecraft/GLFW, SDL) ne demandent pas d'inhibition eux-mêmes.
    let _ = writeln!(
        w,
        "hl.window_rule({{ name = \"hyprsimple-idle-fullscreen\", match = {{ class = \".*\" }}, idle_inhibit = \"fullscreen\" }})"
    );
    // Règles recommandées par l'exemple officiel de Hyprland (absentes de notre config sans cela) :
    // une application ne se maximise pas d'elle-même (Discord, Electron…), et la fenêtre fantôme
    // XWayland qui apparaît pendant un glisser-déposer ne vole plus le focus.
    let _ = writeln!(
        w,
        "hl.window_rule({{ name = \"hyprsimple-suppress-maximize\", match = {{ class = \".*\" }}, suppress_event = \"maximize\" }})"
    );
    let _ = writeln!(
        w,
        "hl.window_rule({{ name = \"hyprsimple-xwayland-drag\", match = {{ class = \"^$\", title = \"^$\", xwayland = true, float = true, fullscreen = false, pin = false }}, no_focus = true }})"
    );
    let _ = writeln!(w);
    let monocle = h.layout == "monocle" && h.window_mode != WindowMode::Floating;
    for b in &h.binds {
        let keys = q(&bind_keys(&b.mods, &b.key));
        let arg = &b.arg;
        let disp = match b.action {
            BindAction::Exec => match arg.as_str() {
                "$terminal" => "hl.dsp.exec_cmd(terminal)".to_string(),
                "$launcher" => "hl.dsp.exec_cmd(launcher)".to_string(),
                other => format!("hl.dsp.exec_cmd({})", q(other)),
            },
            BindAction::Close => "hl.dsp.window.close()".into(),
            BindAction::Fullscreen => "hl.dsp.window.fullscreen()".into(),
            BindAction::Float => "hl.dsp.window.float({ action = \"toggle\" })".into(),
            BindAction::Workspace => format!("hl.dsp.focus({{ workspace = {} }})", q(arg)),
            BindAction::MoveToWorkspace => {
                format!("hl.dsp.window.move({{ workspace = {} }})", q(arg))
            }
            // En « monocle », les fenêtres cachées sont exclues du focus directionnel
            // (Hyprland 0.57) : gauche / droite passent par les messages de la disposition.
            BindAction::Focus if monocle && arg == "left" => "hl.dsp.layout(\"cycleprev\")".into(),
            BindAction::Focus if monocle && arg == "right" => "hl.dsp.layout(\"cyclenext\")".into(),
            BindAction::Focus => format!("hl.dsp.focus({{ direction = {} }})", q(arg)),
            BindAction::MoveWindow => {
                format!("hl.dsp.window.move({{ direction = {} }})", q(arg))
            }
            BindAction::Scratchpad => {
                let name = if arg.is_empty() { SCRATCHPAD } else { arg };
                format!("hl.dsp.workspace.toggle_special({})", q(name))
            }
            BindAction::Exit => "hl.dsp.exit()".into(),
        };
        let _ = writeln!(w, "hl.bind({keys}, {disp}{})", bind_options(&b.key));
    }

    let _ = writeln!(
        w,
        "\n-- Les services Hyprsimple sont des services systemd utilisateur indépendants."
    );
    // À la sortie de Hyprland (menu, raccourci, `hyprctl dispatch exit`), on arrête aussitôt les
    // services : ne dépend ni du cœur ni d'un test périodique.
    let _ = writeln!(
        w,
        "hl.on(\"hyprland.shutdown\", function()\n  hl.exec_cmd(\"PATH=$HOME/.local/bin:$PATH hyprsimple-core session-end\")\nend)"
    );
    let _ = writeln!(w, "hl.on(\"hyprland.start\", function()");
    // Une seule commande, dans l'ordre : sinon le cœur peut démarrer avant d'avoir reçu
    // HYPRLAND_INSTANCE_SIGNATURE et ne verrait jamais Hyprland se fermer.
    let _ = writeln!(
        w,
        "  hl.exec_cmd(\"dbus-update-activation-environment --systemd WAYLAND_DISPLAY XDG_CURRENT_DESKTOP HYPRLAND_INSTANCE_SIGNATURE; systemctl --user start hyprsimple.target\")"
    );
    // Une seule commande, dans l'ordre : d'abord noter les réglages gsettings de l'utilisateur,
    // ensuite seulement appliquer le curseur et le thème (sinon on noterait nos propres valeurs).
    let mut start = vec!["PATH=$HOME/.local/bin:$PATH hyprsimple-core gsettings-save".to_string()];
    start.extend(crate::cursor::commands(&h.cursor_theme, h.cursor_size));
    start.extend(crate::appearance::commands(crate::appearance::wants_dark(
        &h.app_scheme,
        &theme.background,
    )));
    let _ = writeln!(
        w,
        "  hl.exec_cmd(\"sh -c \\\"{}\\\"\")",
        start.join("; ").replace('"', "\\\"")
    );
    if h.titlebars {
        // hyprbars est un plugin optionnel. Ses clés (`plugin:hyprbars:*`) n'existent qu'une fois le
        // plugin chargé : les écrire dans la config Lua donne « unknown config key ». On les envoie donc
        // par hyprctl, après le chargement (asynchrone) par `hyprpm reload`. Sans plugin, rien ne se passe.
        let ctl = |k: &str, v: &str| format!("hyprctl keyword plugin:hyprbars:{k} '{v}'");
        let cmds = [
            "hyprpm reload -n".to_string(),
            "sleep 2".to_string(),
            ctl("bar_height", "26"),
            ctl("bar_color", &color(&theme.surface)),
            ctl("col.text", &color(&theme.foreground)),
            ctl("bar_precedence_over_border", "true"),
            ctl("on_double_click", "hyprsimple-core dispatch fullscreen"),
            ctl(
                "hyprbars-button",
                &format!(
                    "{},14,✕,hyprsimple-core dispatch close,{}",
                    color(&theme.danger),
                    color(&theme.background)
                ),
            ),
            ctl(
                "hyprbars-button",
                &format!(
                    "{},14,▢,hyprsimple-core dispatch fullscreen,{}",
                    color(&theme.accent),
                    color(&theme.background)
                ),
            ),
        ];
        let script = cmds.join("; ").replace('\\', "\\\\").replace('"', "\\\"");
        let _ = writeln!(w, "  hl.exec_cmd(\"sh -c \\\"{script}\\\"\")");
    }
    let _ = writeln!(w, "end)");
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocols::config::{Bind, Monitor};

    #[test]
    fn terminal_name_cannot_inject_shell_commands() {
        let c = launcher_command("fuzzel", "foot'; touch /tmp/x; echo '", false, false);
        assert!(c.contains(r"'foot'\''; touch /tmp/x; echo '\''"), "{c}");
    }

    #[test]
    fn launcher_flags_follow_settings() {
        let c = launcher_command("fuzzel", "foot", true, true);
        assert!(c.ends_with(" --icons --descriptions"), "{c}");
        let c = launcher_command("fuzzel", "foot", false, true);
        assert!(c.ends_with("fuzzel.ini\" --descriptions"), "{c}");
        assert!(!launcher_command("fuzzel", "foot", false, false).contains("--"));
        // Lanceur personnalisé : laissé tel quel, sans options ajoutées.
        assert_eq!(launcher_command("wofi", "foot", true, true), "wofi");
    }

    #[test]
    fn launcher_lists_executables_and_path_gets_local_bin() {
        let s = generate(
            &ThemeCfg::default(),
            &HyprlandCfg::default(),
            &BarCfg::default(),
        );
        assert!(
            s.contains("hyprsimple-core launcher ") && s.contains("generated/fuzzel.ini"),
            "{s}"
        );
        assert!(s.contains("/.local/bin"));
        let custom = HyprlandCfg {
            launcher: "wofi --show run".into(),
            ..Default::default()
        };
        assert!(generate(&ThemeCfg::default(), &custom, &BarCfg::default())
            .contains("local launcher = \"wofi --show run\""));
    }

    #[test]
    fn default_output_has_expected_calls() {
        let s = generate(
            &ThemeCfg::default(),
            &HyprlandCfg::default(),
            &BarCfg::default(),
        );
        assert!(s.contains("[\"col.active_border\"] = \"rgba(89b4faff)\""));
        assert!(s.contains("kb_layout = \""));
        assert!(s.contains("hl.bind(\"SUPER + Return\", hl.dsp.exec_cmd(terminal))"));
        assert!(s.contains(
            "hl.bind(\"SUPER + SHIFT + code:12\", hl.dsp.window.move({ workspace = \"3\" }))"
        ));
        assert!(s.contains("hl.dsp.exit()"));
        assert!(s.contains("hyprland.start"));
        // Fenêtres toujours à 100 % : la transparence du fond est celle des applications.
        assert!(s.contains("inactive_opacity = 1.0,") && s.contains("\n    active_opacity = 1.0,"));
        assert!(s.contains("xray = true"));
        assert!(s.contains("shadow = { enabled = false }"));
        assert!(
            s.contains("hl.bind(\"SUPER + code:10\", hl.dsp.focus({ workspace = \"1\" }))"),
            "{s}"
        );
    }

    #[test]
    fn workspaces_are_persistent_and_named() {
        let h = HyprlandCfg {
            workspace_count: 2,
            workspace_names: "1=Web, 5=Jeux".into(),
            ..Default::default()
        };
        let s = generate(&ThemeCfg::default(), &h, &BarCfg::default());
        assert!(s.contains(
            "hl.workspace_rule({ workspace = \"1\", persistent = true, default_name = \"Web\" })"
        ));
        assert!(s.contains("hl.workspace_rule({ workspace = \"2\", persistent = true })"));
        assert!(s.contains("hl.workspace_rule({ workspace = \"5\", default_name = \"Jeux\" })"));
        let d = generate(
            &ThemeCfg::default(),
            &HyprlandCfg::default(),
            &BarCfg::default(),
        );
        assert!(!d.contains("workspace_rule"));
    }

    #[test]
    fn transparency_never_fades_window_text() {
        let t = ThemeCfg {
            opacity: 0.4,
            blur: true,
            ..Default::default()
        };
        let s = generate(&t, &HyprlandCfg::default(), &BarCfg::default());
        assert!(s.contains("inactive_opacity = 1.0,") && s.contains("active_opacity = 1.0,"));
        assert!(s.contains("blur = { enabled = true, xray = true, ignore_opacity = true }"));
    }

    #[test]
    fn session_ends_when_hyprland_shuts_down() {
        let s = generate(
            &ThemeCfg::default(),
            &HyprlandCfg::default(),
            &BarCfg::default(),
        );
        assert!(s.contains("hl.on(\"hyprland.shutdown\""));
        assert!(s.contains("hyprsimple-core session-end"));
        // Plus de règle de position : le panneau se place lui-même (layer-shell).
        assert!(!s.contains("name = \"hyprsimple-panel\""));
    }

    #[test]
    fn official_defaults_are_kept_and_hyprland_own_background_is_off() {
        let s = generate(
            &ThemeCfg::default(),
            &HyprlandCfg::default(),
            &BarCfg::default(),
        );
        assert!(
            s.contains("force_default_wallpaper = 0, disable_hyprland_logo = true, vrr = 2"),
            "{s}"
        );
        assert!(s.contains("suppress_event = \"maximize\""), "{s}");
        assert!(
            s.contains(
                "xwayland = true, float = true, fullscreen = false, pin = false }, no_focus = true"
            ),
            "{s}"
        );
        // Un seul hl.config : `misc` y est inclus, pas dans un second appel.
        assert_eq!(s.matches("hl.config({").count(), 1, "{s}");
    }

    #[test]
    fn blur_also_covers_the_bar_and_the_launcher_only_when_the_theme_blurs() {
        let with = |blur: bool| {
            generate(
                &ThemeCfg {
                    blur,
                    ..ThemeCfg::default()
                },
                &HyprlandCfg::default(),
                &BarCfg::default(),
            )
        };
        let on = with(true);
        assert!(
            on.contains("match = { namespace = \"^ironbar$\" }, blur = true, ignore_alpha = 0.2"),
            "{on}"
        );
        assert!(on.contains("namespace = \"^launcher$\""), "{on}");
        assert!(!with(false).contains("hl.layer_rule"));
    }

    #[test]
    fn fullscreen_windows_inhibit_idle() {
        let s = generate(
            &ThemeCfg::default(),
            &HyprlandCfg::default(),
            &Default::default(),
        );
        assert!(s.contains("idle_inhibit = \"fullscreen\""), "{s}");
    }

    #[test]
    fn floating_mode_adds_a_float_rule_only_when_asked() {
        let tiled = generate(
            &ThemeCfg::default(),
            &HyprlandCfg::default(),
            &BarCfg::default(),
        );
        assert!(!tiled.contains("hyprsimple-floating"));
        let h = HyprlandCfg {
            window_mode: WindowMode::Floating,
            ..HyprlandCfg::default()
        };
        let s = generate(&ThemeCfg::default(), &h, &BarCfg::default());
        assert!(s.contains(
            "hl.window_rule({ name = \"hyprsimple-floating\", match = { class = \".*\" }, float = true })"
        ));
    }

    #[test]
    fn hyprshot_popup_is_floating() {
        let s = generate(
            &ThemeCfg::default(),
            &HyprlandCfg::default(),
            &BarCfg::default(),
        );
        assert!(s.contains("name = \"hyprsimple-hyprshot\", match = { class = \"^hyprsimple-capture$\" }, float = true"));
        assert!(s.contains("name = \"hyprsimple-askpass\", match = { class = \"^hyprsimple-askpass$\" }, float = true"));
    }

    #[test]
    fn monitors_and_disabled_animations() {
        let mut h = HyprlandCfg::default();
        h.animations.enabled = false;
        h.monitors = vec![
            Monitor {
                name: "DP-1".into(),
                mode: "1920x1080@144".into(),
                position: "0x0".into(),
                scale: 1.5,
                disabled: false,
            },
            Monitor {
                name: "HDMI-A-1".into(),
                mode: "preferred".into(),
                position: "auto".into(),
                scale: 1.0,
                disabled: true,
            },
        ];
        let s = generate(&ThemeCfg::default(), &h, &BarCfg::default());
        assert!(s.contains(
            "output = \"DP-1\", mode = \"1920x1080@144\", position = \"0x0\", scale = \"1.5\""
        ));
        assert!(s.contains("output = \"HDMI-A-1\", disabled = true"));
        assert!(s.contains("enabled = false"));
        assert!(!s.contains("hl.curve"));
    }

    #[test]
    fn max_mode_is_never_sent_to_hyprland_as_is() {
        let h = HyprlandCfg {
            monitors: vec![Monitor {
                name: "DP-2".into(),
                mode: "max".into(),
                position: "auto".into(),
                scale: 1.0,
                disabled: false,
            }],
            ..HyprlandCfg::default()
        };
        let s = generate(&ThemeCfg::default(), &h, &BarCfg::default());
        assert!(s.contains("output = \"DP-2\", mode = \"preferred\""));
        assert!(!s.contains("\"max\""));
    }

    #[test]
    fn titlebars_use_hyprctl_never_lua_config_keys() {
        let t = ThemeCfg::default();
        let on = generate(&t, &HyprlandCfg::default(), &BarCfg::default());
        // Les clés du plugin ne doivent jamais apparaître dans hl.config (sinon « unknown config key »).
        assert!(!on.contains("hl.config({ plugin"));
        assert!(!on.contains("hl.plugin.hyprbars"));
        assert!(on.contains("hyprpm reload -n") && on.contains("plugin:hyprbars:bar_height"));
        assert!(on.contains("mouse:272") && on.contains("resize_on_border"));
        let off = HyprlandCfg {
            titlebars: false,
            ..HyprlandCfg::default()
        };
        assert!(!generate(&t, &off, &BarCfg::default()).contains("hyprbars"));
    }

    #[test]
    fn cursor_only_when_chosen() {
        let t = ThemeCfg::default();
        assert!(!generate(&t, &HyprlandCfg::default(), &BarCfg::default()).contains("setcursor"));
        let h = HyprlandCfg {
            cursor_theme: "Adwaita".into(),
            cursor_size: 28,
            ..HyprlandCfg::default()
        };
        assert!(generate(&t, &h, &BarCfg::default()).contains("hyprctl setcursor Adwaita 28"));
    }

    #[test]
    fn media_keys_work_locked_and_repeat() {
        let s = generate(
            &ThemeCfg::default(),
            &HyprlandCfg::default(),
            &BarCfg::default(),
        );
        assert!(s.contains("hl.bind(\"XF86AudioRaiseVolume\", hl.dsp.exec_cmd(\"wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+"));
        assert!(s.contains("5%+ || pactl set-sink-volume @DEFAULT_SINK@ +5%\"), { locked = true, repeating = true })"));
        assert!(s.contains(
            "toggle || pactl set-sink-mute @DEFAULT_SINK@ toggle\"), { locked = true })"
        ));
        // Les autres raccourcis restent sans option.
        assert!(s.contains("hl.bind(\"SUPER + Q\", hl.dsp.window.close())"));
    }

    #[test]
    fn window_management_and_screen_options() {
        let mut h = HyprlandCfg::default();
        let s = generate(&ThemeCfg::default(), &h, &BarCfg::default());
        for line in [
            "hl.bind(\"SUPER + left\", hl.dsp.focus({ direction = \"left\" }))",
            "hl.bind(\"SUPER + SHIFT + up\", hl.dsp.window.move({ direction = \"up\" }))",
            "hl.bind(\"SUPER + S\", hl.dsp.workspace.toggle_special(\"tiroir\"))",
            "hl.bind(\"SUPER + mouse_down\", hl.dsp.focus({ workspace = \"e+1\" }))",
            "render = { direct_scanout = 0 }",
        ] {
            assert!(s.contains(line), "{line}\n{s}");
        }
        h.vrr = "off".into();
        h.direct_scanout = true;
        let s = generate(&ThemeCfg::default(), &h, &BarCfg::default());
        assert!(
            s.contains("vrr = 0") && s.contains("direct_scanout = 2"),
            "{s}"
        );
    }

    #[test]
    fn gestures_step_aside_for_the_users_own() {
        assert!(gestures().contains("action = \"special\", workspace_name = \"tiroir\""));
        let dir = std::env::temp_dir().join(format!("hys-gest-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("hyprsimple")).unwrap();
        std::fs::write(dir.join("hyprsimple/generated.lua"), gestures()).unwrap();
        std::fs::write(dir.join("hyprland.lua"), "-- hl.gesture({})\n").unwrap();
        assert!(!user_has_gestures(&dir, 2));
        std::fs::create_dir_all(dir.join("conf")).unwrap();
        std::fs::write(dir.join("conf/input.lua"), "hl.gesture({ fingers = 3 })\n").unwrap();
        assert!(user_has_gestures(&dir, 2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn monocle_cycles_windows_instead_of_looking_sideways() {
        let mut h = HyprlandCfg {
            layout: "monocle".into(),
            ..Default::default()
        };
        let s = generate(&ThemeCfg::default(), &h, &BarCfg::default());
        assert!(
            s.contains("hl.bind(\"SUPER + right\", hl.dsp.layout(\"cyclenext\"))"),
            "{s}"
        );
        // En fenêtres flottantes, la disposition ne cache rien : directions normales.
        h.window_mode = WindowMode::Floating;
        let s = generate(&ThemeCfg::default(), &h, &BarCfg::default());
        assert!(!s.contains("cyclenext"), "{s}");
    }

    #[test]
    fn strings_cannot_escape_literals() {
        assert_eq!(q("a\"b\\c\nd"), "\"a\\\"b\\\\cd\"");
        let h = HyprlandCfg {
            binds: vec![Bind {
                mods: String::new(),
                key: "X".into(),
                action: BindAction::Exec,
                arg: "a\"); os.execute(\"x".into(),
            }],
            ..HyprlandCfg::default()
        };
        let s = generate(&ThemeCfg::default(), &h, &BarCfg::default());
        assert!(
            s.contains("hl.exec_cmd(\"a\\\"); os.execute(\\\"x\")")
                || s.contains("hl.dsp.exec_cmd(\"a\\\"); os.execute(\\\"x\")")
        );
    }

    /// Si `luac` est installé, le fichier généré doit être du Lua syntaxiquement valide.
    #[test]
    fn output_is_valid_lua_when_luac_available() {
        let Ok(luac) = which("luac5.4").or_else(|()| which("luac")) else {
            return;
        };
        let h = HyprlandCfg {
            cursor_theme: "Bibata-Modern-Ice".into(),
            ..HyprlandCfg::default()
        };
        let s = generate(&ThemeCfg::default(), &h, &BarCfg::default());
        let f = std::env::temp_dir().join(format!("hs-gen-{}.lua", std::process::id()));
        std::fs::write(&f, s).unwrap();
        let out = std::process::Command::new(luac)
            .arg("-p")
            .arg(&f)
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&f);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn which(bin: &str) -> Result<String, ()> {
        std::process::Command::new(bin)
            .arg("-v")
            .output()
            .map(|_| bin.to_string())
            .map_err(|_| ())
    }

    #[test]
    fn a_second_accent_makes_a_gradient_and_glow_lights_only_the_active_window() {
        let mut t = ThemeCfg::default();
        let plain = generate(&t, &HyprlandCfg::default(), &BarCfg::default());
        assert!(plain.contains("shadow = { enabled = false }"));
        assert!(!plain.contains("angle = 45"));
        t.accent2 = "#ff2a7f".into();
        t.glow = true;
        let lit = generate(&t, &HyprlandCfg::default(), &BarCfg::default());
        assert!(lit.contains("angle = 45"));
        assert!(lit.contains("shadow = { enabled = true"));
        assert!(lit.contains(r#"color_inactive = "rgba(00000000)""#));
    }
}
