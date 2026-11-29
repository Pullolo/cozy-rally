//! Fireworks that write words in the sky (event races' finish show, see special_mode).
//!
//! Each word: a volley of shells rises, bursts, and the sparks fly to the dots of the word
//! (dotfont.rs) on a vertical plane, hang there twinkling, then drift down and fade. Words
//! follow one another. Everything is a pure function of the show clock, so there is no
//! particle state to step: cheap, and identical in every viewport.
use crate::dotfont;
use crate::render::gpu::{DrawParams, Environment, Gpu, View};
use crate::render::mesh::Vertex;
use macroquad::math::{Mat4, Vec3};

const PASTEL_FIRE: [[f32; 3]; 6] = [[1.0, 0.32, 0.45], [1.0, 0.78, 0.2], [0.3, 0.72, 1.0], [0.68, 0.42, 1.0], [0.4, 0.95, 0.55], [1.0, 0.55, 0.25]];
/// Seconds from the first launch to the word being complete
const FORM: f32 = 1.75;
/// Word lifetime: rise, burst, form, hold, fall
const WORD_LIFE: f32 = 6.0;
/// Next word starts this long after the previous one
const WORD_GAP: f32 = 4.6;

struct Shell {
    from: Vec3,
    burst: Vec3,
    launch: f32,
    color: [f32; 3],
    /// Free sparks of the burst: direction (unit) and speed
    sparks: Vec<(Vec3, f32)>,
}

struct Dot {
    target: Vec3,
    shell: usize,
    color: [f32; 3],
    seed: f32,
}

struct Word {
    t0: f32,
    /// Glow radius of a letter dot (follows the dot spacing so letters stay crisp)
    dot_r: f32,
    shells: Vec<Shell>,
    dots: Vec<Dot>,
}

pub struct Show {
    words: Vec<Word>,
    /// Session time the show started
    pub start: f32,
    /// Booms already played (one per shell)
    booms: usize,
}

fn h(a: f32, b: f32) -> f32 {
    let x = (a * 12.9898 + b * 78.233).sin() * 43_758.547;
    x - x.floor()
}

impl Show {
    /// Words written on a vertical plane at `centre`, `right` along the text, about `width` m
    /// wide; shells rise from `ground` metres below.
    pub fn new(words: &[String], centre: Vec3, right: Vec3, width: f32, ground: f32, start: f32) -> Show {
        let right = Vec3::new(right.x, 0.0, right.z).normalize_or_zero();
        let up = Vec3::Y;
        let mut out = Vec::new();
        for (wi, w) in words.iter().enumerate() {
            let (pts, (pw, _)) = dotfont::layout(w, 14);
            if pts.is_empty() {
                continue;
            }
            let spacing = (width / pw.max(8.0)).clamp(0.45, 2.6);
            let n_shells = ((pw / 11.0).round() as usize).clamp(3, 7);
            let half = pw * 0.5 * spacing;
            let mut shells = Vec::new();
            for k in 0..n_shells {
                let f = if n_shells == 1 { 0.5 } else { k as f32 / (n_shells - 1) as f32 };
                let x = -half + f * half * 2.0;
                let burst = centre + right * x + up * (h(wi as f32, k as f32) - 0.5) * 4.0;
                let from = burst - up * ground + right * (h(k as f32, 3.0) - 0.5) * 6.0;
                let sparks = (0..26)
                    .map(|j| {
                        let a = h(k as f32 + wi as f32 * 7.0, j as f32) * std::f32::consts::TAU;
                        let e = (h(j as f32, k as f32 * 1.7) - 0.5) * 2.0;
                        let d = (right * a.cos() * (1.0 - e * e).sqrt() + up * e + right.cross(up) * a.sin() * 0.6).normalize_or_zero();
                        (d, 7.0 + h(j as f32, 9.0) * 6.0)
                    })
                    .collect();
                shells.push(Shell { from, burst, launch: k as f32 * 0.13 + h(k as f32, wi as f32) * 0.1, color: PASTEL_FIRE[(k + wi) % 6], sparks });
            }
            let dots = pts
                .iter()
                .enumerate()
                .map(|(i, (x, y))| {
                    let target = centre + right * (x * spacing) + up * (y * spacing);
                    // the nearest shell (along the text) brings this dot
                    let shell = (0..shells.len()).min_by(|a, b| (shells[*a].burst - target).length().total_cmp(&(shells[*b].burst - target).length())).unwrap_or(0);
                    Dot { target, shell, color: shells[shell].color, seed: h(i as f32, wi as f32 + 0.5) }
                })
                .collect();
            out.push(Word { t0: wi as f32 * WORD_GAP, dot_r: (spacing * 0.62).clamp(0.35, 1.3), shells, dots });
        }
        Show { words: out, start, booms: 0 }
    }

    /// Show length in seconds
    pub fn duration(&self) -> f32 {
        self.words.last().map_or(0.0, |w| w.t0 + WORD_LIFE)
    }

