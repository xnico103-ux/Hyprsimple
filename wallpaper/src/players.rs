//! Contenus partagés : les écrans qui affichent la même source utilisent le même décodeur et les
//! mêmes textures, au lieu d'un exemplaire chacun.
use crate::content::{self, Content, Env};
use crate::render::Renderer;
use protocols::config::{Kind, Source};
use std::time::Instant;

/// Ce qui distingue deux contenus. Ajustement et cadence sont propres à l'écran : ils n'en
/// font pas partie, les changer ne relance donc pas la vidéo.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    path: Option<String>,
    kind: Option<Kind>,
    hw_decode: bool,
}

impl Key {
    fn new(src: &Source, hw_decode: bool) -> Self {
        Self {
            path: src.path.clone(),
            kind: src.resolved_kind(),
            hw_decode,
        }
    }
}

pub type Id = u64;

pub struct Player {
    id: Id,
    key: Key,
    pub content: Box<dyn Content>,
    /// La source n'a pas pu être lue : à retenter au prochain rechargement.
    failed: bool,
    /// Ne doit plus être attribué à un écran.
    retired: bool,
    paused: bool,
}

#[derive(Default)]
pub struct Players {
    list: Vec<Player>,
    next_id: Id,
}

impl Players {
    /// Contenu affichant `src` : celui qui existe déjà, sinon il est chargé.
    pub fn acquire(&mut self, gl: &glow::Context, r: &Renderer, src: &Source, env: &Env) -> Id {
        let key = Key::new(src, env.hw_decode);
        if let Some(p) = self.list.iter().find(|p| !p.retired && p.key == key) {
            return p.id;
        }
        let (content, loaded) = content::load(gl, r, src, env);
        self.next_id += 1;
        self.list.push(Player {
            id: self.next_id,
            key,
            content,
            failed: !loaded,
            retired: false,
            paused: false,
        });
        // L'image décodée vient d'être libérée : on la rend au système plutôt que de la laisser
        // dans le tas de glibc (plusieurs dizaines de Mo pour un fond 4K).
        unsafe { libc::malloc_trim(0) };
        self.next_id
    }

    pub fn get_mut(&mut self, id: Id) -> Option<&mut Player> {
        self.list.iter_mut().find(|p| p.id == id)
    }

    /// Les sources illisibles seront rechargées (fichier ajouté ou corrigé depuis).
    pub fn retire_failed(&mut self) {
        for p in &mut self.list {
            p.retired |= p.failed;
        }
    }

    /// Libère les contenus qu'aucun écran n'affiche. Un contexte GL doit être actif.
    pub fn retain(&mut self, gl: &glow::Context, used: impl Fn(Id) -> bool) {
        self.list.retain_mut(|p| {
            let keep = used(p.id);
            if !keep {
                p.content.destroy(gl);
            }
            keep
        });
    }

    /// Applique à chaque contenu la pause et la cadence voulues par ses écrans. `users` donne,
    /// pour un contenu, `(en pause, cadence)` de chaque écran qui l'affiche : il ne s'arrête que
    /// si tous sont en pause, et suit le plus rapide.
    pub fn sync<I>(&mut self, now: Instant, users: impl Fn(Id) -> I)
    where
        I: Iterator<Item = (bool, u32)>,
    {
        for p in &mut self.list {
            let (paused, fps) = combine(users(p.id));
            p.content.set_max_fps(fps);
            if paused != p.paused {
                p.paused = paused;
                p.content.set_paused(paused, now);
            }
        }
    }
}

/// `(tous en pause, cadence la plus élevée)`.
fn combine(users: impl Iterator<Item = (bool, u32)>) -> (bool, u32) {
    users.fold((true, 1), |(all, max), (paused, fps)| {
        (all && paused, max.max(fps))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_pauses_only_when_every_screen_does() {
        assert_eq!(combine([(true, 30), (false, 60)].into_iter()), (false, 60));
        assert_eq!(combine([(true, 30), (true, 24)].into_iter()), (true, 30));
    }

    #[test]
    fn fit_and_fps_do_not_reload_the_source() {
        let a = Source {
            path: Some("/a/v.mp4".into()),
            ..Source::default()
        };
        let mut b = a.clone();
        b.fps = 60;
        assert_eq!(Key::new(&a, true), Key::new(&b, true));
        assert_ne!(Key::new(&a, true), Key::new(&a, false));
    }
}
