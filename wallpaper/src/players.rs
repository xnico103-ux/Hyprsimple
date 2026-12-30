//! Contenus partagés : les écrans qui affichent la même source utilisent le même décodeur et les
//! mêmes textures, au lieu d'un exemplaire chacun.
use crate::content::{self, Content, Env, Gfx};
use protocols::config::{Kind, Source};
use protocols::{Health, Media};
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
    pub fn acquire(&mut self, gfx: Option<Gfx>, src: &Source, env: &Env) -> Id {
        let key = Key::new(src, env.hw_decode);
        if let Some(p) = self.list.iter().find(|p| !p.retired && p.key == key) {
            return p.id;
        }
        let (content, loaded) = content::load(gfx, src, env);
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

    /// Fichier, lisibilité et caractéristiques du contenu `id`.
    pub fn describe(&self, id: Id) -> Option<(&str, bool, Media)> {
        let p = self.list.iter().find(|p| p.id == id)?;
        let path = p.key.path.as_deref().unwrap_or_default();
        let mut media = p.content.info();
        // Le fond uni de remplacement ne sait rien : la vidéo ou le shader attendu est en panne.
        if p.failed && matches!(p.key.kind, Some(Kind::Video | Kind::Shader)) {
            media.health = Some(Health::Broken);
        }
        Some((path, !p.failed, media))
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

    /// Libère les contenus qu'aucun écran n'affiche. `gl` : le contexte actif, s'il y en a un.
    pub fn retain(&mut self, gl: Option<&glow::Context>, used: impl Fn(Id) -> bool) {
        self.list.retain_mut(|p| {
            let keep = used(p.id);
            if !keep {
                p.content.destroy(gl);
            }
            keep
        });
    }

    /// Applique à chaque contenu ce que veulent ses écrans. `users` donne, pour un contenu, un
    /// `User` par écran qui l'affiche : il ne s'arrête que si tous sont en pause, suit le plus
    /// rapide et garde assez de pixels pour le plus grand.
    pub fn sync<I>(&mut self, now: Instant, users: impl Fn(Id) -> I)
    where
        I: Iterator<Item = User>,
    {
        for p in &mut self.list {
            let User { paused, fps, size } = combine(users(p.id));
            p.content.set_max_fps(fps);
            p.content.set_screen_size(size);
            if paused != p.paused {
                p.paused = paused;
                p.content.set_paused(paused, now);
            }
        }
    }
}

/// Ce qu'un écran attend du contenu qu'il affiche.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct User {
    pub paused: bool,
    pub fps: u32,
    /// Taille native en pixels.
    pub size: (u32, u32),
}

/// Tous en pause, cadence la plus élevée, plus grandes largeur et hauteur.
fn combine(users: impl Iterator<Item = User>) -> User {
    let none = User {
        paused: true,
        fps: 1,
        size: (0, 0),
    };
    users.fold(none, |all, u| User {
        paused: all.paused && u.paused,
        fps: all.fps.max(u.fps),
        size: (all.size.0.max(u.size.0), all.size.1.max(u.size.1)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(paused: bool, fps: u32, size: (u32, u32)) -> User {
        User { paused, fps, size }
    }

    #[test]
    fn a_shared_player_serves_its_most_demanding_screens() {
        let a = user(true, 30, (1920, 1080));
        let b = user(false, 60, (1080, 1920));
        assert_eq!(combine([a, b].into_iter()), user(false, 60, (1920, 1920)));
        assert!(combine([a, a].into_iter()).paused);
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
