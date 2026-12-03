-- Config Hyprland minimale pour Hyprsimple (Hyprland >= 0.55, format Lua).
-- Tout ce qui est personnalisable vient de hyprsimple/generated.lua, réécrit par
-- `hyprsimple-core` (ou l'interface). Chaque require est un scope séparé : une erreur
-- dans le fichier généré n'empêche pas le reste de cette config de se charger.
-- Le fichier doit exister : `hyprsimple-core generate` le crée (fait par install.sh).
require("hyprsimple/generated")

-- Ajoutez ici vos propres réglages (entrées clavier, règles de fenêtres…).
hl.env("XCURSOR_SIZE", "24")
