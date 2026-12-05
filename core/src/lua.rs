//! Génère `hyprsimple/generated.lua` (config Lua de Hyprland ≥ 0.55) depuis `theme.toml`
//! et `hyprland.toml`. Toute la connaissance de la syntaxe `hl.*` est ici et seulement ici.
//!
//! Les valeurs ont déjà été validées par `protocols::config` (pas de guillemet, d'antislash
//! ni de saut de ligne) ; `q()` échappe malgré tout, par défense en profondeur.
use protocols::config::{BindAction, HyprlandCfg, ThemeCfg, WindowMode};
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
    parts.push(key);
    parts.join(" + ")
}

pub fn generate(theme: &ThemeCfg, h: &HyprlandCfg) -> String {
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
    let _ = writeln!(w, "local launcher = {}\n", q(&h.launcher));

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
                q(&m.mode),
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
    let _ = writeln!(
        w,
        "    [\"col.active_border\"] = {},",
        q(&color(&theme.accent))
    );
    let _ = writeln!(
        w,
        "    [\"col.inactive_border\"] = {},",
        q(&color(&theme.border_inactive))
    );
    let _ = writeln!(w, "    layout = {},", q(&h.layout));
    // Redimensionner une fenêtre flottante en saisissant son bord.
    let _ = writeln!(w, "    resize_on_border = true,");
    let _ = writeln!(w, "  }},");
    let _ = writeln!(
        w,
        "  input = {{ kb_layout = {}, kb_variant = {} }},",
        q(&crate::system::keyboard(&h.keyboard_layout)),
        q(&h.keyboard_variant)
    );
    let _ = writeln!(w, "  decoration = {{");
    let _ = writeln!(w, "    rounding = {},", theme.rounding);
    let _ = writeln!(w, "    active_opacity = 1.0,");
    let _ = writeln!(w, "    inactive_opacity = {:.2},", theme.opacity);
    let _ = writeln!(w, "    blur = {{ enabled = {} }},", theme.blur);
    let _ = writeln!(w, "  }},");
    let _ = writeln!(w, "}})\n");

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

    let _ = writeln!(w);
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
            BindAction::Exit => "hl.dsp.exit()".into(),
        };
        let _ = writeln!(w, "hl.bind({keys}, {disp})");
    }

    let _ = writeln!(
        w,
        "\n-- Les services Hyprsimple sont des services systemd utilisateur indépendants."
    );
    let _ = writeln!(w, "hl.on(\"hyprland.start\", function()");
    let _ = writeln!(
        w,
        "  hl.exec_cmd(\"dbus-update-activation-environment --systemd WAYLAND_DISPLAY XDG_CURRENT_DESKTOP HYPRLAND_INSTANCE_SIGNATURE\")"
    );
    let _ = writeln!(
        w,
        "  hl.exec_cmd(\"systemctl --user start hyprsimple.target\")"
    );
    if h.titlebars && h.window_mode == WindowMode::Floating {
        // hyprbars est un plugin optionnel : tout est protégé par pcall, son absence ne casse rien.
        // Le plugin n'existe qu'après `hyprpm reload` : réglages et boutons passent par hyprctl.
        let ctl = |k: &str, v: &str| format!("hyprctl keyword plugin:hyprbars:{k} '{v}'");
        let cmds = [
            "hyprpm reload -n".to_string(),
            ctl("bar_height", "26"),
            ctl("bar_color", &color(&theme.surface)),
            ctl("col.text", &color(&theme.foreground)),
            ctl("bar_precedence_over_border", "true"),
            ctl("on_double_click", "hyprctl dispatch fullscreen 1"),
            ctl(
                "hyprbars-button",
                &format!(
                    "{},14,✕,hyprctl dispatch killactive,{}",
                    color(&theme.danger),
                    color(&theme.background)
                ),
            ),
            ctl(
                "hyprbars-button",
                &format!(
                    "{},14,▢,hyprctl dispatch fullscreen 1,{}",
                    color(&theme.accent),
                    color(&theme.background)
                ),
            ),
        ];
        let script = cmds.join("; ").replace('\\', "\\\\").replace('"', "\\\"");
        let _ = writeln!(w, "  hl.exec_cmd(\"sh -c \\\"{script}\\\"\")");
    }
    let _ = writeln!(w, "end)");
    if h.titlebars && h.window_mode == WindowMode::Floating {
        let _ = writeln!(
            w,
            "\n-- Barre de titre des fenêtres flottantes (plugin hyprbars, facultatif)."
        );
        let _ = writeln!(w, "pcall(function()");
        let _ = writeln!(
            w,
            "  hl.config({{ plugin = {{ hyprbars = {{ bar_height = 26, bar_color = {}, col_text = {}, bar_title_enabled = true, bar_precedence_over_border = true, on_double_click = \"hyprctl dispatch fullscreen 1\" }} }} }})",
            q(&color(&theme.surface)),
            q(&color(&theme.foreground))
        );
        let _ = writeln!(
            w,
            "  hl.plugin.hyprbars.add_button({{ bg_color = {}, fg_color = {}, size = 14, icon = \"✕\", action = \"hyprctl dispatch killactive\" }})",
            q(&color(&theme.danger)),
            q(&color(&theme.background))
        );
        let _ = writeln!(
            w,
            "  hl.plugin.hyprbars.add_button({{ bg_color = {}, fg_color = {}, size = 14, icon = \"▢\", action = \"hyprctl dispatch fullscreen 1\" }})",
            q(&color(&theme.accent)),
            q(&color(&theme.background))
        );
        let _ = writeln!(w, "end)");
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocols::config::{Bind, Monitor};

    #[test]
    fn default_output_has_expected_calls() {
        let s = generate(&ThemeCfg::default(), &HyprlandCfg::default());
        assert!(s.contains("[\"col.active_border\"] = \"rgba(89b4faff)\""));
        assert!(s.contains("kb_layout = \""));
        assert!(s.contains("hl.bind(\"SUPER + Return\", hl.dsp.exec_cmd(terminal))"));
        assert!(
            s.contains("hl.bind(\"SUPER + SHIFT + 3\", hl.dsp.window.move({ workspace = \"3\" }))")
        );
        assert!(s.contains("hl.dsp.exit()"));
        assert!(s.contains("hyprland.start"));
        assert!(s.contains("inactive_opacity = 0.95"));
    }

    #[test]
    fn floating_mode_adds_a_float_rule_only_when_asked() {
        let tiled = generate(&ThemeCfg::default(), &HyprlandCfg::default());
        assert!(!tiled.contains("hl.window_rule"));
        let h = HyprlandCfg {
            window_mode: WindowMode::Floating,
            ..HyprlandCfg::default()
        };
        let s = generate(&ThemeCfg::default(), &h);
        assert!(s.contains(
            "hl.window_rule({ name = \"hyprsimple-floating\", match = { class = \".*\" }, float = true })"
        ));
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
        let s = generate(&ThemeCfg::default(), &h);
        assert!(s.contains(
            "output = \"DP-1\", mode = \"1920x1080@144\", position = \"0x0\", scale = \"1.5\""
        ));
        assert!(s.contains("output = \"HDMI-A-1\", disabled = true"));
        assert!(s.contains("enabled = false"));
        assert!(!s.contains("hl.curve"));
    }

    #[test]
    fn titlebars_only_in_floating_mode() {
        let t = ThemeCfg::default();
        let tiled = generate(&t, &HyprlandCfg::default());
        assert!(!tiled.contains("hyprbars"));
        assert!(tiled.contains("mouse:272") && tiled.contains("resize_on_border"));
        let h = HyprlandCfg {
            window_mode: WindowMode::Floating,
            ..HyprlandCfg::default()
        };
        let f = generate(&t, &h);
        assert!(f.contains("hyprpm reload -n") && f.contains("hl.plugin.hyprbars.add_button"));
        let off = HyprlandCfg {
            titlebars: false,
            ..h
        };
        assert!(!generate(&t, &off).contains("hyprbars"));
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
        let s = generate(&ThemeCfg::default(), &h);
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
        let s = generate(&ThemeCfg::default(), &HyprlandCfg::default());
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
}
