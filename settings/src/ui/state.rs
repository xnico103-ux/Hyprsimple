//! État de la fenêtre, partagé entre les fonctions de rappel.

use super::*;

pub(super) struct State {
    pub(super) session: Session,
    pub(super) env: Env,
    /// La fenêtre prend les couleurs du thème actif (sauf si --scheme est donné).
    pub(super) skin: bool,
    /// Fond d'un pack mis dans le brouillon par « Utiliser », et celui qu'il remplace.
    pub(super) pack_wallpaper: Option<PackWallpaper>,
}

impl State {
    /// Valide et applique un composant, puis met le brouillon à jour.
    pub(super) fn apply(&mut self, comp: Comp) -> Result<crate::service::Via, String> {
        let toml = self.session.toml(comp)?;
        let via = self.env.apply(&self.session.profile, comp, &toml)?;
        self.session.mark_applied(comp);
        // Le fichier écrit pointe vers la copie : le champ affiche ce qui est réellement lu.
        if comp == Comp::Wallpaper {
            self.reload(comp);
        }
        Ok(via)
    }

    /// Relit un composant sur le disque, sans toucher aux autres brouillons.
    pub(super) fn reload(&mut self, comp: Comp) {
        let l = store::load_as(&self.env.root, Some(&self.session.profile));
        let fresh = Session::new(&l.wallpaper, &l.theme, &l.bar, &l.hyprland, &l.core);
        self.session.revert_component(comp, &fresh);
    }

    /// Le brouillon contient-il encore le fond mis par « Utiliser » ?
    pub(super) fn has_pack_wallpaper(&self) -> bool {
        self.pack_wallpaper
            .as_ref()
            .is_some_and(|p| self.session.draft.get("wallpaper.path") == p.path)
    }

    /// Choisit (ou abandonne) le fond d'un pack dans le brouillon.
    pub(super) fn set_pack_wallpaper(&mut self, wallpaper: Option<String>) {
        // Le fond du thème essayé juste avant ne doit pas rester.
        let ours = self.has_pack_wallpaper();
        if let Some(old) = self.pack_wallpaper.take().filter(|_| ours) {
            self.session.draft.set("wallpaper.path", &old.previous.0);
            self.session.draft.set("wallpaper.kind", &old.previous.1);
        }
        let Some(path) = wallpaper else { return };
        let d = &mut self.session.draft;
        let previous = (
            d.get("wallpaper.path").to_string(),
            d.get("wallpaper.kind").to_string(),
        );
        d.set("wallpaper.path", &path);
        d.set("wallpaper.kind", "auto");
        self.pack_wallpaper = Some(PackWallpaper { path, previous });
    }
}

pub(super) struct PackWallpaper {
    pub(super) path: String,
    pub(super) previous: (String, String),
}

pub(super) type Shared = Rc<RefCell<State>>;

thread_local! {
    /// État accessible depuis la boucle d'événements (résultat du sélecteur de fichier).
    pub(super) static STATE: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_wallpaper_follows_the_theme_being_tried() {
        let mut st = State {
            session: Session::new(
                &Default::default(),
                &Default::default(),
                &Default::default(),
                &Default::default(),
                &Default::default(),
            ),
            env: Env::from_system(),
            skin: false,
            pack_wallpaper: None,
        };
        st.session.draft.set("wallpaper.path", "/a.png");
        st.session.draft.set("wallpaper.kind", "image");
        st.set_pack_wallpaper(Some("/pack.mp4".into()));
        assert!(st.has_pack_wallpaper());
        assert_eq!(st.session.draft.get("wallpaper.kind"), "auto");
        // Un thème sans fond rend celui d'avant.
        st.set_pack_wallpaper(None);
        assert_eq!(st.session.draft.get("wallpaper.path"), "/a.png");
        assert_eq!(st.session.draft.get("wallpaper.kind"), "image");
        // Un fond choisi à la main après « Utiliser » n'est jamais écrasé.
        st.set_pack_wallpaper(Some("/pack.mp4".into()));
        st.session.draft.set("wallpaper.path", "/mine.png");
        st.set_pack_wallpaper(None);
        assert_eq!(st.session.draft.get("wallpaper.path"), "/mine.png");
    }
}
