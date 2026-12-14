//! Procedural audio approximating the Namco WSG voices (siren, waka, frightened,
//! eyes, death, fruit, jingles) rendered to in-memory WAVs and played with rodio.
use rodio::{Decoder, Player, Source};
use std::io::Cursor;
use std::sync::Mutex;

const RATE: u32 = 22050;

fn wav_bytes(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    let data_len = (samples.len() * 2) as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Soft square-ish wave: fundamental plus decaying odd harmonics. Much
/// less harsh than a hard square, closer to the WSG's filtered output.
fn soft_wave(phase_cycles: f32) -> f32 {
    let a = phase_cycles * std::f32::consts::TAU;
    (a.sin() + 0.30 * (3.0 * a).sin() + 0.10 * (5.0 * a).sin()) / 1.40
}

fn sweep(f0: f32, f1: f32, secs: f32, _square: bool, vol: f32) -> Vec<f32> {
    let n = (RATE as f32 * secs) as usize;
    let mut phase = 0.0f32;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / n as f32;
        let f = f0 + (f1 - f0) * t;
        phase += f / RATE as f32;
        let env = (1.0 - t * 0.6) * (1.0 - (1.0 - t).powi(3) * 0.4);
        out.push(soft_wave(phase) * vol * env);
    }
    out
}

fn tone(freq: f32, secs: f32, _square: bool, vol: f32) -> Vec<f32> {
    sweep(freq, freq, secs, false, vol)
}

/// Exponential pitch chirp with a percussive envelope (fast attack,
/// decaying tail, click-free end). This is the dot/fruit/ghost voice.
fn chirp(f0: f32, f1: f32, secs: f32, peak: f32) -> Vec<f32> {
    let n = (RATE as f32 * secs) as usize;
    let mut phase = 0.0f32;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / n as f32;
        let f = f0 * (f1 / f0).powf(t);
        phase += f / RATE as f32;
        let attack = (t / 0.05).min(1.0);
        let tail = (-2.4 * t).exp();
        let end_fade = ((1.0 - t) / 0.08).min(1.0);
        let env = attack * (0.25 + 0.75 * tail) * end_fade;
        out.push(soft_wave(phase) * peak * env);
    }
    out
}

/// Ghost-eaten "gulp-up": rising sweep with vibrato and a breathy noise
/// edge, clearly distinct from the dot chirp.
fn ghost_eaten_wav() -> Vec<u8> {
    let secs = 0.38f32;
    let n = (RATE as f32 * secs) as usize;
    let mut phase = 0.0f32;
    let mut noise_state = 0x1234_5678u32;
    let mut lp = 0.0f32;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / n as f32;
        let ts = i as f32 / RATE as f32;
        let base = 160.0 * (1500.0f32 / 160.0).powf(t);
        let f = base * (1.0 + 0.05 * (ts * 26.0 * std::f32::consts::TAU).sin());
        phase += f / RATE as f32;
        noise_state = noise_state.wrapping_mul(1103515245).wrapping_add(12345);
        let noise = ((noise_state >> 16) & 0x7fff) as f32 / 16383.5 - 1.0;
        lp += 0.18 * (noise - lp);
        let attack = (t / 0.04).min(1.0);
        let end_fade = ((1.0 - t) / 0.12).min(1.0);
        let env = attack * end_fade;
        let s = soft_wave(phase) * 0.9 + lp * 0.18;
        out.push(s * 0.36 * env);
    }
    wav_bytes(&out)
}

/// Fruit swallow: a small rising "open", then a falling glug with a
/// swelling mid-body (the gulp bulge) and a soft landing.
fn swallow_wav() -> Vec<u8> {
    let secs = 0.30f32;
    let n = (RATE as f32 * secs) as usize;
    let mut phase = 0.0f32;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let ts = i as f32 / RATE as f32;
        let t = ts / secs;
        let f = if ts < 0.05 {
            460.0 + (700.0 - 460.0) * (ts / 0.05)
        } else {
            let u = ((ts - 0.05) / 0.25).min(1.0);
            700.0 * (125.0f32 / 700.0).powf(u.powf(1.3))
        };
        phase += f / RATE as f32;
        let a = phase * std::f32::consts::TAU;
        let s = (a.sin() + 0.25 * (2.0 * a).sin()) / 1.25;
        // Swallow swell: silent-ish start, bulge near the gulp, soft end.
        let swell = (std::f32::consts::PI * t.powf(0.85)).sin().max(0.0).powf(1.2);
        let attack = (ts / 0.012).min(1.0);
        out.push(s * 0.26 * swell * attack);
    }
    wav_bytes(&out)
}

