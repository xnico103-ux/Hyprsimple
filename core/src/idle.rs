//! Génère `generated/hypridle.conf` depuis `core.toml` : verrouillage, extinction des écrans et mise
//! en veille après inactivité. Hypridle (service `hyprsimple-idle`) lit ce fichier.
use protocols::config::CoreCfg;
use std::fmt::Write;

pub fn config(c: &CoreCfg) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "# Généré par Hyprsimple : ne pas modifier.");
    let _ = writeln!(
        o,
        "general {{\n    # Écran de verrouillage généré depuis le thème (repli : config par défaut de Hyprlock).\n    \
         lock_cmd = pidof hyprlock || {{ f=\"${{XDG_CONFIG_HOME:-$HOME/.config}}/hyprsimple/generated/hyprlock.conf\"; [ -f \"$f\" ] && hyprlock -c \"$f\" || hyprlock; }}\n    \
         before_sleep_cmd = loginctl lock-session\n    \
         after_sleep_cmd = hyprsimple-core dispatch dpms-on\n}}"
    );
    let mut listener = |minutes: u32, on_timeout: &str, on_resume: Option<&str>| {
        if minutes == 0 {
            return;
        }
        let _ = writeln!(o, "\nlistener {{\n    timeout = {}", minutes * 60);
        let _ = writeln!(o, "    on-timeout = {on_timeout}");
        if let Some(r) = on_resume {
            let _ = writeln!(o, "    on-resume = {r}");
        }
        let _ = writeln!(o, "}}");
    };
    listener(c.lock_after, "loginctl lock-session", None);
    // Le fond d'écran animé est suspendu tant que les écrans sont éteints.
    listener(
        c.screen_off_after,
        "hyprsimple-core dispatch dpms-off && hyprsimple-core wallpaper pause",
        Some("hyprsimple-core dispatch dpms-on && hyprsimple-core wallpaper resume"),
    );
    listener(c.suspend_after, "systemctl suspend", None);
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeouts_are_in_seconds_and_zero_disables() {
        let s = config(&CoreCfg {
            lock_after: 2,
            screen_off_after: 0,
            suspend_after: 30,
            ..Default::default()
        });
        assert!(s.contains("timeout = 120"), "{s}");
        assert!(s.contains("timeout = 1800"), "{s}");
        assert!(!s.contains("dpms-off"), "{s}");
        assert_eq!(s.matches("listener {").count(), 2);
        assert!(s.contains("before_sleep_cmd = loginctl lock-session"));
    }
}