    /// Shells that burst since the last call (play a boom for each)
    pub fn take_booms(&mut self, now: f32) -> usize {
        let t = now - self.start;
        let burst = self.words.iter().flat_map(|w| w.shells.iter().map(move |s| w.t0 + s.launch + 0.9)).filter(|tb| *tb <= t).count();
        let n = burst.saturating_sub(self.booms);
        self.booms = burst;
        n
    }

    /// Glowing sprites (camera-facing) for the show at session time `now`
    pub fn draw(&self, gpu: &mut Gpu, view: &View, env: &Environment, now: f32) {
        let t = now - self.start;
        if t < 0.0 || t > self.duration() + 0.5 {
            return;
        }
        let fwd = view.forward();
        let cr = fwd.cross(Vec3::Y).normalize_or_zero();
        let cu = cr.cross(fwd).normalize_or_zero();
        let mut v: Vec<Vertex> = Vec::with_capacity(4096);
        let mut idx: Vec<u16> = Vec::with_capacity(8192);
        let mut sprite = |p: Vec3, r: f32, c: [f32; 3], a: f32| {
            if a <= 0.01 || v.len() > 60_000 {
                return;
            }
            let base = v.len() as u16;
            let col = |alpha: f32, boost: f32| [((c[0] * boost).min(1.0) * 255.0) as u8, ((c[1] * boost).min(1.0) * 255.0) as u8, ((c[2] * boost).min(1.0) * 255.0) as u8, (alpha.clamp(0.0, 1.0) * 255.0) as u8];
            v.push(Vertex { pos: p.to_array(), normal: [0.0, 1.0, 0.0], color: col(a, 1.0) });
            for k in 0..6 {
                let ang = k as f32 / 6.0 * std::f32::consts::TAU;
                let q = p + (cr * ang.cos() + cu * ang.sin()) * r;
                v.push(Vertex { pos: q.to_array(), normal: [0.0, 1.0, 0.0], color: col(0.0, 1.0) });
            }
            for k in 0..6u16 {
                idx.extend_from_slice(&[base, base + 1 + k, base + 1 + (k + 1) % 6]);
            }
        };
        for w in &self.words {
            let tw = t - w.t0;
            if !(0.0..=WORD_LIFE).contains(&tw) {
                continue;
            }
            // rising shells with a short trail, then the burst flash and free sparks
            for sh in &w.shells {
                let ts = tw - sh.launch;
                if (0.0..0.9).contains(&ts) {
                    let k = ts / 0.9;
                    let e = 1.0 - (1.0 - k) * (1.0 - k);
                    let p = sh.from.lerp(sh.burst, e);
                    sprite(p, 0.45, [1.0, 0.95, 0.8], 1.0);
                    for j in 1..5 {
                        let kk = (k - j as f32 * 0.035).max(0.0);
                        let ee = 1.0 - (1.0 - kk) * (1.0 - kk);
                        sprite(sh.from.lerp(sh.burst, ee), 0.3, [1.0, 0.8, 0.5], 0.6 - j as f32 * 0.12);
                    }
                } else if ts >= 0.9 {
                    let tb = ts - 0.9;
                    if tb < 0.25 {
                        sprite(sh.burst, 3.5 * (1.0 - tb / 0.25) + 0.5, [1.0, 0.97, 0.9], 1.0 - tb / 0.25);
                    }
                    if tb < 1.4 {
                        let fade = 1.0 - tb / 1.4;
                        for (d, sp) in &sh.sparks {
                            let p = sh.burst + *d * (sp * (1.0 - (-tb * 2.2).exp()) / 2.2) - Vec3::Y * (1.6 * tb * tb);
                            sprite(p, 0.5, sh.color, fade);
                        }
                    }
                }
            }
            // the word: sparks fly from their shell's burst to their dot, hold, then fall
            for d in &w.dots {
                let sh = &w.shells[d.shell];
                let tb = tw - sh.launch - 0.9;
                if tb < 0.0 {
                    continue;
                }
                let fly = (tb / (FORM - 0.9)).min(1.0);
                let e = 1.0 - (1.0 - fly).powi(3);
                let mut p = sh.burst.lerp(d.target, e);
                let mut a = 1.0;
                let fall_t = tw - 4.0;
                if fall_t > 0.0 {
                    p -= Vec3::Y * (0.9 * fall_t * fall_t + fall_t * d.seed);
                    a = 1.0 - fall_t / (WORD_LIFE - 4.0);
                }
                let twinkle = 0.8 + 0.2 * (now * 9.0 + d.seed * 40.0).sin();
                sprite(p, w.dot_r * twinkle, d.color, a);
                if fly >= 1.0 && fall_t <= 0.0 {
                    // a bright core so the letters read in daylight too
                    sprite(p, w.dot_r * 0.35, [1.0, 0.97, 0.9], 0.85 * a);
                }
            }
        }
        if idx.is_empty() {
            return;
        }
        let p = DrawParams { unlit: 1.0, tint: [1.35, 1.35, 1.35, 1.0], fog: false, cast_shadow: false, receive_shadow: false, ..Default::default() };
        gpu.draw_dynamic(&v, &idx, view, env, Mat4::IDENTITY, &p, 1);
    }
}