fn siren_wav() -> Vec<u8> {
    // Slow gliding sine, ~2s period, 4s loop.
    let secs = 4.0f32;
    let n = (RATE as f32 * secs) as usize;
    let mut phase = 0.0f32;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let f = 320.0 + 160.0 * (t * std::f32::consts::PI).sin();
        phase += f / RATE as f32;
        out.push((phase * std::f32::consts::TAU).sin() * 0.09);
    }
    wav_bytes(&out)
}

fn warble_wav(base: f32, jump: f32, rate_hz: f32, secs: f32, vol: f32) -> Vec<u8> {
    let n = (RATE as f32 * secs) as usize;
    let mut phase = 0.0f32;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let f = if ((t * rate_hz) % 1.0) < 0.5 { base } else { base + jump };
        phase += f / RATE as f32;
        out.push(soft_wave(phase) * vol);
    }
    wav_bytes(&out)
}

fn melody(notes: &[(f32, f32)], vol: f32) -> Vec<u8> {
    let mut out = Vec::new();
    for &(f, d) in notes {
        out.extend(tone(f, d, true, vol));
    }
    wav_bytes(&out)
}

pub struct SoundBank {
    pub waka_a: Vec<u8>,
    pub waka_b: Vec<u8>,
    pub siren: Vec<u8>,
    pub fright: Vec<u8>,
    pub eyes: Vec<u8>,
    pub ghost_eaten: Vec<u8>,
    pub fruit: Vec<u8>,
    pub death: Vec<u8>,
    pub extra_life: Vec<u8>,
    pub intro: Vec<u8>,
    pub energizer: Vec<u8>,
}

