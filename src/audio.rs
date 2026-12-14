//! Procedural Namco-WSG-inspired arcade audio for Pac-Man (1980), second
//! generation: 48 kHz stereo, band-limited wavetables with cubic interpolation,
//! period-exact seamless loops with circular filtering, 4x-oversampled
//! saturation, stereo staging, room/plate ambience, deterministic TPDF dither
//! and RMS-normalized loudness targets.
//!
//! Every sound is original mathematics — no audio files, sampled recordings,
//! ROM wavetables, or assets from other games.
use rodio::{Decoder, Player, Source};
use std::f32::consts::{PI, TAU};
use std::io::Cursor;
use std::sync::{Mutex, OnceLock};

const RATE: u32 = 48000;
const TABLE: usize = 2048;

// ---------------------------------------------------------------------------
// WAV writer (stereo, 16-bit, TPDF dithered)
// ---------------------------------------------------------------------------

fn wav_bytes_stereo(l: &[f32], r: &[f32]) -> Vec<u8> {
    assert_eq!(l.len(), r.len(), "stereo channels must have equal length");
    let frames = l.len();
    let data_len = (frames * 4) as u32;
    let mut out = Vec::with_capacity(44 + frames * 4);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // stereo
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    let mut seed = 0x9e37_79b9u32;
    let mut rand01 = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / 16_777_216.0
    };
    for i in 0..frames {
        for s in [l[i], r[i]] {
            let d = (rand01() - rand01()) * (0.5 / 32768.0);
            let v = ((s + d).clamp(-1.0, 1.0) * 32767.0).round() as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Stereo buffer & mixing helpers
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Buf {
    l: Vec<f32>,
    r: Vec<f32>,
}

impl Buf {
    fn new(n: usize) -> Self {
        Buf {
            l: vec![0.0; n],
            r: vec![0.0; n],
        }
    }

    fn len(&self) -> usize {
        self.l.len()
    }

    /// Mix a mono signal at equal-power pan position (-1 left .. +1 right).
    fn add_panned(&mut self, xs: &[f32], gain: f32, pan: f32, delay: usize) {
        let angle = (pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * PI;
        self.add_stereo_slices(xs, xs, angle.cos() * gain, angle.sin() * gain, delay);
    }

    fn add_stereo_slices(&mut self, src_l: &[f32], src_r: &[f32], gl: f32, gr: f32, delay: usize) {
        let n = self.len().saturating_sub(delay);
        let count = n.min(src_l.len()).min(src_r.len());
        for i in 0..count {
            self.l[i + delay] += src_l[i] * gl;
            self.r[i + delay] += src_r[i] * gr;
        }
    }
}

/// Mix a mono slice into `buf` at `start_s` seconds with equal-power pan.
fn add_mono_at(buf: &mut Buf, start_s: f32, xs: &[f32], gain: f32, pan: f32) {
    add_stereo_at(buf, start_s, xs, xs, gain, pan);
}

fn add_stereo_at(buf: &mut Buf, start_s: f32, l: &[f32], r: &[f32], gain: f32, pan: f32) {
    let start = (start_s.max(0.0) * RATE as f32).round() as usize;
    let angle = (pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * PI;
    buf.add_stereo_slices(l, r, angle.cos() * gain, angle.sin() * gain, start);
}

// ---------------------------------------------------------------------------
// Band-limited wavetables (additive, cubic Catmull-Rom interpolation)
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Table([f32; TABLE]);

/// Band-limited rectangular pulse of the given duty cycle with `max_harm`
/// harmonics. Keep `max_harm * highest_frequency` below 0.45 * sample rate.
fn pulse_table_limited(duty: f32, max_harm: u32) -> Table {
    let mut t = [0.0f32; TABLE];
    let mut max = 0.0f32;
    for (i, slot) in t.iter_mut().enumerate() {
        let x = i as f32 / TABLE as f32;
        let mut v = 0.0f32;
        for k in 1..=max_harm {
            let kf = k as f32;
            let ak = (2.0 / (kf * PI)) * (PI * kf * duty).sin();
            v += ak * (TAU * kf * x).cos();
        }
        *slot = v;
        max = max.max(v.abs());
    }
    for v in &mut t {
        *v /= max.max(1e-6);
    }
    Table(t)
}

/// Custom harmonic recipe: (harmonic number, amplitude, phase in cycles).
fn partial_table(partials: &[(u32, f32, f32)]) -> Table {
    let mut t = [0.0f32; TABLE];
    let mut max = 0.0f32;
    for (i, slot) in t.iter_mut().enumerate() {
        let x = i as f32 / TABLE as f32;
        let mut v = 0.0f32;
        for &(k, amp, phase) in partials {
            v += amp * (TAU * (k as f32 * x + phase)).cos();
        }
        *slot = v;
        max = max.max(v.abs());
    }
    for v in &mut t {
        *v /= max.max(1e-6);
    }
    Table(t)
}

#[inline]
fn sample(t: &Table, phase: f64) -> f32 {
    let p = (phase.rem_euclid(1.0) * TABLE as f64) as f32;
    let i = (p as usize) % TABLE;
    let f = p - p.floor();
    let y0 = t.0[(i + TABLE - 1) % TABLE];
    let y1 = t.0[i % TABLE];
    let y2 = t.0[(i + 1) % TABLE];
    let y3 = t.0[(i + 2) % TABLE];
    let a = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
    let b = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c = -0.5 * y0 + 0.5 * y2;
    ((a * f + b) * f + c) * f + y1
}

// ---------------------------------------------------------------------------
// Filters & dynamics
// ---------------------------------------------------------------------------

fn one_pole_lp(xs: &mut [f32], cutoff_hz: f32) {
    let a = 1.0 - (-TAU * cutoff_hz / RATE as f32).exp();
    let mut y = 0.0f32;
    for x in xs.iter_mut() {
        y += a * (*x - y);
        *x = y;
    }
}

fn one_pole_hp(xs: &mut [f32], cutoff_hz: f32) {
    let a = (-TAU * cutoff_hz / RATE as f32).exp();
    let mut prev_x = 0.0f32;
    let mut prev_y = 0.0f32;
    for x in xs.iter_mut() {
        let v = *x;
        let y = a * (prev_y + v - prev_x);
        prev_x = v;
        prev_y = y;
        *x = y;
    }
}

/// Two-pole state-variable low-pass with time-varying cutoff and resonance.
fn svf_lowpass(xs: &mut [f32], cutoff: impl Fn(f32) -> f32, q: f32) {
    let n = xs.len() as f32;
    let mut ic1 = 0.0f32;
    let mut ic2 = 0.0f32;
    let k = 1.0 / q.max(0.5);
    for (i, x) in xs.iter_mut().enumerate() {
        let t = i as f32 / n;
        let fc = cutoff(t).clamp(60.0, RATE as f32 * 0.42);
        let g = (PI * fc / RATE as f32).tan();
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = *x - ic2;
        let v1 = a1 * ic1 + a2 * v3;
        let v2 = ic2 + a2 * ic1 + a3 * v3;
        ic1 = 2.0 * v1 - ic1;
        ic2 = 2.0 * v2 - ic2;
        *x = v2;
    }
}

/// Two-pole state-variable band-pass with time-varying center frequency.
fn svf_bandpass_sweep(xs: &mut [f32], cutoff: impl Fn(f32) -> f32, q: f32) {
    let n = xs.len() as f32;
    let mut ic1 = 0.0f32;
    let mut ic2 = 0.0f32;
    let k = 1.0 / q.max(0.5);
    for (i, x) in xs.iter_mut().enumerate() {
        let t = i as f32 / n;
        let fc = cutoff(t).clamp(60.0, RATE as f32 * 0.42);
        let g = (PI * fc / RATE as f32).tan();
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = *x - ic2;
        let v1 = a1 * ic1 + a2 * v3;
        let v2 = ic2 + a2 * ic1 + a3 * v3;
        ic1 = 2.0 * v1 - ic1;
        ic2 = 2.0 * v2 - ic2;
        *x = v1;
    }
}

/// Static state-variable band-pass (one-shot noise shaping).
fn svf_bandpass(xs: &mut [f32], fc: f32, q: f32) {
    let g = (PI * fc.clamp(60.0, RATE as f32 * 0.42) / RATE as f32).tan();
    let k = 1.0 / q.max(0.5);
    let a1 = 1.0 / (1.0 + g * (g + k));
    let a2 = g * a1;
    let a3 = g * a2;
    let mut ic1 = 0.0f32;
    let mut ic2 = 0.0f32;
    for x in xs.iter_mut() {
        let v3 = *x - ic2;
        let v1 = a1 * ic1 + a2 * v3;
        let v2 = ic2 + a2 * ic1 + a3 * v3;
        ic1 = 2.0 * v1 - ic1;
        ic2 = 2.0 * v2 - ic2;
        *x = v1;
    }
}

/// RBJ peaking EQ (one-shot signals).
fn peaking_eq(xs: &mut [f32], f0: f32, q: f32, gain_db: f32) {
    let (b0, b1, b2, a1, a2) = peaking_coeffs(f0, q, gain_db);
    let (mut x1, mut x2, mut y1, mut y2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for x in xs.iter_mut() {
        let v = *x;
        let y = b0 * v + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
        x2 = x1;
        x1 = v;
        y2 = y1;
        y1 = y;
        *x = y;
    }
}

fn peaking_coeffs(f0: f32, q: f32, gain_db: f32) -> (f32, f32, f32, f32, f32) {
    let a = 10f32.powf(gain_db / 40.0);
    let w0 = TAU * f0.clamp(40.0, RATE as f32 * 0.42) / RATE as f32;
    let alpha = w0.sin() / (2.0 * q.max(0.1));
    let a0 = 1.0 + alpha / a;
    (
        (1.0 + alpha * a) / a0,
        -2.0 * w0.cos() / a0,
        (1.0 - alpha * a) / a0,
        -2.0 * w0.cos() / a0,
        (1.0 - alpha / a) / a0,
    )
}

/// Peaking EQ for periodic loops: filter state is warmed up over two passes.
fn peaking_eq_circular(xs: &mut [f32], f0: f32, q: f32, gain_db: f32) {
    let (b0, b1, b2, a1, a2) = peaking_coeffs(f0, q, gain_db);
    let (mut x1, mut x2, mut y1, mut y2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for _ in 0..2 {
        for &v in xs.iter() {
            let y = b0 * v + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
            x2 = x1;
            x1 = v;
            y2 = y1;
            y1 = y;
        }
    }
    for x in xs.iter_mut() {
        let v = *x;
        let y = b0 * v + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
        x2 = x1;
        x1 = v;
        y2 = y1;
        y1 = y;
        *x = y;
    }
}

fn normalize(xs: &mut [f32], peak: f32) {
    let m = xs.iter().fold(0.0f32, |a, &x| a.max(x.abs()));
    if m > 1e-6 {
        let g = peak / m;
        for x in xs.iter_mut() {
            *x *= g;
        }
    }
}

fn raised_cos(t: f32) -> f32 {
    0.5 - 0.5 * (PI * t.clamp(0.0, 1.0)).cos()
}

/// Circular boxcar smoothing (preserves the periodic mean exactly; the
/// accumulator is f64 so long loops do not drift and break exact phase
/// periodicity).
fn circular_moving_avg(xs: &[f32], win: usize) -> Vec<f32> {
    let n = xs.len();
    let half = (win / 2).max(1);
    let mut out = vec![0.0f32; n];
    let mut acc = 0.0f64;
    for k in 0..=(2 * half) {
        acc += xs[(n + k % n - half) % n] as f64;
    }
    let scale = 1.0 / (2 * half + 1) as f64;
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = (acc * scale) as f32;
        let out_idx = (i + n - half) % n;
        let in_idx = (i + half + 1) % n;
        acc += xs[in_idx] as f64 - xs[out_idx] as f64;
    }
    out
}

fn filter_circular_hp(xs: &mut [f32], hp_hz: f32) {
    let a_hp = (-TAU * hp_hz / RATE as f32).exp();
    let mut px = 0.0f32;
    let mut py = 0.0f32;
    for _ in 0..2 {
        for &v in xs.iter() {
            let out = a_hp * (py + v - px);
            px = v;
            py = out;
        }
    }
    for x in xs.iter_mut() {
        let v = *x;
        let out = a_hp * (py + v - px);
        px = v;
        py = out;
        *x = out;
    }
}

/// Circular low-pass + high-pass for periodic loops (state warmed across the
/// loop boundary so the seam is click-free).
fn filter_circular(xs: &mut [f32], lp_hz: f32, hp_hz: f32) {
    let a_lp = 1.0 - (-TAU * lp_hz / RATE as f32).exp();
    let mut y = 0.0f32;
    for _ in 0..2 {
        for &x in xs.iter() {
            y += a_lp * (x - y);
        }
    }
    for x in xs.iter_mut() {
        y += a_lp * (*x - y);
        *x = y;
    }
    filter_circular_hp(xs, hp_hz);
}

/// Two-pole fixed low-pass used inside the oversampled saturator.
fn svf_lp2(xs: &mut [f32], fc: f32, rate: f32) {
    let g = (PI * fc / rate).tan();
    let k = 1.0 / 0.70710678f32;
    let a1 = 1.0 / (1.0 + g * (g + k));
    let a2 = g * a1;
    let a3 = g * a2;
    let mut ic1 = 0.0f32;
    let mut ic2 = 0.0f32;
    for x in xs.iter_mut() {
        let v3 = *x - ic2;
        let v1 = a1 * ic1 + a2 * v3;
        let v2 = ic2 + a2 * ic1 + a3 * v3;
        ic1 = 2.0 * v1 - ic1;
        ic2 = 2.0 * v2 - ic2;
        *x = v2;
    }
}

/// 4x-oversampled normalized tanh saturation for one-shot channels.
fn saturate_channel(ch: &mut [f32], drive: f32) {
    if drive <= 1.0005 {
        return;
    }
    let n = ch.len();
    let os = 4usize;
    let mut up = vec![0.0f32; n * os];
    for i in 0..n {
        up[i * os] = ch[i] * os as f32;
    }
    let rate = RATE as f32 * os as f32;
    for _ in 0..2 {
        svf_lp2(&mut up, 20000.0, rate);
    }
    let norm = drive.tanh();
    for v in up.iter_mut() {
        *v = (*v * drive).tanh() / norm;
    }
    for _ in 0..2 {
        svf_lp2(&mut up, 20000.0, rate);
    }
    for i in 0..n {
        ch[i] = up[i * os];
    }
}

/// Keeps low frequencies mono by high-passing the side channel.
fn mono_bass(buf: &mut Buf, fc: f32, circular: bool) {
    let n = buf.len();
    let mut side: Vec<f32> = (0..n).map(|i| (buf.l[i] - buf.r[i]) * 0.5).collect();
    if circular {
        filter_circular_hp(&mut side, fc);
    } else {
        one_pole_hp(&mut side, fc);
    }
    for i in 0..n {
        let m = (buf.l[i] + buf.r[i]) * 0.5;
        buf.l[i] = m + side[i];
        buf.r[i] = m - side[i];
    }
}

fn stereo_rms_active(buf: &Buf, len: usize) -> f32 {
    let n = len.min(buf.len()).max(1);
    let sum: f32 = (0..n).map(|i| buf.l[i] * buf.l[i] + buf.r[i] * buf.r[i]).sum();
    (sum / (2.0 * n as f32)).sqrt()
}

fn stereo_peak(buf: &Buf) -> f32 {
    buf.l
        .iter()
        .chain(buf.r.iter())
        .fold(0.0f32, |m, &x| m.max(x.abs()))
}

/// RMS-normalizes a voice to its mix target over the active region, then
/// gently soft-limits peaks to the ceiling (iterated so both targets hold).
fn finalize_mix(buf: &mut Buf, active_len: usize, rms_db: f32, peak_ceiling_db: f32) {
    let target_rms = 10f32.powf(rms_db / 20.0);
    let ceiling = 10f32.powf(peak_ceiling_db / 20.0);
    for _ in 0..8 {
        let rms = stereo_rms_active(buf, active_len).max(1e-9);
        let g = target_rms / rms;
        for x in buf.l.iter_mut() {
            *x *= g;
        }
        for x in buf.r.iter_mut() {
            *x *= g;
        }
        let peak = stereo_peak(buf);
        if peak <= ceiling {
            break;
        }
        let knee = 0.8 * ceiling;
        let range = ceiling - knee;
        for ch in [&mut buf.l, &mut buf.r] {
            for x in ch.iter_mut() {
                let a = x.abs();
                if a > knee {
                    let compressed = knee + range * ((a - knee) / range).tanh() * 0.9;
                    *x = x.signum() * compressed;
                }
            }
        }
    }
    for ch in [&mut buf.l, &mut buf.r] {
        for x in ch.iter_mut() {
            if x.abs() > ceiling {
                *x = x.signum() * ceiling;
            }
        }
    }
}

/// Adds a high-passed, delayed side copy of the mid signal to widen a
/// one-shot without making the low end stereo.
fn widen(buf: &mut Buf, fc: f32, delay_ms: f32, amount: f32) {
    let n = buf.len();
    let mut hp: Vec<f32> = (0..n).map(|i| (buf.l[i] + buf.r[i]) * 0.5).collect();
    one_pole_hp(&mut hp, fc);
    let d = ((delay_ms * 0.001 * RATE as f32) as usize).min(n);
    for i in d..n {
        let s = amount * hp[i - d];
        buf.l[i] += s;
        buf.r[i] -= s;
    }
}

/// Circular (loop-safe) version of `widen`.
fn widen_circular(buf: &mut Buf, fc: f32, delay_ms: f32, amount: f32) {
    let n = buf.len();
    let mut hp: Vec<f32> = (0..n).map(|i| (buf.l[i] + buf.r[i]) * 0.5).collect();
    filter_circular_hp(&mut hp, fc);
    let d = ((delay_ms * 0.001 * RATE as f32) as usize) % n.max(1);
    for i in 0..n {
        let s = amount * hp[(i + n - d) % n];
        buf.l[i] += s;
        buf.r[i] -= s;
    }
}

fn fade_edges(buf: &mut Buf, fade_in_s: f32, fade_out_s: f32) {
    let n = buf.len();
    let fi = ((fade_in_s * RATE as f32) as usize).min(n);
    let fo = ((fade_out_s * RATE as f32) as usize).min(n);
    for i in 0..fi {
        let g = raised_cos(i as f32 / fi as f32);
        buf.l[i] *= g;
        buf.r[i] *= g;
    }
    for i in 0..fo {
        let g = raised_cos(i as f32 / fo as f32);
        let k = n - 1 - i;
        buf.l[k] *= g;
        buf.r[k] *= g;
    }
}

// ---------------------------------------------------------------------------
// Small stereo room (comb + allpass banks, decorrelated L/R)
// ---------------------------------------------------------------------------

fn comb(input: &[f32], delay: usize, fb: f32, damp: f32) -> Vec<f32> {
    let n = input.len();
    let mut out = vec![0.0f32; n];
    let mut line = vec![0.0f32; delay];
    let mut idx = 0usize;
    let mut lp = 0.0f32;
    for i in 0..n {
        let delayed = line[idx];
        lp += damp * (delayed - lp);
        line[idx] = input[i] + lp * fb;
        out[i] = delayed;
        idx += 1;
        if idx == delay {
            idx = 0;
        }
    }
    out
}

fn allpass(input: &[f32], delay: usize, g: f32) -> Vec<f32> {
    let n = input.len();
    let mut out = vec![0.0f32; n];
    let mut line = vec![0.0f32; delay];
    let mut idx = 0usize;
    for i in 0..n {
        let delayed = line[idx];
        let y = -g * input[i] + delayed;
        line[idx] = input[i] + g * y;
        out[i] = y;
        idx += 1;
        if idx == delay {
            idx = 0;
        }
    }
    out
}

fn reverb_mono(
    input: &[f32],
    rt60: f32,
    damp: f32,
    delays_ms: [f32; 4],
    ap_ms: [f32; 2],
) -> Vec<f32> {
    let n = input.len();
    let mut acc = vec![0.0f32; n];
    for &dms in &delays_ms {
        let d = ((dms * 0.001 * RATE as f32) as usize).max(1);
        let fb = 10f32.powf(-3.0 * d as f32 / (rt60 * RATE as f32));
        let c = comb(input, d, fb.min(0.95), damp);
        for i in 0..n {
            acc[i] += c[i] * 0.25;
        }
    }
    let mut sig = acc;
    for &ams in &ap_ms {
        let d = ((ams * 0.001 * RATE as f32) as usize).max(1);
        sig = allpass(&sig, d, 0.6);
    }
    sig
}

/// Adds a small stereo room (pre-delayed, decorrelated L/R banks, band-limited
/// return so lows stay mono).
fn add_room(buf: &mut Buf, wet: f32, rt60: f32, damp: f32, pre_ms: f32) {
    if wet <= 0.0 {
        return;
    }
    let n = buf.len();
    let pre = ((pre_ms * 0.001 * RATE as f32) as usize).min(n);
    let mut in_l = vec![0.0f32; n];
    let mut in_r = vec![0.0f32; n];
    for i in 0..n - pre {
        in_l[i + pre] = buf.l[i] * 0.75 + buf.r[i] * 0.25;
        in_r[i + pre] = buf.r[i] * 0.75 + buf.l[i] * 0.25;
    }
    let mut wl = reverb_mono(&in_l, rt60, damp, [29.7, 37.1, 43.3, 53.9], [5.0, 1.7]);
    let mut wr = reverb_mono(&in_r, rt60, damp, [31.1, 38.9, 45.7, 55.3], [5.3, 1.9]);
    one_pole_hp(&mut wl, 220.0);
    one_pole_hp(&mut wr, 220.0);
    one_pole_lp(&mut wl, 5600.0);
    one_pole_lp(&mut wr, 5600.0);
    for i in 0..n {
        buf.l[i] += wl[i] * wet;
        buf.r[i] += wr[i] * wet;
    }
}

// ---------------------------------------------------------------------------
// Oscillator / noise helpers
// ---------------------------------------------------------------------------

/// Free-running frequency sweep with arbitrary envelope.
fn sweep_wave(
    secs: f32,
    freq: impl Fn(f32, f32) -> f32, // (normalized 0..1, seconds)
    wave: &Table,
    amp: impl Fn(f32, f32) -> f32, // (normalized 0..1, seconds)
) -> Vec<f32> {
    let n = (RATE as f32 * secs) as usize;
    let mut phase = 0.0f64;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / n as f32;
        let ts = i as f32 / RATE as f32;
        phase += freq(t, ts) as f64 / RATE as f64;
        out.push(sample(wave, phase) * amp(t, ts));
    }
    out
}

/// Short exponentially decaying band-passed noise burst (normalized to 1).
fn noise_band(secs: f32, tau: f32, fc: f32, q: f32, seed: u32) -> Vec<f32> {
    let n = (RATE as f32 * secs) as usize;
    let mut xs = Vec::with_capacity(n);
    let mut s = seed.wrapping_mul(2654435761).wrapping_add(1);
    for i in 0..n {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        let noise = ((s >> 9) as f32 / 4_194_304.0) * 2.0 - 1.0;
        let ts = i as f32 / RATE as f32;
        xs.push(noise * (-ts / tau).exp());
    }
    svf_bandpass(&mut xs, fc, q);
    normalize(&mut xs, 1.0);
    xs
}

/// Short pitched thump with decaying sine sweep (used for gulp / kick bodies).
fn thump(secs: f32, f0: f32, f1: f32, tau: f32) -> Vec<f32> {
    let n = (RATE as f32 * secs) as usize;
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0f64;
    for i in 0..n {
        let ts = i as f32 / RATE as f32;
        let f = f1 + (f0 - f1) * (-ts / (tau * 2.0)).exp();
        phase += f as f64 / RATE as f64;
        let env = (ts / 0.0015).min(1.0)
            * (-ts / tau).exp()
            * ((secs - ts) / 0.008).clamp(0.0, 1.0);
        out.push((TAU * phase as f32).sin() * env);
    }
    out
}

// ---------------------------------------------------------------------------
// Voices
// ---------------------------------------------------------------------------

/// Waka ("wa-ka") pitch curve: asymmetric arcade pair — the falling "wa"
/// sweeps 492 -> 211 Hz, the rising "ka" sweeps 164 -> 445 Hz.
fn waka_pitch(rising: bool, t: f32) -> f32 {
    if rising {
        164.0 + (445.0 - 164.0) * t
    } else {
        492.0 + (211.0 - 492.0) * t
    }
}

fn waka_wav(rising: bool) -> Vec<u8> {
    let secs = 0.084f32;
    let table = pulse_table_limited(0.35, 28);
    let attack = 0.002 / secs;
    let release = 0.011 / secs;
    let mut voice = sweep_wave(
        secs,
        |t, _| waka_pitch(rising, t.clamp(0.0, 1.0)),
        &table,
        move |t, _| {
            let a = (t / attack).min(1.0);
            let d = 1.0 - 0.2 * t;
            let rel = if t > 1.0 - release {
                raised_cos((1.0 - t) / release)
            } else {
                1.0
            };
            a * d * rel
        },
    );
    // Nasal formant
    peaking_eq(&mut voice, 1200.0, 1.4, 3.5);
    // Consonant noise chiff ("w"/"k" contact)
    let chiff = noise_band(0.004, 0.0012, if rising { 2200.0 } else { 1700.0 }, 1.6, if rising { 0x1234 } else { 0x5678 });
    let cgain = if rising { 0.22 } else { 0.13 };
    for (i, c) in chiff.iter().enumerate() {
        if i < voice.len() {
            voice[i] += c * cgain;
        }
    }
    let n = voice.len();
    let mut buf = Buf::new(n + 32);
    // subtle alternating pan (+-6%) keeps the waka pair centered but alive
    buf.add_panned(&voice, 1.0, if rising { 0.06 } else { -0.06 }, 0);
    saturate_channel(&mut buf.l, 1.6);
    saturate_channel(&mut buf.r, 1.6);
    one_pole_hp(&mut buf.l, 90.0);
    one_pole_hp(&mut buf.r, 90.0);
    fade_edges(&mut buf, 0.0005, 0.002);
    finalize_mix(&mut buf, n, -16.5, -5.0);
    wav_bytes_stereo(&buf.l, &buf.r)
}

/// Original "reed siren" wave: k^-0.7 harmonics with odd emphasis.
fn siren_reed_table() -> Table {
    let mut parts = Vec::new();
    for k in 1..=10u32 {
        let kf = k as f32;
        let odd = if k % 2 == 1 { 1.15 } else { 0.9 };
        parts.push((k, kf.powf(-0.7) * odd, 0.0));
    }
    partial_table(&parts)
}

/// Public behavioral reference for the 5 siren stages: (f_lo, f_hi, period_s).
const SIREN_STAGES: [(f32, f32, f32); 5] = [
    (375.0, 938.0, 0.396),
    (469.0, 1113.0, 0.363),
    (563.0, 1266.0, 0.330),
    (703.0, 1441.0, 0.297),
    (844.0, 1594.0, 0.264),
];

/// Ghost siren loop, 5 stages: triangle-ramp frequency sweep, period-exact
/// phase, centered reed tone with a high-passed side bloom.
fn siren_wav(stage: usize) -> Vec<u8> {
    let (lo, hi, period_s) = SIREN_STAGES[stage.min(4)];
    let table = siren_reed_table();
    let n_period = (period_s * RATE as f32).round() as usize;
    let cycles = 2usize;
    let n = n_period * cycles;
    let t_actual = n_period as f32 / RATE as f32;
    let fc = (lo + hi) * 0.5;
    let amp = (hi - lo) * 0.5;
    let m = (fc * t_actual).round().max(1.0);
    let base = m / t_actual;
    // Discrete zero-mean triangle so the accumulated phase lands on an exact
    // integer cycle boundary at the loop seam.
    let mut tris = Vec::with_capacity(n_period);
    for i in 0..n_period {
        let u = i as f32 / n_period as f32;
        tris.push(4.0 * (u - 0.5).abs() - 1.0); // +1 at edges, -1 at center
    }
    let tri_mean = tris.iter().sum::<f32>() / n_period as f32;
    let mut freqs = Vec::with_capacity(n);
    for i in 0..n {
        freqs.push(base + amp * (tris[i % n_period] - tri_mean));
    }
    let win = ((0.0018 * RATE as f32).round() as usize).max(1);
    let sm = circular_moving_avg(&freqs, win);
    let mut phase = 0.0f64;
    let mut mono = vec![0.0f32; n];
    for i in 0..n {
        phase += sm[i] as f64 / RATE as f64;
        mono[i] = sample(&table, phase);
    }
    // Side-only bloom: high-passed, delayed copy of the center channel.
    let mut hp_side = mono.clone();
    filter_circular_hp(&mut hp_side, 650.0);
    let d = (0.009 * RATE as f32) as usize;
    let mut buf = Buf::new(n);
    for i in 0..n {
        let s = 0.46 * hp_side[(i + n - d % n) % n];
        buf.l[i] = mono[i] + s;
        buf.r[i] = mono[i] - s;
    }
    peaking_eq_circular(&mut buf.l, 1800.0, 1.2, 2.0);
    peaking_eq_circular(&mut buf.r, 1800.0, 1.2, 2.0);
    filter_circular(&mut buf.l, 7500.0, 180.0);
    filter_circular(&mut buf.r, 7500.0, 180.0);
    let drive = 1.25f32;
    let norm = drive.tanh();
    for ch in [&mut buf.l, &mut buf.r] {
        for x in ch.iter_mut() {
            *x = (*x * drive).tanh() / norm;
        }
    }
    mono_bass(&mut buf, 150.0, true);
    finalize_mix(&mut buf, n, -20.0, -9.0);
    // Rotate the loop by a quarter period so the seam sits in the middle of a
    // ramp rather than on the triangle turnaround corner.
    let shift = (n_period / 4) % n;
    let l: Vec<f32> = (0..n).map(|i| buf.l[(i + shift) % n]).collect();
    let r: Vec<f32> = (0..n).map(|i| buf.r[(i + shift) % n]).collect();
    wav_bytes_stereo(&l, &r)
}

/// Ghost growl wave: strong mid harmonics for small-speaker translation.
fn fright_growl_table() -> Table {
    partial_table(&[
        (1, 0.55, 0.0), (2, 0.95, 0.05), (3, 0.80, 0.10), (4, 0.65, 0.02),
        (5, 0.50, 0.08), (6, 0.40, 0.12), (7, 0.30, 0.0), (8, 0.22, 0.05),
        (9, 0.18, 0.10), (10, 0.14, 0.02),
    ])
}

fn fright_hi_table() -> Table {
    partial_table(&[
        (1, 0.70, 0.0), (2, 1.0, 0.10), (3, 0.70, 0.20),
        (4, 0.50, 0.05), (5, 0.35, 0.15), (6, 0.25, 0.0),
    ])
}

/// Frightened-ghost growl loop: 8 retriggered 132 ms rising ramps (64 -> 280
/// Hz) with a per-leg "wub" tongue, octave layer and stereo side bloom.
fn fright_wav() -> Vec<u8> {
    let table = fright_growl_table();
    let hi_table = fright_hi_table();
    let legs = 8usize;
    let leg_n = (0.132 * RATE as f32).round() as usize;
    let n = leg_n * legs;
    let leg_t = leg_n as f32 / RATE as f32;
    let m = (172.0 * leg_t).round().max(1.0);
    let fc = m / leg_t;
    let a = 108.0f32;
    let mut freqs = Vec::with_capacity(n);
    for i in 0..n {
        let u = (i % leg_n) as f32 / leg_n as f32;
        freqs.push(fc + a * (2.0 * u - 1.0));
    }
    let sm = circular_moving_avg(&freqs, (0.0025 * RATE as f32) as usize);
    let total: f32 = sm.iter().map(|f| f / RATE as f32).sum();
    let scale = total.round().max(1.0) / total;
    let mut phase = 0.0f64;
    let mut phase_hi = 0.0f64;
    let mut mono = vec![0.0f32; n];
    for i in 0..n {
        let f = sm[i] * scale;
        phase += f as f64 / RATE as f64;
        phase_hi += 2.0 * f as f64 / RATE as f64;
        let u = (i % leg_n) as f32 / leg_n as f32;
        // smooth per-leg "wub" envelope, continuous at leg boundaries
        let leg_env = 0.78 + 0.22 * (PI * u).sin();
        let s = sample(&table, phase) + 0.40 * sample(&hi_table, phase_hi);
        mono[i] = s * leg_env;
    }
    // Stereo: mono bass center, high-passed delayed side bloom + slow pan LFO.
    let mut hp = mono.clone();
    filter_circular_hp(&mut hp, 250.0);
    let d = (0.008 * RATE as f32) as usize;
    let mut buf = Buf::new(n);
    for i in 0..n {
        let t = i as f32 / n as f32;
        let m_sig = mono[i] * 0.82;
        let s_sig = 0.30 * hp[(i + n - d % n) % n];
        let pan = 1.0 + 0.06 * (TAU * 2.0 * t).sin();
        buf.l[i] = (m_sig + s_sig) * pan;
        buf.r[i] = (m_sig - s_sig) / pan;
    }
    peaking_eq_circular(&mut buf.l, 750.0, 1.2, 3.0);
    peaking_eq_circular(&mut buf.r, 750.0, 1.2, 3.0);
    peaking_eq_circular(&mut buf.l, 1800.0, 1.5, 2.5);
    peaking_eq_circular(&mut buf.r, 1800.0, 1.5, 2.5);
    filter_circular(&mut buf.l, 6500.0, 45.0);
    filter_circular(&mut buf.r, 6500.0, 45.0);
    let drive = 1.3f32;
    let norm = drive.tanh();
    for ch in [&mut buf.l, &mut buf.r] {
        for x in ch.iter_mut() {
            *x = (*x * drive).tanh() / norm;
        }
    }
    mono_bass(&mut buf, 150.0, true);
    finalize_mix(&mut buf, n, -19.5, -9.0);
    wav_bytes_stereo(&buf.l, &buf.r)
}

/// Eyes-returning loop: 3 descending zips of 264 ms sweeping ~2484 -> 375 Hz,
/// alternating stereo pan each leg with a short air delay.
fn eyes_wav() -> Vec<u8> {
    let table = partial_table(&[(1, 1.0, 0.0), (2, 0.15, 0.0), (3, 0.08, 0.0)]);
    let legs = 3usize;
    let leg_n = (0.264 * RATE as f32).round() as usize;
    let n = leg_n * legs;
    let leg_t = leg_n as f32 / RATE as f32;
    let (hi, lo) = (2484.0f32, 375.0f32);
    let fc = (hi + lo) * 0.5;
    let a = (hi - lo) * 0.5;
    let m = (fc * leg_t).round().max(1.0);
    let base = m / leg_t;
    let mut mono = vec![0.0f32; n];
    let mut phase = 0.0f64;
    for i in 0..n {
        let u = (i % leg_n) as f32 / leg_n as f32;
        // discrete zero-mean ramp keeps each leg's cycles exactly integral
        let g = 0.5 - u - 0.5 / leg_n as f32;
        let f = base + 2.0 * a * g;
        phase += f as f64 / RATE as f64;
        let slew = (u * leg_n as f32 / (0.002 * RATE as f32)).min(1.0);
        let env = (0.55 + 0.45 * slew) * (1.0 - 0.12 * u);
        mono[i] = sample(&table, phase) * env;
    }
    let mut buf = Buf::new(n);
    let pans = [-0.50f32, 0.50, -0.50];
    for (leg, &pan) in pans.iter().enumerate() {
        let angle = (pan + 1.0) * 0.25 * PI;
        let (gl, gr) = (angle.cos(), angle.sin());
        for j in 0..leg_n {
            let i = leg * leg_n + j;
            buf.l[i] += mono[i] * gl;
            buf.r[i] += mono[i] * gr;
        }
    }
    widen_circular(&mut buf, 400.0, 5.0, 0.30);
    peaking_eq_circular(&mut buf.l, 2000.0, 1.2, 1.5);
    peaking_eq_circular(&mut buf.r, 2000.0, 1.2, 1.5);
    filter_circular(&mut buf.l, 11000.0, 180.0);
    filter_circular(&mut buf.r, 11000.0, 180.0);
    mono_bass(&mut buf, 180.0, true);
    finalize_mix(&mut buf, n, -19.5, -9.0);
    wav_bytes_stereo(&buf.l, &buf.r)
}

/// Ghost-eaten pitch curve: accelerating rise 105 -> 720 Hz.
fn ghost_pitch(t: f32) -> f32 {
    105.0 * (720.0f32 / 105.0).powf(t.powf(1.12))
}

/// Ghost-eaten "bwoooOOOP": 0.528 s increasing buzz through an original fuzz
/// reed wave, body at half frequency, decaying 42 Hz growl AM, stereo side
/// bloom and a short plate. Immediate onset, clean 15 ms release.
fn ghost_eaten_wav() -> Vec<u8> {
    let table = partial_table(&[
        (1, 1.0, 0.0), (2, 0.65, 0.15), (3, 0.85, 0.35), (4, 0.5, 0.1),
        (5, 0.7, 0.3), (6, 0.35, 0.05), (7, 0.45, 0.25), (8, 0.2, 0.4),
        (9, 0.25, 0.15), (10, 0.18, 0.3), (11, 0.15, 0.05), (12, 0.12, 0.2),
        (13, 0.1, 0.4), (14, 0.08, 0.1), (15, 0.07, 0.3), (16, 0.06, 0.05),
    ]);
    let body_table = partial_table(&[
        (1, 1.0, 0.0), (2, 0.6, 0.2), (3, 0.7, 0.1), (4, 0.4, 0.3),
        (5, 0.45, 0.0), (6, 0.3, 0.2), (7, 0.2, 0.1), (8, 0.15, 0.3),
    ]);
    let secs = 0.528f32;
    let dry = (secs * RATE as f32) as usize;
    let tail = (0.42 * RATE as f32) as usize;
    let release_frac = 0.15 / 0.528;

    let env = move |t: f32, ts: f32| -> f32 {
        let attack = (t / (0.002 / 0.528)).min(1.0) * 0.85;
        let swell = if t < 0.70 { 0.85 + 0.15 * (t / 0.70) } else { 1.0 };
        let rel = if t > 1.0 - release_frac {
            raised_cos((1.0 - t) / release_frac)
        } else {
            1.0
        };
        let depth = 0.28 - 0.22 * (t / 0.60).min(1.0);
        let growl = 1.0 + depth * (TAU * 42.0 * ts).sin();
        attack * swell * rel * growl
    };
    let lead = sweep_wave(secs, |t, _| ghost_pitch(t), &table, env);
    let body = sweep_wave(secs, |t, _| 0.5 * ghost_pitch(t), &body_table, move |t, ts| {
        env(t, ts) * 0.35
    });
    let mut mono = lead;
    for (a, b) in mono.iter_mut().zip(body.iter()) {
        *a += *b;
    }
    // side bloom grows toward the tail
    let mut hp = mono.clone();
    one_pole_hp(&mut hp, 300.0);
    let d = (0.012 * RATE as f32) as usize;
    let mut buf = Buf::new(dry + tail);
    for i in 0..dry {
        let u = i as f32 / dry as f32;
        let m = mono[i] * 0.72;
        let s = if i >= d { 0.38 * u * hp[i - d] } else { 0.0 };
        buf.l[i] = m + s;
        buf.r[i] = m - s;
    }
    // onset pluck for punch
    let pluck = noise_band(0.006, 0.0015, 1200.0, 1.8, 0x77aa);
    add_mono_at(&mut buf, 0.0, &pluck, 0.28, 0.0);
    saturate_channel(&mut buf.l, 2.2);
    saturate_channel(&mut buf.r, 2.2);
    one_pole_hp(&mut buf.l, 70.0);
    one_pole_hp(&mut buf.r, 70.0);
    widen(&mut buf, 320.0, 10.0, 0.30);
    add_room(&mut buf, 0.14, 0.50, 0.35, 15.0);
    mono_bass(&mut buf, 150.0, false);
    fade_edges(&mut buf, 0.001, 0.02);
    finalize_mix(&mut buf, dry, -12.5, -4.0);
    wav_bytes_stereo(&buf.l, &buf.r)
}

/// Fruit-swallow pitch curves: descent 560 -> 70 Hz ("glooo"), rise 75 -> 520
/// Hz ("ulp").
fn fruit_desc_pitch(u: f32) -> f32 {
    560.0 * (70.0f32 / 560.0).powf(u.powf(0.9))
}
fn fruit_rise_pitch(v: f32) -> f32 {
    75.0 * (520.0f32 / 75.0).powf(v.powf(0.9))
}

/// Fruit-eaten swallow: "gl" noise contact + thump, descending "glooo" with
/// resonant sweep and growing sub-octave, "ulp" closure transient, then a
/// swelling upward swallow with gurgle and closing filter. Zero-click edges.
fn fruit_wav() -> Vec<u8> {
    let lead_t = pulse_table_limited(0.30, 28);
    let sub_t = partial_table(&[(1, 1.0, 0.0), (2, 0.15, 0.0), (3, 0.20, 0.05)]);
    let secs = 0.44f32;
    let dry = (secs * RATE as f32) as usize;
    let tail = (0.34 * RATE as f32) as usize;
    let split = 0.185f32;
    let d1 = (split * RATE as f32) as usize;
    let d2 = dry - d1;

    // Descent 0..185 ms
    let mut desc_lead = Vec::with_capacity(d1);
    let mut desc_sub = Vec::with_capacity(d1);
    let mut phase = 0.0f64;
    let mut sub_phase = 0.0f64;
    for i in 0..d1 {
        let ts = i as f32 / RATE as f32;
        let u = ts / split;
        let f = fruit_desc_pitch(u);
        phase += f as f64 / RATE as f64;
        sub_phase += 0.5 * f as f64 / RATE as f64;
        let atk = (ts / 0.003).min(1.0);
        let amp = atk * (1.0 - 0.65 * u);
        desc_lead.push(sample(&lead_t, phase) * amp);
        let sg = 0.20 + 0.25 * u;
        desc_sub.push(sample(&sub_t, sub_phase) * sg * atk);
    }
    svf_lowpass(&mut desc_lead, |u| 4000.0 * (900.0f32 / 4000.0).powf(u), 1.8);

    // Rising swallow 185..440 ms
    let rise_secs = secs - split;
    let mut rise_lead = Vec::with_capacity(d2);
    let mut rise_sub = Vec::with_capacity(d2);
    let mut phase = 0.0f64;
    let mut sub_phase = 0.0f64;
    for i in 0..d2 {
        let ts = i as f32 / RATE as f32;
        let v = (ts / rise_secs).min(1.0);
        let f = fruit_rise_pitch(v) * (1.0 + 0.015 * (TAU * 19.0 * (split + ts)).sin());
        phase += f as f64 / RATE as f64;
        sub_phase += 0.5 * f as f64 / RATE as f64;
        let atk = (ts / 0.003).min(1.0);
        let swell = if v < 0.03 {
            0.45
        } else if v < 0.65 {
            0.45 + 0.55 * ((v - 0.03) / 0.62)
        } else {
            1.0
        };
        let release = if v > 0.875 {
            raised_cos((1.0 - v) / 0.125)
        } else {
            1.0
        };
        let gurgle = 1.0 + 0.10 * (TAU * 34.0 * (split + ts)).sin();
        let env = atk * swell * release * gurgle;
        rise_lead.push(sample(&lead_t, phase) * env);
        let sgenv = 0.45 * (1.0 - 0.70 * v) * release * atk;
        rise_sub.push(sample(&sub_t, sub_phase) * sgenv);
    }
    svf_lowpass(&mut rise_lead, |v| 2600.0 * (900.0f32 / 2600.0).powf(v.min(1.0)), 1.5);

    let mut mono = vec![0.0f32; dry];
    for i in 0..d1 {
        mono[i] += desc_lead[i] + desc_sub[i];
    }
    for j in 0..d2 {
        mono[d1 + j] += rise_lead[j] + rise_sub[j];
    }

    let mut buf = Buf::new(dry + tail);
    add_mono_at(&mut buf, 0.0, &mono, 0.62, 0.0);
    // "gl" contact: noise + thump; "ulp" closure: noise + thump
    let gl_noise = thump_noise(0.03, 0.005, 1100.0, 1.6, 0x11a1);
    add_mono_at(&mut buf, 0.0, &gl_noise, 0.11, 0.22);
    add_mono_at(&mut buf, 0.0, &thump(0.07, 140.0, 80.0, 0.018), 0.34, -0.10);
    let ulp_noise = thump_noise(0.04, 0.012, 650.0, 1.8, 0x22b2);
    add_mono_at(&mut buf, 0.185, &ulp_noise, 0.18, -0.22);
    add_mono_at(&mut buf, 0.185, &thump(0.07, 110.0, 65.0, 0.020), 0.32, 0.08);
    widen(&mut buf, 320.0, 8.0, 0.46);
    saturate_channel(&mut buf.l, 1.5);
    saturate_channel(&mut buf.r, 1.5);
    one_pole_hp(&mut buf.l, 55.0);
    one_pole_hp(&mut buf.r, 55.0);
    add_room(&mut buf, 0.14, 0.35, 0.40, 12.0);
    mono_bass(&mut buf, 150.0, false);
    fade_edges(&mut buf, 0.002, 0.01);
    finalize_mix(&mut buf, dry, -12.5, -4.5);
    wav_bytes_stereo(&buf.l, &buf.r)
}

fn thump_noise(secs: f32, tau: f32, fc: f32, q: f32, seed: u32) -> Vec<f32> {
    noise_band(secs, tau, fc, q, seed)
}

/// Pac-Man death cue (~3.25 s): 24-leg zigzag "bwoo-bwoo-bwoo" warble with
/// descending base pitch and volume, then two falling last notes and a pop
/// accent inside the 3.2 s Dying window. Stereo width grows over the cue and a
/// wide 1.2 s hall tail decays to silence by 3.3 s.
fn death_wav() -> Vec<u8> {
    let table = pulse_table_limited(0.5, 20);
    let secs = 3.25f32;
    let n = (secs * RATE as f32) as usize;
    let leg_s = 0.098f32;
    let leg_n = (leg_s * RATE as f32) as usize;
    let legs = 24usize;

    // 1) Zigzag warble 0..2.352 s
    let warble_len = leg_n * legs;
    let mut warble = vec![0.0f32; warble_len];
    let mut phase = 0.0f64;
    for k in 0..legs {
        let fc = 735.0 * 0.925f32.powi(k as i32);
        let gain = 10f32.powf(-1.5 * (k as f32 / 3.0) / 20.0);
        for j in 0..leg_n {
            let u = j as f32 / leg_n as f32;
            let ramp = if k % 2 == 0 { 2.0 * u - 1.0 } else { 1.0 - 2.0 * u };
            let f = fc * (1.0 + 0.095 * ramp);
            phase += f as f64 / RATE as f64;
            let atk = (j as f32 / (0.002 * RATE as f32)).min(1.0);
            let env = gain * (0.92 + 0.08 * atk) * (1.0 - 0.03 * u);
            warble[k * leg_n + j] = sample(&table, phase) * env;
        }
    }
    svf_lowpass(&mut warble, |t| 6500.0 * (1800.0f32 / 6500.0).powf(t), 0.9);

    // 2) Last two notes 2.40..2.75 s
    let note = |dur: f32, f0: f32, f1: f32, gain: f32| -> Vec<f32> {
        let atk = 0.005 / dur;
        let rel = 0.25;
        sweep_wave(
            dur,
            move |t, _| f0 + (f1 - f0) * t,
            &table,
            move |t, _| {
                let a = (t / atk).min(1.0);
                let d = 1.0 - 0.35 * t;
                let r = if t > 1.0 - rel {
                    raised_cos((1.0 - t) / rel)
                } else {
                    1.0
                };
                gain * a * d * r
            },
        )
    };
    let n1 = note(0.16, 165.0, 125.0, 0.55);
    let n2 = note(0.19, 110.0, 82.0, 0.52);

    let mut buf = Buf::new(n);
    add_mono_at(&mut buf, 0.0, &warble, 0.78, 0.0);
    add_mono_at(&mut buf, 2.40, &n1, 1.0, 0.0);
    add_mono_at(&mut buf, 2.56, &n2, 1.0, 0.0);
    // 3) Pop / starburst accent 2.90 s
    let mut pop = thump(0.10, 120.0, 55.0, 0.04);
    normalize(&mut pop, 1.0);
    add_mono_at(&mut buf, 2.90, &pop, 0.42, 0.0);
    let pop_noise = noise_band(0.03, 0.010, 800.0, 1.4, 0x5109);
    add_mono_at(&mut buf, 2.90, &pop_noise, 0.24, 0.0);

    // Dry center with growing stereo side pair (after 0.3 s)
    let mut dry = Buf::new(n);
    let mut hp = buf.l.clone();
    one_pole_hp(&mut hp, 220.0);
    let d = (0.014 * RATE as f32) as usize;
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let m = buf.l[i] * 0.9;
        let w = if t > 0.3 {
            ((t - 0.3) / 0.5).min(1.0) * 0.75
        } else {
            0.0
        };
        let s = if i >= d { w * hp[i - d] } else { 0.0 };
        dry.l[i] = m + s;
        dry.r[i] = m - s;
    }
    // Slight saturation, wide hall tail
    saturate_channel(&mut dry.l, 1.6);
    saturate_channel(&mut dry.r, 1.6);
    one_pole_hp(&mut dry.l, 50.0);
    one_pole_hp(&mut dry.r, 50.0);
    add_room(&mut dry, 0.18, 1.20, 0.30, 25.0);
    mono_bass(&mut dry, 150.0, false);
    fade_edges(&mut dry, 0.001, 0.05);
    // Normalize so the opening 0.5 s sits ~ -10 dBFS while the tail is quiet.
    let early = (0.5 * RATE as f32) as usize;
    let early_rms = stereo_rms_active(&dry, early).max(1e-9);
    let target = 10f32.powf(-10.0 / 20.0);
    let g = (target / early_rms) * 0.85;
    for x in dry.l.iter_mut() {
        *x *= g;
    }
    for x in dry.r.iter_mut() {
        *x *= g;
    }
    finalize_mix(&mut dry, n, -14.5, -2.5);
    wav_bytes_stereo(&dry.l, &dry.r)
}

/// Extra-life "extend": 10 repeated same-pitch dings at 0.195 s spacing
/// (~1.95 s cadence), bright bell-like partials, alternating stereo pans,
/// plate tail, with the 10th ding accented.
fn extra_life_wav() -> Vec<u8> {
    let ding_t = partial_table(&[
        (1, 1.0, 0.0), (2, 0.52, 0.10), (3, 0.36, 0.20),
        (4, 0.28, 0.0), (5, 0.22, 0.10),
    ]);
    let spacing = 0.195f32;
    let count = 10usize;
    let buf_secs = 2.30f32;
    let n = (buf_secs * RATE as f32) as usize;
    let mut buf = Buf::new(n);
    for d in 0..count {
        let last = d == count - 1;
        let f0 = 375.0 * if last { 1.0058 } else { 1.0 };
        let gate = if last { 0.245 } else { 0.165 };
        let tau = if last { 0.072 } else { 0.055 };
        let gain = if last { 1.2 } else { 0.9 };
        let start_s = d as f32 * spacing;
        let ding_secs = gate + 0.03;
        let dn = (ding_secs * RATE as f32) as usize;
        let mut phase = 0.0f64;
        let mut bphase = 0.0f64;
        let mut note = vec![0.0f32; dn];
        for i in 0..dn {
            let ts = i as f32 / RATE as f32;
            let atk = (ts / 0.0015).min(1.0);
            let dec = 0.25 + 0.75 * (-ts / tau).exp();
            let rel = if ts > gate {
                raised_cos(((ding_secs - ts) / (ding_secs - gate)).clamp(0.0, 1.0))
            } else {
                1.0
            };
            // gentle +10 cent scoop on the final ding
            let scoop = if last {
                1.0 - 0.0058 * (1.0 - (ts / 0.06).min(1.0))
            } else {
                1.0
            };
            phase += (f0 * scoop) as f64 / RATE as f64;
            bphase += (f0 * scoop * 5.4) as f64 / RATE as f64;
            let v = sample(&ding_t, phase) * 0.8 + (TAU * bphase as f32).sin() * 0.22;
            note[i] = v * atk * dec * rel * gain;
        }
        let pan = if last {
            0.0
        } else if d % 2 == 0 {
            -0.55
        } else {
            0.55
        };
        add_mono_at(&mut buf, start_s, &note, 1.0, pan);
    }
    saturate_channel(&mut buf.l, 1.4);
    saturate_channel(&mut buf.r, 1.4);
    add_room(&mut buf, 0.14, 0.80, 0.35, 12.0);
    one_pole_hp(&mut buf.l, 120.0);
    one_pole_hp(&mut buf.r, 120.0);
    mono_bass(&mut buf, 150.0, false);
    finalize_mix(&mut buf, (1.98 * RATE as f32) as usize, -12.5, -4.0);
    wav_bytes_stereo(&buf.l, &buf.r)
}

/// Original swing intro fanfare (~1.92 s): 16 swung eighths over C - Am - F -
/// G resolving to a held C major chord, with lead, chord arpeggio, bouncing
/// bass, shaker and soft kick, plate reverb and stereo staging.
fn intro_wav() -> Vec<u8> {
    let lead_t = pulse_table_limited(0.18, 8);
    let harm_t = pulse_table_limited(0.25, 6);
    let bass_t = pulse_table_limited(0.5, 12);
    let eighth = 0.084f32;
    let pair = 2.0 * eighth;
    let on = 0.58 * pair;
    let slot_time = |slot: f32| -> f32 {
        let p = (slot * 0.5).floor();
        let w = slot - p * 2.0;
        p * pair + if w < 1.0 { w * on } else { on + (w - 1.0) * (pair - on) }
    };
    let final_start = slot_time(16.0); // 1.344 s
    let final_hold = 0.36f32;
    let active_end = final_start + final_hold; // 1.704 s
    let total = 1.92f32;
    let n = (total * RATE as f32) as usize;
    let mut buf = Buf::new(n);

    // Lead melody: (slot, dur slots, freq, accent)
    let lead_notes: &[(f32, f32, f32, f32)] = &[
        (0.0, 1.0, 523.25, 1.00), (1.0, 1.0, 659.25, 0.82), (2.0, 1.0, 783.99, 0.90), (3.0, 1.0, 1046.50, 0.86),
        (4.0, 1.0, 440.00, 1.00), (5.0, 1.0, 523.25, 0.82), (6.0, 1.0, 659.25, 0.90), (7.0, 1.0, 880.00, 0.86),
        (8.0, 1.0, 698.46, 1.00), (9.0, 1.0, 880.00, 0.82), (10.0, 1.0, 1046.50, 0.90), (11.0, 1.0, 880.00, 0.82),
        (12.0, 1.0, 783.99, 1.00), (13.0, 1.0, 987.77, 0.82), (14.0, 1.0, 1174.66, 0.90), (15.0, 1.0, 987.77, 0.86),
    ];
    for &(slot, dslots, freq, acc) in lead_notes {
        let s = slot_time(slot);
        let e = slot_time(slot + dslots);
        let dur = (e - s).max(0.06) * 1.02;
        add_note(&mut buf, &lead_t, s, dur, freq, 0.52 * acc, -0.08, 0.80, None);
    }
    // Final held C6 lead with delayed vibrato + held C-major harmony
    add_note(&mut buf, &lead_t, final_start, final_hold + 0.05, 1046.50, 0.52, -0.05, 0.86, Some((5.8, 10.0)));
    add_note(&mut buf, &harm_t, final_start, final_hold + 0.05, 659.25, 0.26, 0.30, 0.86, None);
    add_note(&mut buf, &harm_t, final_start, final_hold + 0.05, 783.99, 0.26, 0.45, 0.86, None);

    // Chord arpeggio in sixteenths, panned right
    let arps: [[f32; 8]; 4] = [
        [329.63, 392.00, 523.25, 392.00, 329.63, 392.00, 523.25, 659.25], // C
        [261.63, 329.63, 440.00, 329.63, 261.63, 329.63, 440.00, 523.25], // Am
        [349.23, 440.00, 523.25, 440.00, 349.23, 440.00, 523.25, 698.46], // F
        [293.66, 392.00, 493.88, 392.00, 293.66, 392.00, 493.88, 587.33], // G
    ];
    for slot in 0..16usize {
        let s0 = slot_time(slot as f32);
        let s1 = slot_time(slot as f32 + 0.5);
        for (k, st) in [s0, s1].iter().enumerate() {
            let freq = arps[slot / 4][(slot % 4) * 2 + k];
            add_note(&mut buf, &harm_t, *st, 0.085, freq, 0.15, 0.45, 0.55, None);
        }
    }

    // Bouncing bass with sine sub, low-passed for roundness
    let bass_notes: &[(f32, f32)] = &[
        (0.0, 130.81), (1.0, 130.81), (2.0, 196.00), (3.0, 130.81),
        (4.0, 110.00), (5.0, 110.00), (6.0, 164.81), (7.0, 110.00),
        (8.0, 87.31), (9.0, 87.31), (10.0, 130.81), (11.0, 87.31),
        (12.0, 98.00), (13.0, 98.00), (14.0, 146.83), (15.0, 98.00),
    ];
    let bass_len = (final_start * RATE as f32) as usize;
    let mut bass_layer = vec![0.0f32; bass_len];
    for &(slot, freq) in bass_notes {
        let s = slot_time(slot);
        let e = slot_time(slot + 1.0);
        let dur = ((e - s) * 1.02).max(0.06);
        let note = sweep_wave(dur, |_, _| freq, &bass_t, |t, _| {
            let a = (t / (0.004 / dur)).min(1.0);
            let decay = 1.0 - 0.25 * t;
            let rel = if t > 0.70 { raised_cos((1.0 - t) / 0.30) } else { 1.0 };
            a * decay * rel
        });
        let sub = sweep_wave(dur, |_, _| freq, &partial_table(&[(1, 1.0, 0.0)]), |t, _| {
            let rel = if t > 0.70 { raised_cos((1.0 - t) / 0.30) } else { 1.0 };
            rel * 0.45
        });
        let start = (s * RATE as f32) as usize;
        for (i, (&v, &u)) in note.iter().zip(sub.iter()).enumerate() {
            if start + i < bass_len {
                bass_layer[start + i] += v * 0.8 + u;
            }
        }
    }
    one_pole_lp(&mut bass_layer, 1200.0);
    add_mono_at(&mut buf, 0.0, &bass_layer, 0.44, 0.0);
    // final held bass C2 + C3
    let held = sweep_wave(final_hold + 0.05, |_, _| 65.41, &bass_t, |t, _| {
        let a = (t / 0.03).min(1.0);
        let rel = if t > 0.72 { raised_cos((1.0 - t) / 0.28) } else { 1.0 };
        a * rel
    });
    add_mono_at(&mut buf, final_start, &held, 0.42, 0.0);
    let held3 = sweep_wave(final_hold + 0.05, |_, _| 130.81, &bass_t, |t, _| {
        let a = (t / 0.03).min(1.0);
        let rel = if t > 0.72 { raised_cos((1.0 - t) / 0.28) } else { 1.0 };
        a * rel
    });
    add_mono_at(&mut buf, final_start, &held3, 0.26, 0.0);

    // Percussion: shaker on offbeats, soft kick on beats
    for e in 0..16usize {
        if e % 2 == 1 {
            let sh = noise_band(0.012, 0.004, 9000.0, 1.2, 0x5a00 + e as u32 * 31);
            let pan = if (e / 2) % 2 == 0 { -0.35 } else { 0.35 };
            add_mono_at(&mut buf, slot_time(e as f32), &sh, 0.055, pan);
        }
        if e % 4 == 0 {
            add_mono_at(&mut buf, slot_time(e as f32), &thump(0.08, 95.0, 45.0, 0.03), 0.22, 0.0);
        } else if e % 2 == 0 {
            add_mono_at(&mut buf, slot_time(e as f32), &thump(0.06, 90.0, 45.0, 0.025), 0.11, 0.0);
        }
    }
    widen(&mut buf, 350.0, 11.0, 0.38);
    add_room(&mut buf, 0.16, 0.80, 0.35, 20.0);
    saturate_channel(&mut buf.l, 1.25);
    saturate_channel(&mut buf.r, 1.25);
    one_pole_hp(&mut buf.l, 55.0);
    one_pole_hp(&mut buf.r, 55.0);
    mono_bass(&mut buf, 150.0, false);
    fade_edges(&mut buf, 0.001, 0.03);
    finalize_mix(&mut buf, (active_end * RATE as f32) as usize, -14.0, -3.0);
    wav_bytes_stereo(&buf.l, &buf.r)
}

/// Renders a single note into `buf` at `start` seconds.
#[allow(clippy::too_many_arguments)]
fn add_note(
    buf: &mut Buf,
    table: &Table,
    start_s: f32,
    dur: f32,
    freq: f32,
    gain: f32,
    pan: f32,
    gate: f32,
    vib: Option<(f32, f32)>, // (rate Hz, depth cents)
) {
    let ns = ((dur * RATE as f32).round() as usize).max(1);
    let mut phase = 0.0f64;
    let mut note = vec![0.0f32; ns];
    for i in 0..ns {
        let ts = i as f32 / RATE as f32;
        let t = i as f32 / ns as f32;
        let mut f = freq;
        if let Some((rate, cents)) = vib {
            let depth = (ts / 0.12).min(1.0) * cents;
            f *= 2f32.powf(depth * (TAU * rate * ts).sin() / 1200.0);
        }
        phase += f as f64 / RATE as f64;
        let atk = (ts / 0.0015).min(1.0);
        let sus = 1.0 - 0.25 * t;
        let rel = if t > gate {
            raised_cos(((1.0 - t) / (1.0 - gate)).clamp(0.0, 1.0))
        } else {
            1.0
        };
        note[i] = sample(table, phase) * gain * atk * sus * rel;
    }
    add_mono_at(buf, start_s, &note, 1.0, pan);
}

/// Credit chime: original two-note rising bell with a tiny click (on Start).
fn credit_wav() -> Vec<u8> {
    let table = partial_table(&[
        (1, 1.0, 0.0), (2, 0.45, 0.10), (3, 0.30, 0.05),
        (4, 0.20, 0.15), (6, 0.12, 0.0),
    ]);
    let dry = 0.30f32;
    let tail = 0.16f32;
    let mut buf = Buf::new(((dry + tail) * RATE as f32) as usize);
    for &(start, freq, gain, pan) in &[
        (0.0f32, 987.77f32, 0.55f32, -0.12f32),
        (0.085f32, 1318.51f32, 0.60f32, 0.12f32),
    ] {
        let dur = 0.22f32;
        let ns = (dur * RATE as f32) as usize;
        let mut phase = 0.0f64;
        let mut note = vec![0.0f32; ns];
        for i in 0..ns {
            let ts = i as f32 / RATE as f32;
            phase += freq as f64 / RATE as f64;
            let atk = (ts / 0.003).min(1.0);
            let dec = 0.2 + 0.8 * (-ts / 0.075).exp();
            let rel = ((dur - ts) / 0.02).clamp(0.0, 1.0);
            note[i] = sample(&table, phase) * atk * dec * rel * gain;
        }
        add_mono_at(&mut buf, start, &note, 1.0, pan);
    }
    let click = noise_band(0.006, 0.0015, 3500.0, 1.5, 0x0c0f);
    add_mono_at(&mut buf, 0.0, &click, 0.10, 0.0);
    saturate_channel(&mut buf.l, 1.2);
    saturate_channel(&mut buf.r, 1.2);
    widen(&mut buf, 400.0, 6.0, 0.28);
    add_room(&mut buf, 0.14, 0.40, 0.35, 8.0);
    one_pole_hp(&mut buf.l, 150.0);
    one_pole_hp(&mut buf.r, 150.0);
    fade_edges(&mut buf, 0.001, 0.01);
    finalize_mix(&mut buf, (dry * RATE as f32) as usize, -13.5, -4.5);
    wav_bytes_stereo(&buf.l, &buf.r)
}

/// Energizer power-up accent: reverse noise swell sweeping 300 -> 2200 Hz
/// layered over a descending reed "whoom" and soft thump, crossfading into
/// the low frightened growl.
fn energizer_wav() -> Vec<u8> {
    let reed = pulse_table_limited(0.30, 16);
    let secs = 0.26f32;
    let dry = (secs * RATE as f32) as usize;
    let tail = (0.22 * RATE as f32) as usize;
    let mut buf = Buf::new(dry + tail);
    let whoom = sweep_wave(
        secs,
        |t, _| 520.0 * (85.0f32 / 520.0).powf(t.powf(0.75)),
        &reed,
        |t, _| {
            let a = (t / 0.04).min(1.0);
            let d = (1.0 - t).powf(0.8);
            a * d
        },
    );
    add_mono_at(&mut buf, 0.0, &whoom, 0.55, 0.0);
    add_mono_at(&mut buf, 0.0, &thump(0.16, 120.0, 55.0, 0.045), 0.42, 0.0);
    // reverse noise swell
    let mut s = 0xabcdu32;
    let mut swell = vec![0.0f32; dry];
    for (i, slot) in swell.iter_mut().enumerate() {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        let n = ((s >> 9) as f32 / 4_194_304.0) * 2.0 - 1.0;
        let t = i as f32 / dry as f32;
        let env = t.powf(2.5) * (1.0 - ((t - 0.90) / 0.10).clamp(0.0, 1.0));
        *slot = n * env;
    }
    svf_bandpass_sweep(&mut swell, |t| 300.0 * (2200.0f32 / 300.0).powf(t), 2.2);
    normalize(&mut swell, 1.0);
    let d = (0.007 * RATE as f32) as usize;
    for i in 0..dry {
        let v = swell[i] * 0.42;
        buf.l[i] += v;
        if i >= d {
            buf.r[i] += swell[i - d] * 0.42;
        }
    }
    saturate_channel(&mut buf.l, 1.8);
    saturate_channel(&mut buf.r, 1.8);
    one_pole_hp(&mut buf.l, 60.0);
    one_pole_hp(&mut buf.r, 60.0);
    add_room(&mut buf, 0.15, 0.45, 0.35, 10.0);
    mono_bass(&mut buf, 150.0, false);
    fade_edges(&mut buf, 0.001, 0.015);
    finalize_mix(&mut buf, dry, -13.5, -5.0);
    wav_bytes_stereo(&buf.l, &buf.r)
}

/// Modern level-clear flourish: rising pentatonic bell run resolving to a held
/// C-major chord with a warm plate tail.
fn level_clear_wav() -> Vec<u8> {
    let bell_t = partial_table(&[
        (1, 1.0, 0.0), (2, 0.5, 0.10), (3, 0.30, 0.05),
        (4, 0.20, 0.15), (6, 0.12, 0.0),
    ]);
    let dry = 1.32f32;
    let tail = 0.45f32;
    let mut buf = Buf::new(((dry + tail) * RATE as f32) as usize);
    let notes = [392.0f32, 523.25, 587.33, 659.25, 783.99, 880.0, 1046.5, 1318.51];
    for (i, &freq) in notes.iter().enumerate() {
        let start = i as f32 * 0.072;
        let dur = 0.22f32;
        let pan = -0.35 + 0.70 * (i as f32 / (notes.len() - 1) as f32);
        let ns = (dur * RATE as f32) as usize;
        let mut phase = 0.0f64;
        let mut note = vec![0.0f32; ns];
        for k in 0..ns {
            let ts = k as f32 / RATE as f32;
            phase += freq as f64 / RATE as f64;
            let atk = (ts / 0.002).min(1.0);
            let dec = 0.2 + 0.8 * (-ts / 0.09).exp();
            let rel = ((dur - ts) / 0.025).clamp(0.0, 1.0);
            note[k] = sample(&bell_t, phase) * atk * dec * rel * 0.5;
        }
        add_mono_at(&mut buf, start, &note, 1.0, pan);
    }
    let chord_start = 0.62f32;
    let hold = 0.66f32;
    let chord = [523.25f32, 659.25, 783.99, 1046.5];
    let pans = [-0.25f32, 0.25, -0.15, 0.15];
    for (i, &freq) in chord.iter().enumerate() {
        let ns = (hold * RATE as f32) as usize;
        let mut phase = 0.0f64;
        let mut note = vec![0.0f32; ns];
        for k in 0..ns {
            let ts = k as f32 / RATE as f32;
            let t = k as f32 / ns as f32;
            let vib = 1.0 + 0.004 * (t / 0.25).min(1.0) * (TAU * 5.5 * ts).sin();
            phase += (freq * vib) as f64 / RATE as f64;
            let atk = (ts / 0.008).min(1.0);
            let dec = 1.0 - 0.4 * t;
            let rel = if t > 0.75 { raised_cos((1.0 - t) / 0.25) } else { 1.0 };
            note[k] = sample(&bell_t, phase) * atk * dec * rel * 0.34;
        }
        add_mono_at(&mut buf, chord_start, &note, 1.0, pans[i]);
    }
    saturate_channel(&mut buf.l, 1.2);
    saturate_channel(&mut buf.r, 1.2);
    add_room(&mut buf, 0.17, 0.90, 0.35, 14.0);
    one_pole_hp(&mut buf.l, 90.0);
    one_pole_hp(&mut buf.r, 90.0);
    mono_bass(&mut buf, 150.0, false);
    fade_edges(&mut buf, 0.001, 0.02);
    finalize_mix(&mut buf, (dry * RATE as f32) as usize, -14.0, -3.5);
    wav_bytes_stereo(&buf.l, &buf.r)
}

// ---------------------------------------------------------------------------
// Sound bank & mixer
// ---------------------------------------------------------------------------

pub struct SoundBank {
    pub waka_a: Vec<u8>,
    pub waka_b: Vec<u8>,
    pub siren: [Vec<u8>; 5],
    pub fright: Vec<u8>,
    pub eyes: Vec<u8>,
    pub ghost_eaten: Vec<u8>,
    pub fruit: Vec<u8>,
    pub death: Vec<u8>,
    pub extra_life: Vec<u8>,
    pub intro: Vec<u8>,
    pub credit: Vec<u8>,
    pub powerup: Vec<u8>,
    pub level_clear: Vec<u8>,
}

impl SoundBank {
    pub fn build() -> Self {
        SoundBank {
            waka_a: waka_wav(false),
            waka_b: waka_wav(true),
            siren: std::array::from_fn(|i| siren_wav(i)),
            fright: fright_wav(),
            eyes: eyes_wav(),
            ghost_eaten: ghost_eaten_wav(),
            fruit: fruit_wav(),
            death: death_wav(),
            extra_life: extra_life_wav(),
            intro: intro_wav(),
            credit: credit_wav(),
            powerup: energizer_wav(),
            level_clear: level_clear_wav(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoopKind {
    /// Ghost siren, stage 0..=4 (progressively higher/faster).
    Siren(u8),
    Fright,
    Eyes,
    None,
}

struct LoopVoice {
    player: Player,
    gain: f32,
    target: f32,
    fade_secs: f32,
}

impl LoopVoice {
    /// Advances the fade by `dt` seconds; returns true when fully done.
    fn tick(&mut self, dt: f32) -> bool {
        let step = if self.fade_secs <= 1e-4 { 1.0 } else { dt / self.fade_secs };
        if self.gain < self.target {
            self.gain = (self.gain + step).min(self.target);
        } else if self.gain > self.target {
            self.gain = (self.gain - step).max(self.target);
        }
        self.player.set_volume(self.gain.max(0.0));
        self.target <= 0.0 && self.gain <= 0.0
    }
}

fn play_in_lane(slot: &mut Option<Player>, stream: &Option<rodio::MixerDeviceSink>, bytes: &[u8]) {
    if slot.is_none() {
        *slot = stream.as_ref().map(|s| Player::connect_new(s.mixer()));
    }
    if let Some(pl) = slot {
        if let Ok(src) = Decoder::new_wav(Cursor::new(bytes.to_vec())) {
            pl.clear();
            pl.append(src);
            pl.set_volume(1.0);
            pl.play();
        }
    }
}

struct AudioInner {
    stream: Option<rodio::MixerDeviceSink>,
    waka: Option<Player>,
    ghost: Option<Player>,
    fruit: Option<Player>,
    death: Option<Player>,
    extra: Option<Player>,
    intro: Option<Player>,
    credit: Option<Player>,
    powerup: Option<Player>,
    level_clear: Option<Player>,
    loops: Vec<LoopVoice>,
    current_loop: LoopKind,
    waka_toggle: bool,
    muted: bool,
    paused: bool,
}

impl AudioInner {
    fn new_player(&self) -> Option<Player> {
        self.stream.as_ref().map(|s| Player::connect_new(s.mixer()))
    }

    fn loop_bytes<'a>(bank: &'a SoundBank, kind: LoopKind) -> Option<&'a [u8]> {
        match kind {
            LoopKind::Siren(stage) => Some(&bank.siren[(stage as usize).min(4)]),
            LoopKind::Fright => Some(&bank.fright),
            LoopKind::Eyes => Some(&bank.eyes),
            LoopKind::None => None,
        }
    }

    fn set_loop(&mut self, kind: LoopKind, bank: &SoundBank) {
        if kind == self.current_loop {
            return;
        }
        let prev = self.current_loop;
        self.current_loop = kind;
        let siren_stage_change = matches!((prev, kind), (LoopKind::Siren(a), LoopKind::Siren(b)) if a != b);
        let fade_out = if kind == LoopKind::None { 0.035 } else { 0.065 };
        for lv in self.loops.iter_mut() {
            lv.target = 0.0;
            lv.fade_secs = fade_out;
        }
        if let Some(bytes) = Self::loop_bytes(bank, kind) {
            if !self.muted && !self.paused {
                let fade_in = if prev == LoopKind::None {
                    0.035
                } else if siren_stage_change {
                    0.11
                } else {
                    0.065
                };
                if let Some(pl) = self.new_player() {
                    if let Ok(src) = Decoder::new_wav(Cursor::new(bytes.to_vec())) {
                        pl.append(src.repeat_infinite());
                        pl.set_volume(0.0);
                        pl.play();
                        self.loops.push(LoopVoice {
                            player: pl,
                            gain: 0.0,
                            target: 1.0,
                            fade_secs: fade_in,
                        });
                    }
                }
            }
        }
    }

    fn tick(&mut self, dt: f32) {
        let mut i = 0;
        while i < self.loops.len() {
            if self.loops[i].tick(dt) {
                self.loops[i].player.pause();
                self.loops.remove(i);
            } else {
                i += 1;
            }
        }
    }

    fn all_players(&self) -> Vec<&Player> {
        let mut out: Vec<&Player> = Vec::new();
        for lv in &self.loops {
            out.push(&lv.player);
        }
        for lane in [
            &self.waka, &self.ghost, &self.fruit, &self.death, &self.extra,
            &self.intro, &self.credit, &self.powerup, &self.level_clear,
        ] {
            if let Some(pl) = lane {
                out.push(pl);
            }
        }
        out
    }

    fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        for pl in self.all_players() {
            if paused {
                pl.pause();
            } else if !self.muted {
                pl.play();
            }
        }
    }

    fn set_muted(&mut self, muted: bool, bank: &SoundBank) {
        if self.muted == muted {
            return;
        }
        self.muted = muted;
        if muted {
            for pl in self.all_players() {
                pl.pause();
            }
        } else if !self.paused {
            // restart the active loop cleanly and resume one-shot lanes
            let kind = self.current_loop;
            self.current_loop = LoopKind::None;
            for lv in self.loops.drain(..) {
                lv.player.pause();
            }
            for lane in [
                &self.waka, &self.ghost, &self.fruit, &self.death, &self.extra,
                &self.intro, &self.credit, &self.powerup, &self.level_clear,
            ] {
                if let Some(pl) = lane {
                    pl.play();
                }
            }
            self.set_loop(kind, bank);
        }
    }
}

fn bank() -> &'static SoundBank {
    static BANK: OnceLock<SoundBank> = OnceLock::new();
    BANK.get_or_init(SoundBank::build)
}

/// Thread-safe audio engine stored as a Bevy resource. Every effect has its
/// own lane so simultaneous events (e.g. extra life + ghost eaten in one tick)
/// never cut each other off. Loops crossfade on changes and duck-free
/// RMS-balanced WAVs keep the constant bed quiet.
#[derive(bevy::prelude::Resource)]
pub struct AudioEngine {
    inner: Mutex<AudioInner>,
}

impl AudioEngine {
    pub fn new() -> Self {
        let mut stream = rodio::DeviceSinkBuilder::open_default_sink().ok();
        if let Some(s) = &mut stream {
            s.log_on_drop(false);
        }
        let _ = bank(); // synthesize sounds up front
        AudioEngine {
            inner: Mutex::new(AudioInner {
                stream,
                waka: None,
                ghost: None,
                fruit: None,
                death: None,
                extra: None,
                intro: None,
                credit: None,
                powerup: None,
                level_clear: None,
                loops: Vec::new(),
                current_loop: LoopKind::None,
                waka_toggle: false,
                muted: false,
                paused: false,
            }),
        }
    }

    pub fn set_loop(&self, kind: LoopKind) {
        if let Ok(mut g) = self.inner.lock() {
            g.set_loop(kind, bank());
        }
    }

    /// Advances loop crossfades; call once per frame with the frame delta.
    pub fn tick(&self, dt: f32) {
        if let Ok(mut g) = self.inner.lock() {
            g.tick(dt.min(0.1));
        }
    }

    pub fn waka(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            let g: &mut AudioInner = &mut guard;
            g.waka_toggle = !g.waka_toggle;
            let bank = bank();
            let bytes = if g.waka_toggle { &bank.waka_a } else { &bank.waka_b };
            play_in_lane(&mut g.waka, &g.stream, bytes);
        }
    }

    pub fn ghost_eaten(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            let g: &mut AudioInner = &mut guard;
            play_in_lane(&mut g.ghost, &g.stream, &bank().ghost_eaten);
        }
    }

    pub fn fruit(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            let g: &mut AudioInner = &mut guard;
            play_in_lane(&mut g.fruit, &g.stream, &bank().fruit);
        }
    }

    pub fn death(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            let g: &mut AudioInner = &mut guard;
            play_in_lane(&mut g.death, &g.stream, &bank().death);
        }
    }

    pub fn extra_life(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            let g: &mut AudioInner = &mut guard;
            play_in_lane(&mut g.extra, &g.stream, &bank().extra_life);
        }
    }

    pub fn intro(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            let g: &mut AudioInner = &mut guard;
            play_in_lane(&mut g.intro, &g.stream, &bank().intro);
        }
    }

    pub fn credit(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            let g: &mut AudioInner = &mut guard;
            play_in_lane(&mut g.credit, &g.stream, &bank().credit);
        }
    }

    /// Energizer power-up accent (crossfades into the frightened growl).
    pub fn energizer(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            let g: &mut AudioInner = &mut guard;
            play_in_lane(&mut g.powerup, &g.stream, &bank().powerup);
        }
    }

    pub fn level_clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            let g: &mut AudioInner = &mut guard;
            play_in_lane(&mut g.level_clear, &g.stream, &bank().level_clear);
        }
    }

    pub fn set_muted(&self, muted: bool) {
        if let Ok(mut g) = self.inner.lock() {
            g.set_muted(muted, bank());
        }
    }

    pub fn is_muted(&self) -> bool {
        self.inner.lock().map(|g| g.muted).unwrap_or(false)
    }

    pub fn set_paused(&self, paused: bool) {
        if let Ok(mut g) = self.inner.lock() {
            g.set_paused(paused);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse a stereo 48 kHz 16-bit WAV produced by `wav_bytes_stereo`.
    fn parse(w: &[u8]) -> (Vec<f32>, Vec<f32>) {
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..12], b"WAVE");
        let channels = u16::from_le_bytes([w[22], w[23]]);
        let rate = u32::from_le_bytes([w[24], w[25], w[26], w[27]]);
        let bits = u16::from_le_bytes([w[34], w[35]]);
        assert_eq!(channels, 2, "voices must be stereo");
        assert_eq!(rate, RATE);
        assert_eq!(bits, 16);
        let data = &w[44..];
        let l = data
            .chunks_exact(4)
            .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32767.0)
            .collect();
        let r = data
            .chunks_exact(4)
            .map(|c| i16::from_le_bytes([c[2], c[3]]) as f32 / 32767.0)
            .collect();
        (l, r)
    }

    fn mono(w: &[u8]) -> Vec<f32> {
        let (l, r) = parse(w);
        l.iter().zip(r.iter()).map(|(a, b)| (a + b) * 0.5).collect()
    }

    fn peak(w: &[u8]) -> f32 {
        let (l, r) = parse(w);
        l.iter().chain(r.iter()).fold(0.0f32, |m, &x| m.max(x.abs()))
    }

    fn rms_range(xs: &[f32]) -> f32 {
        if xs.is_empty() {
            return 0.0;
        }
        (xs.iter().map(|x| x * x).sum::<f32>() / xs.len() as f32).sqrt()
    }

    fn db(x: f32) -> f32 {
        20.0 * (x.max(1e-9)).log10()
    }

    fn correlation(w: &[u8]) -> f32 {
        let (l, r) = parse(w);
        let num: f32 = l.iter().zip(r.iter()).map(|(a, b)| a * b).sum();
        let dl: f32 = l.iter().map(|a| a * a).sum();
        let dr: f32 = r.iter().map(|b| b * b).sum();
        num / ((dl * dr).sqrt() + 1e-12)
    }

    /// Loop seam check: the seam step/curvature must not exceed the waveform's
    /// own natural maximum slope/curvature elsewhere in the loop (a real
    /// discontinuity spikes far beyond anything in the signal).
    fn seam_is_clean(ch: &[f32]) -> bool {
        let n = ch.len();
        let wrap = |i: i64| -> f32 {
            let m = ((i % n as i64) + n as i64) as usize % n;
            ch[m]
        };
        let seam_step = (-3i64..3)
            .map(|k| (wrap(n as i64 + k + 1) - wrap(n as i64 + k)).abs())
            .fold(0.0f32, f32::max);
        let seam_curv = (-3i64..2)
            .map(|k| (wrap(n as i64 + k + 2) - 2.0 * wrap(n as i64 + k + 1) + wrap(n as i64 + k)).abs())
            .fold(0.0f32, f32::max);
        let mut global_step = 0.0f32;
        let mut global_curv = 0.0f32;
        for k in -3i64..(n as i64 - 3) {
            global_step = global_step.max((wrap(k + 1) - wrap(k)).abs());
            global_curv = global_curv
                .max((wrap(k + 2) - 2.0 * wrap(k + 1) + wrap(k)).abs());
        }
        seam_step <= global_step * 1.02 + 0.002 && seam_curv <= global_curv * 1.15 + 0.002
    }

    #[test]
    fn bank_is_stereo_48k_and_balanced() {
        let b = SoundBank::build();
        let all: Vec<(&str, &Vec<u8>)> = vec![
            ("waka_a", &b.waka_a), ("waka_b", &b.waka_b),
            ("fright", &b.fright), ("eyes", &b.eyes),
            ("ghost_eaten", &b.ghost_eaten), ("fruit", &b.fruit),
            ("death", &b.death), ("extra_life", &b.extra_life),
            ("intro", &b.intro), ("credit", &b.credit),
            ("powerup", &b.powerup), ("level_clear", &b.level_clear),
            ("siren_0", &b.siren[0]), ("siren_1", &b.siren[1]),
            ("siren_2", &b.siren[2]), ("siren_3", &b.siren[3]),
            ("siren_4", &b.siren[4]),
        ];
        for (name, w) in all {
            let (l, r) = parse(w);
            assert_eq!(l.len(), r.len());
            assert!(l.len() > RATE as usize / 20, "{name} too short");
            assert!(peak(w) > 0.1, "{name} too quiet");
            assert!(peak(w) <= 1.0, "{name} clips");
            let corr = correlation(w);
            assert!(corr > -0.2 && corr <= 1.0001, "{name} stereo odd");
        }
        // Waka asymmetric endpoints (behavioral targets)
        assert!((waka_pitch(false, 0.0) - 492.0).abs() < 0.5);
        assert!((waka_pitch(false, 1.0) - 211.0).abs() < 0.5);
        assert!((waka_pitch(true, 0.0) - 164.0).abs() < 0.5);
        assert!((waka_pitch(true, 1.0) - 445.0).abs() < 0.5);
        // Loudness balance: loops stay well below the waka munch; effects
        // punch above it; death opens loud and fades.
        let waka_rms = db(rms_range(&mono(&b.waka_a)));
        assert!((waka_rms - (-16.5)).abs() < 1.5, "waka rms {waka_rms}");
        for (name, w) in [("siren", &b.siren[0]), ("fright", &b.fright), ("eyes", &b.eyes)] {
            let r = db(rms_range(&mono(w)));
            assert!(r < waka_rms - 2.0, "{name} must sit under waka: {r} vs {waka_rms}");
        }
        for (name, w) in [("ghost_eaten", &b.ghost_eaten), ("fruit", &b.fruit), ("extra_life", &b.extra_life)] {
            let xs = mono(w);
            let active = match name {
                "ghost_eaten" => (0.528 * RATE as f32) as usize,
                "fruit" => (0.44 * RATE as f32) as usize,
                _ => (1.98 * RATE as f32) as usize,
            };
            let r = db(rms_range(&xs[..active.min(xs.len())]));
            assert!(r > waka_rms + 2.0, "{name} should stand above waka: {r} vs {waka_rms}");
        }
    }

    #[test]
    fn waka_is_asymmetric_and_click_free() {
        let b = SoundBank::build();
        // 84 ms dry + tiny tail
        assert!((b.waka_a.len() / 4) > 48000 / 16);
        let xs = mono(&b.waka_a);
        let cut = (0.008 * RATE as f32) as usize;
        // Falling "wa" begins higher than it ends
        let est = |seg: &[f32]| -> f32 {
            let zc = seg.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
            zc as f32 / 2.0 / (seg.len() as f32 / RATE as f32)
        };
        assert!(est(&xs[..cut]) > est(&xs[xs.len() - cut..]));
        for w in [&b.waka_a, &b.waka_b] {
            let (l, r) = parse(w);
            assert!(l[0].abs() < 0.01 && l[l.len() - 1].abs() < 0.01);
            assert!(r[0].abs() < 0.01 && r[r.len() - 1].abs() < 0.01);
            assert!(correlation(w) > 0.90, "waka stays centered");
        }
    }

    #[test]
    fn loops_are_seamless_and_siren_stages_match_targets() {
        let b = SoundBank::build();
        for i in 1..5 {
            assert!(SIREN_STAGES[i].0 > SIREN_STAGES[i - 1].0);
            assert!(SIREN_STAGES[i].1 > SIREN_STAGES[i - 1].1);
            assert!(SIREN_STAGES[i].2 < SIREN_STAGES[i - 1].2);
            assert_ne!(b.siren[i], b.siren[i - 1]);
        }
        for w in [&b.siren[0], &b.siren[2], &b.siren[4], &b.fright, &b.eyes] {
            let (l, r) = parse(w);
            assert!(seam_is_clean(&l), "left seam not clean");
            assert!(seam_is_clean(&r), "right seam not clean");
        }
        // Siren loops contain exactly two identical modulation periods.
        for stage in 0..5 {
            let (l, _) = parse(&b.siren[stage]);
            let half = l.len() / 2;
            let max_diff = (0..half)
                .map(|i| (l[i] - l[i + half]).abs())
                .fold(0.0f32, f32::max);
            assert!(max_diff < 0.01, "siren stage {stage} periods differ: {max_diff}");
        }
        // Siren loop length is 2 periods per stage (±1 ms)
        for (stage, &(_, _, period)) in SIREN_STAGES.iter().enumerate() {
            let dur = mono(&b.siren[stage]).len() as f32 / RATE as f32;
            assert!((dur - 2.0 * period).abs() < 0.01, "stage {stage} dur {dur}");
        }
        // Fright loop = 8 legs x 132 ms; eyes = 3 legs x 264 ms
        assert!(((mono(&b.fright).len() as f32 / RATE as f32) - 1.056).abs() < 0.01);
        assert!(((mono(&b.eyes).len() as f32 / RATE as f32) - 0.792).abs() < 0.01);
    }

    #[test]
    fn one_shots_have_expected_gestures() {
        let b = SoundBank::build();

        // Ghost eaten: 0.528 s dry accelerating 105 -> 720 Hz
        assert!((ghost_pitch(0.0) - 105.0).abs() < 0.5);
        assert!((ghost_pitch(1.0) - 720.0).abs() < 0.5);
        let g = mono(&b.ghost_eaten);
        let g_dry = (0.528 * RATE as f32) as usize;
        let g_atk = (0.010 * RATE as f32) as usize;
        let g_late = &g[(0.40 * RATE as f32) as usize..(0.50 * RATE as f32) as usize];
        assert!(
            peak(&b.ghost_eaten) > 0.3,
            "ghost eaten peak too low"
        );
        assert!(
            rms_range(&g[..g_atk]) > 0.3 * rms_range(g_late),
            "ghost eaten must have immediate onset"
        );
        // tail exists but total length bounded
        assert!((g.len() as f32 / RATE as f32) > g_dry as f32 / RATE as f32);

        // Fruit swallow: 0.44 s dry, zero-click onset, dive then rise
        assert!((fruit_desc_pitch(0.0) - 560.0).abs() < 0.5);
        assert!((fruit_desc_pitch(1.0) - 70.0).abs() < 0.5);
        assert!((fruit_rise_pitch(0.0) - 75.0).abs() < 0.5);
        assert!((fruit_rise_pitch(1.0) - 520.0).abs() < 0.5);
        let (fl, fr) = parse(&b.fruit);
        assert!(fl[0].abs() < 0.01 && fr[0].abs() < 0.01, "fruit must start at zero");
        // no sample-level discontinuity at onset: the first millisecond ramps
        // cleanly from zero (later steps are natural band-limited pulse slopes)
        let first_ms = (0.001 * RATE as f32) as usize;
        let max_step = fl[..first_ms]
            .windows(2)
            .chain(fr[..first_ms].windows(2))
            .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(max_step < 0.06, "fruit onset click: step {max_step}");

        // Death: >= 3.0 s, loud opening, quiet tail by 3.25 s
        let d = mono(&b.death);
        let dur = d.len() as f32 / RATE as f32;
        assert!(dur >= 3.0 && dur <= 3.30, "death duration {dur}");
        let first_half = rms_range(&d[..(0.5 * RATE as f32) as usize]);
        let last_half = rms_range(&d[d.len() - (0.5 * RATE as f32) as usize..]);
        assert!(
            db(first_half) > db(last_half) + 6.0,
            "death must decay: {} vs {}",
            db(first_half),
            db(last_half)
        );
        let end = rms_range(&d[d.len() - (0.03 * RATE as f32) as usize..]);
        assert!(db(end) < -50.0, "death tail must be silent: {}", db(end));

        // Extra life: 10 dings spaced 0.195 s
        let e = mono(&b.extra_life);
        let win = (0.006 * RATE as f32) as usize;
        let env: Vec<f32> = e
            .windows(win)
            .step_by(win / 2)
            .map(|w| rms_range(w))
            .collect();
        let thr = env.iter().fold(0.0f32, |m, &v| m.max(v)).max(1e-6) * 0.12;
        let mut onsets = 0usize;
        let mut quiet_run = 0usize;
        for &v in &env {
            if v < thr * 0.45 {
                quiet_run += 1;
            } else {
                if onsets == 0 || quiet_run >= 1 {
                    onsets += 1;
                }
                quiet_run = 0;
            }
        }
        assert!(onsets == 10, "expected 10 dings, detected {onsets}");
        assert!((e.len() as f32 / RATE as f32) > 2.0);

        // Intro: ~1.92 s swing fanfare
        let intro_dur = mono(&b.intro).len() as f32 / RATE as f32;
        assert!((1.80..=2.0).contains(&intro_dur), "intro duration {intro_dur}");
    }

    /// Developer tool: `DUMP_DIR=/path cargo test --release dump_wavs -- --ignored`
    #[test]
    #[ignore]
    fn dump_wavs() {
        let dir = std::env::var("DUMP_DIR").expect("set DUMP_DIR");
        let b = SoundBank::build();
        let all: Vec<(String, &Vec<u8>)> = vec![
            ("waka_a".into(), &b.waka_a), ("waka_b".into(), &b.waka_b),
            ("fright".into(), &b.fright), ("eyes".into(), &b.eyes),
            ("ghost_eaten".into(), &b.ghost_eaten), ("fruit".into(), &b.fruit),
            ("death".into(), &b.death), ("extra_life".into(), &b.extra_life),
            ("intro".into(), &b.intro), ("credit".into(), &b.credit),
            ("powerup".into(), &b.powerup), ("level_clear".into(), &b.level_clear),
            ("siren_0".into(), &b.siren[0]), ("siren_1".into(), &b.siren[1]),
            ("siren_2".into(), &b.siren[2]), ("siren_3".into(), &b.siren[3]),
            ("siren_4".into(), &b.siren[4]),
        ];
        for (name, bytes) in all {
            std::fs::write(format!("{dir}/{name}.wav"), bytes).unwrap();
        }
    }
}
