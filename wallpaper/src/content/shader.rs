//! Shader GLSL plein écran (style Shadertoy ou GLSL ES brut).
use super::Content;
use crate::render::{self, Renderer};
use glow::HasContext;
use protocols::config::Fit;
use protocols::{Health, Media};
use std::time::{Duration, Instant};

/// Complète le source utilisateur (GLSL ES 1.00).
/// - style Shadertoy (`mainImage`) : on ajoute précision, `iResolution`, `iTime` et `main` ;
/// - sinon (`void main`) : le fichier est pris tel quel, avec seulement une précision par défaut
///   s'il n'en déclare aucune ; il peut déclarer lui-même `uniform vec3 iResolution; uniform float iTime;`.
pub fn wrap_fragment(user: &str) -> String {
    let precision = if user.contains("precision ") {
        ""
    } else {
        "precision highp float;\n"
    };
    if user.contains("mainImage") {
        format!(
            "{precision}uniform vec3 iResolution;\nuniform float iTime;\n#line 1\n{user}\n\
             void main() {{ vec4 c = vec4(0.0); mainImage(c, gl_FragCoord.xy); gl_FragColor = vec4(c.rgb, 1.0); }}\n"
        )
    } else {
        format!("{precision}#line 1\n{user}\n")
    }
}

pub struct ShaderContent {
    prog: glow::Program,
    time: Option<glow::UniformLocation>,
    res: Option<glow::UniformLocation>,
    /// Temps déjà écoulé hors pause, et début de la période en cours.
    acc: Duration,
    running_since: Option<Instant>,
    paused: bool,
}

impl ShaderContent {
    pub fn new(gl: &glow::Context, path: &str) -> Result<Self, String> {
        let user = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let prog = render::compile(gl, render::VERT_FULL, &wrap_fragment(&user))
            .map_err(|log| format!("compilation du shader:\n{log}"))?;
        unsafe {
            Ok(Self {
                time: gl.get_uniform_location(prog, "iTime"),
                res: gl.get_uniform_location(prog, "iResolution"),
                prog,
                acc: Duration::ZERO,
                running_since: None,
                paused: false,
            })
        }
    }
    fn elapsed(&self, now: Instant) -> f32 {
        let run = self
            .running_since
            .map_or(Duration::ZERO, |s| now.saturating_duration_since(s));
        (self.acc + run).as_secs_f32()
    }
}

impl Content for ShaderContent {
    fn info(&self) -> Media {
        Media {
            route: Some("Shader calculé par la carte graphique".into()),
            health: Some(Health::Hardware),
            ..Media::default()
        }
    }
    fn paint(&mut self, gl: &glow::Context, r: &Renderer, view: (u32, u32), _: Fit, now: Instant) {
        if !self.paused {
            self.running_since.get_or_insert(now);
        }
        unsafe {
            gl.use_program(Some(self.prog));
            gl.uniform_1_f32(self.time.as_ref(), self.elapsed(now));
            gl.uniform_3_f32(self.res.as_ref(), view.0 as f32, view.1 as f32, 1.0);
        }
        r.draw_full(gl, self.prog);
    }
    fn next_change(&mut self, now: Instant) -> Option<Instant> {
        // Animation continue : la cadence est plafonnée par fps (voir main).
        (!self.paused).then_some(now)
    }
    fn set_paused(&mut self, paused: bool, now: Instant) {
        self.paused = paused;
        if paused {
            if let Some(s) = self.running_since.take() {
                self.acc += now.saturating_duration_since(s);
            }
        } else {
            self.running_since = Some(now);
        }
    }
    fn destroy(&mut self, gl: Option<&glow::Context>) {
        if let Some(gl) = gl {
            unsafe { gl.delete_program(self.prog) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadertoy_shader_is_wrapped() {
        let s = wrap_fragment(
            "void mainImage(out vec4 c, in vec2 p){ c = vec4(p / iResolution.xy, 0., 1.); }",
        );
        assert!(s.contains("uniform float iTime;"));
        assert!(s.contains("void main()"));
        assert!(s.starts_with("precision highp float;"));
    }

    #[test]
    fn raw_shader_is_left_alone() {
        let src = "precision mediump float;\nvoid main(){ gl_FragColor = vec4(1.); }";
        let s = wrap_fragment(src);
        assert!(!s.contains("mainImage") && !s.contains("uniform float iTime"));
        assert_eq!(s.matches("precision").count(), 1);
    }
}