impl SoundBank {
    pub fn build() -> Self {
        SoundBank {
            // Waka: alternating exponential chirps (down/up) with a wide
            // pitch swing so the character reads clearly above the siren,
            // at roughly half the old hard-square level.
            waka_a: wav_bytes(&chirp(650.0, 280.0, 0.065, 0.26)),
            waka_b: wav_bytes(&chirp(280.0, 650.0, 0.065, 0.26)),
            siren: siren_wav(),
            fright: warble_wav(180.0, 220.0, 6.0, 2.0, 0.15),
            eyes: warble_wav(700.0, 500.0, 11.0, 2.0, 0.09),
            ghost_eaten: ghost_eaten_wav(),
            fruit: swallow_wav(),
            death: wav_bytes(&chirp(620.0, 55.0, 1.30, 0.32)),
            extra_life: melody(&[(523.25, 0.09), (659.25, 0.09), (783.99, 0.09), (1046.5, 0.16)], 0.20),
            intro: melody(
                &[
                    (493.88, 0.09), (659.25, 0.09), (783.99, 0.09), (1046.5, 0.09),
                    (783.99, 0.09), (1046.5, 0.18), (392.0, 0.09), (523.25, 0.09),
                    (587.33, 0.09), (659.25, 0.09), (783.99, 0.18),
                ],
                0.20,
            ),
            energizer: wav_bytes(&chirp(240.0, 720.0, 0.14, 0.26)),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LoopKind {
    Siren,
    Fright,
    Eyes,
    None,
}

struct AudioInner {
    stream: Option<rodio::MixerDeviceSink>,
    one_shot: Option<Player>,
    /// Separate player for longer/effects sounds (ghost eaten, fruit,
    /// death, jingles) so a following waka cannot truncate them.
    priority: Option<Player>,
    siren: Option<Player>,
    fright: Option<Player>,
    eyes: Option<Player>,
    current_loop: LoopKind,
    waka_toggle: bool,
    muted: bool,
}

impl AudioInner {
    fn new_player(&self) -> Option<Player> {
        self.stream.as_ref().map(|s| Player::connect_new(s.mixer()))
    }

    fn set_loop(&mut self, kind: LoopKind, bank: &SoundBank) {
        if kind == self.current_loop {
            return;
        }
        self.current_loop = kind;
        let (siren, fright, eyes) = (
            &self.siren, &self.fright, &self.eyes,
        );
        for p in [siren, fright, eyes] {
            if let Some(pl) = p {
                pl.pause();
            }
        }
        if self.muted || kind == LoopKind::None {
            return;
        }
        let needs_player = match kind {
            LoopKind::Siren => self.siren.is_none(),
            LoopKind::Fright => self.fright.is_none(),
            LoopKind::Eyes => self.eyes.is_none(),
            LoopKind::None => return,
        };
        if needs_player {
            let p = self.new_player();
            match kind {
                LoopKind::Siren => self.siren = p,
                LoopKind::Fright => self.fright = p,
                LoopKind::Eyes => self.eyes = p,
                LoopKind::None => {}
            }
        }
        let target = match kind {
            LoopKind::Siren => &mut self.siren,
            LoopKind::Fright => &mut self.fright,
            LoopKind::Eyes => &mut self.eyes,
            LoopKind::None => return,
        };
        if let Some(pl) = target {
            let bytes = match kind {
                LoopKind::Siren => bank.siren.clone(),
                LoopKind::Fright => bank.fright.clone(),
                LoopKind::Eyes => bank.eyes.clone(),
                LoopKind::None => return,
            };
            if let Ok(src) = Decoder::new_wav(Cursor::new(bytes)) {
                pl.clear();
                pl.append(src.repeat_infinite());
                pl.set_volume(0.9);
                pl.play();
            }
        }
    }

    fn play_one_shot(&mut self, bytes: &[u8]) {
        self.play_on(bytes, false);
    }

    fn play_priority(&mut self, bytes: &[u8]) {
        self.play_on(bytes, true);
    }

    fn play_on(&mut self, bytes: &[u8], priority: bool) {
        if self.muted {
            return;
        }
        fn feed(pl: &Player, bytes: &[u8]) {
            if let Ok(src) = Decoder::new_wav(Cursor::new(bytes.to_vec())) {
                pl.clear();
                pl.append(src);
                pl.set_volume(0.9);
                pl.play();
            }
        }
        if priority {
            if self.priority.is_none() {
                self.priority = self.new_player();
            }
            if let Some(pl) = &self.priority {
                feed(pl, bytes);
            }
        } else {
            if self.one_shot.is_none() {
                self.one_shot = self.new_player();
            }
            if let Some(pl) = &self.one_shot {
                feed(pl, bytes);
            }
        }
    }
}

/// Thread-safe audio engine stored as a Bevy resource.
#[derive(bevy::prelude::Resource)]
pub struct AudioEngine {
    inner: Mutex<AudioInner>,
    pub bank: SoundBank,
}

impl AudioEngine {
    pub fn new() -> Self {
        let mut stream = rodio::DeviceSinkBuilder::open_default_sink().ok();
        if let Some(s) = &mut stream {
            s.log_on_drop(false);
        }
        AudioEngine {
            inner: Mutex::new(AudioInner {
                stream,
                one_shot: None,
                priority: None,
                siren: None,
                fright: None,
                eyes: None,
                current_loop: LoopKind::None,
                waka_toggle: false,
                muted: false,
            }),
            bank: SoundBank::build(),
        }
    }

    pub fn set_loop(&self, kind: LoopKind) {
        if let Ok(mut g) = self.inner.lock() {
            g.set_loop(kind, &self.bank);
        }
    }

    pub fn waka(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.waka_toggle = !g.waka_toggle;
            let bytes = if g.waka_toggle { self.bank.waka_a.clone() } else { self.bank.waka_b.clone() };
            g.play_one_shot(&bytes);
        }
    }

    pub fn one_shot(&self, bytes: &[u8]) {
        if let Ok(mut g) = self.inner.lock() {
            g.play_priority(bytes);
        }
    }

    pub fn ghost_eaten(&self) { self.one_shot(&self.bank.ghost_eaten.clone()); }
    pub fn fruit(&self) { self.one_shot(&self.bank.fruit.clone()); }
    pub fn death(&self) { self.one_shot(&self.bank.death.clone()); }
    pub fn extra_life(&self) { self.one_shot(&self.bank.extra_life.clone()); }
    pub fn intro(&self) { self.one_shot(&self.bank.intro.clone()); }
    pub fn energizer(&self) { self.one_shot(&self.bank.energizer.clone()); }

    pub fn set_muted(&self, muted: bool) {
        if let Ok(mut g) = self.inner.lock() {
            g.muted = muted;
            if muted {
                for p in [&g.siren, &g.fright, &g.eyes, &g.one_shot, &g.priority] {
                    if let Some(pl) = p {
                        pl.pause();
                    }
                }
            } else {
                g.current_loop = LoopKind::None; // force loop re-eval next tick
                for p in [&g.one_shot, &g.priority] {
                    if let Some(pl) = p {
                        pl.play();
                    }
                }
            }
        }
    }

    pub fn is_muted(&self) -> bool {
        self.inner.lock().map(|g| g.muted).unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bank_wavs_are_valid_nonempty() {
        let b = SoundBank::build();
        for w in [&b.waka_a, &b.waka_b, &b.siren, &b.fright, &b.eyes, &b.ghost_eaten, &b.death] {
            assert!(w.len() > 44);
            assert_eq!(&w[0..4], b"RIFF");
            assert_eq!(&w[8..12], b"WAVE");
        }
        // Waka A and B must differ (alternating pitch sweeps).
        assert_ne!(b.waka_a, b.waka_b);
    }

    fn samples(w: &[u8]) -> Vec<f32> {
        w[44..]
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32767.0)
            .collect()
    }

    fn peak(w: &[u8]) -> f32 {
        samples(w).iter().fold(0.0f32, |m, &x| m.max(x.abs()))
    }

    /// Rough pitch estimate (Hz) from zero crossings over a slice.
    fn est_freq(seg: &[f32]) -> f32 {
        let crossings = seg.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
        crossings as f32 / 2.0 / (seg.len() as f32 / RATE as f32)
    }

    #[test]
    fn voices_have_distinct_shapes_and_gentle_levels() {
        let b = SoundBank::build();
        // Level report (visible with --nocapture): peak/RMS per voice.
        for (name, w) in [
            ("waka_a", &b.waka_a), ("waka_b", &b.waka_b), ("siren", &b.siren),
            ("fright", &b.fright), ("eyes", &b.eyes), ("ghost", &b.ghost_eaten),
            ("fruit", &b.fruit), ("death", &b.death), ("energizer", &b.energizer),
        ] {
            let xs = samples(w);
            let rms = (xs.iter().map(|x| x * x).sum::<f32>() / xs.len() as f32).sqrt();
            eprintln!("VOICE {name}: secs={:.3} peak={:.3} rms={:.3}", xs.len() as f32 / RATE as f32, peak(w), rms);
        }
        // Dot chirps stay gentle: they fire every few ticks while eating.
        assert!(peak(&b.waka_a) <= 0.20, "waka_a peak {}", peak(&b.waka_a));
        assert!(peak(&b.waka_b) <= 0.20, "waka_b peak {}", peak(&b.waka_b));
        // A falls, B rises.
        let fa = samples(&b.waka_a);
        let cut = fa.len() / 5;
        assert!(est_freq(&fa[..cut]) > est_freq(&fa[fa.len() - cut..]), "waka_a must fall");
        let fb = samples(&b.waka_b);
        let cut = fb.len() / 5;
        assert!(est_freq(&fb[..cut]) < est_freq(&fb[fb.len() - cut..]), "waka_b must rise");
        // Fruit is a swallow: pitch ends far below where it starts.
        let fr = samples(&b.fruit);
        let cut = fr.len() / 6;
        assert!(
            est_freq(&fr[fr.len() - cut..]) < 0.5 * est_freq(&fr[..cut]),
            "fruit must swallow downward"
        );
        assert!(peak(&b.fruit) <= 0.30, "fruit peak {}", peak(&b.fruit));
        // Ghost eaten rises well above its start, louder than a dot.
        let ge = samples(&b.ghost_eaten);
        let cut = ge.len() / 5;
        assert!(est_freq(&ge[ge.len() - cut..]) > 3.0 * est_freq(&ge[..cut]), "ghost must rise");
        assert!(peak(&b.ghost_eaten) <= 0.30, "ghost peak {}", peak(&b.ghost_eaten));
        assert!(peak(&b.ghost_eaten) > peak(&b.waka_a), "ghost must stand out over dots");
        assert!(peak(&b.waka_a) > 1.2 * peak(&b.siren), "waka must sit above the siren");
    }
}
