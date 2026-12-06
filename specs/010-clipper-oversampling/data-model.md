# Data Model: Suréchantillonnage à phase linéaire du clipper de sortie (`010-clipper-oversampling`)

**Date :** 2026-12-05  
**Branche :** `feat/010-clipper-oversampling`  
**Spécification :** [spec.md](./spec.md)

## 1. Énumération `Oversampling`

Représente le facteur discret de suréchantillonnage de l'étage clipper, partagé entre le moteur DSP pur (`StereoPunchDsp` / `DspConfig`), le paramètre DAW (`OmorePunchParams`) et l'UI `egui`.

| Variante Rust | `#[id]` (JSON / état DAW) | `#[name]` (DAW) | Libellé UI (ASCII) | Facteur | Latence (`latency_samples()`) |
|---|---|---|---|---:|---:|
| `Oversampling::Off` *(défaut)* | `"1x"` | `"1x (Off)"` | `[1x]` | `1` | `0` |
| `Oversampling::X2` | `"2x"` | `"2x"` | `[2x]` | `2` | `31` (`2 * 16 - 1`) |
| `Oversampling::X4` | `"4x"` | `"4x"` | `[4x]` | `4` | `39` (`2 * 16 + 8 - 1`) |

**Constantes associées :**
- `OS_STAGE1_HALF_TAPS: usize = 16` (`EVEN_N = 32`, `N1 = 63` taps, `OS_STAGE1_COEFFS: [f64; 16]`)
- `OS_STAGE2_HALF_TAPS: usize = 8` (`EVEN_N = 16`, `N2 = 31` taps, `OS_STAGE2_COEFFS: [f64; 8]`)
- `OS_LATENCY_2X: u32 = 31`
- `OS_LATENCY_4X: u32 = 39`
- `OS_PREWARM_2X: usize = 62` (`2 * OS_LATENCY_2X`, support causal exact de l'étage `2x`)
- `OS_PREWARM_4X: usize = 78` (`2 * OS_LATENCY_4X`, support causal exact de la cascade `4x`)
- `DRY_DELAY_CAPACITY: usize = 64` (puissance de 2 strictement supérieure à `OS_LATENCY_4X`)
- `PRE_CLIP_HISTORY_CAPACITY: usize = 128` (puissance de 2 strictement supérieure à `OS_PREWARM_4X`)

## 2. Structures DSP internes (bloc `StereoPunchDsp`, zéro allocation)

### 2.1 `HalfBand2xChannel<const M: usize, const EVEN_N: usize>`

Canal mono d'un étage demi-bande FIR polyphase 2x (interpolation + décimation) à tampons circulaires fixes en puissance de 2 (`EVEN_N == 2 * M`).

| Champ | Type | Rôle | Invariant |
|---|---|---|---|
| `up_buf` | `[f64; EVEN_N]` | Historique d'entrée de l'upsampler | Tous finis, flushés sous `DENORMAL_FLUSH_THRESHOLD_F64` (`1e-20`) |
| `up_pos` | `usize` | Index courant dans `up_buf` | `up_pos < EVEN_N` (`& (EVEN_N - 1)`) |
| `dn_even_buf` | `[f64; EVEN_N]` | Historique de phase paire du décimateur | Tous finis, flushés sous `1e-20` |
| `dn_even_pos` | `usize` | Index courant dans `dn_even_buf` | `dn_even_pos < EVEN_N` |
| `dn_odd_buf` | `[f64; M]` | Ligne à retard pure (`M` pas) de la phase impaire du décimateur | Tous finis, flushés sous `1e-20` |
| `dn_odd_pos` | `usize` | Index courant dans `dn_odd_buf` | `dn_odd_pos < M` (`& (M - 1)`) |

**Opérations :**
- `reset(&mut self)` : remet les 3 tableaux à `0.0` et les 3 index à `0`.
- `upsample(&mut self, x: f64, coeffs: &[f64; M]) -> (f64, f64)` : sanitise `x` (non fini ou `|x| > f32::MAX as f64` → `0.0`, flush `<= 1e-20`), calcule `(y_even, y_odd)`.
- `downsample(&mut self, y_even: f64, y_odd: f64, coeffs: &[f64; M]) -> f64` : sanitise `(y_even, y_odd)`, calcule `acc + 0.5 * delayed_odd`, retourne un `f64` fini flushé.

### 2.2 `StereoClipperOversampler`

Encapsule les deux étages stéréo (`2x` et `4x`) et le registre d'alignement 1 échantillon à cadence `2x`.

| Champ | Type | Rôle |
|---|---|---|
| `stage1_l`, `stage1_r` | `HalfBand2xChannel<16, 32>` | Étage externe `1x <-> 2x` (actif en `2x` et `4x`) |
| `stage2_l`, `stage2_r` | `HalfBand2xChannel<8, 16>` | Étage interne `2x <-> 4x` (actif uniquement en `4x`) |
| `align_prev_l`, `align_prev_r` | `f64` | Retard de 1 échantillon à cadence `2x` en mode `4x` (rend `L_4x = 39` entier exact) |

**Opération :**
- `reset(&mut self)` : réinitialise `stage1_l/r`, `stage2_l/r` et `align_prev_l/r = 0.0`.

### 2.3 `StereoDelayLine<const N: usize>` (`N = 64` pour `dry_delay`, `N = 128` pour `pre_clip_history`)

Ligne à retard entière stéréo et tampon circulaire d'historique sans allocation alignant `(dry_l, dry_r)` sur la latence du suréchantillonneur (`N = 64`) et conservant l'historique pré-clipper (`N = 128`) pour préchauffer le FIR à chaud lors d'un changement de facteur en lecture.

| Champ | Type | Rôle | Invariant |
|---|---|---|---|
| `buf_l`, `buf_r` | `[f32; N]` | Tampons circulaires stéréo | Échantillons finis et dénormaux flushés (`sanitize_sample()` pour `dry_delay`, `flush_denormal()` pour `pre_clip_history`) |
| `write_pos` | `usize` | Position d'écriture courante | `write_pos < N` (`& (N - 1)`) |

**Opérations :**
- `reset(&mut self)` : remet `buf_l`, `buf_r` à `0.0` et `write_pos = 0`.
- `push(&mut self, in_l: f32, in_r: f32)` : enregistre `(in_l, in_r)` à `write_pos` et avance `write_pos = (write_pos + 1) & (N - 1)`.
- `read_back(&self, age: usize) -> (f32, f32)` : lit l'échantillon enregistré `age` échantillons plus tôt (`age == 1` = le plus récent).
- `process(&mut self, in_l: f32, in_r: f32, delay_samples: usize) -> (f32, f32)` : écrit toujours `(in_l, in_r)` à `write_pos` (y compris lorsque `delay_samples == 0`, pour éviter tout trou de silence lors d'un passage `1x -> 2x/4x`), lit à `(write_pos + N - delay_samples) & (N - 1)` (bit-exact à `(in_l, in_r)` quand `delay_samples == 0`) et incrémente `write_pos = (write_pos + 1) & (N - 1)`.

## 3. Extensions de `DspConfig`, `StereoPunchDsp`, `OmorePunchParams` et `OmorePunch`

| Struct | Nouveau champ | Type | Valeur par défaut |
|---|---|---|---|
| `DspConfig` | `pub oversampling` | `Oversampling` | `Oversampling::Off` |
| `StereoPunchDsp` | `active_oversampling` | `Oversampling` | `Oversampling::Off` |
| `StereoPunchDsp` | `clipper_os` | `StereoClipperOversampler` | Zéros |
| `StereoPunchDsp` | `dry_delay` | `StereoDelayLine<64>` | Zéros |
| `StereoPunchDsp` | `pre_clip_history` | `StereoDelayLine<128>` | Zéros |
| `StereoPunchDsp` | `pre_clip_filled` | `usize` | `0` |
| `StereoPunchDsp` | `os_needs_prewarm` | `bool` | `false` |
| `StereoPunchDsp` | `bypass_unbypass_prime_remaining` | `usize` | `0` |
| `OmorePunchParams` | `#[id = "oversampling"] pub oversampling` | `EnumParam<Oversampling>` | `Oversampling::Off` (`"1x"`) |
| `OmorePunch` | `reported_latency` | `u32` | `0` |

## 4. Machine d'états et transitions

| Événement | Action sur `clipper_os` | Action sur `dry_delay` / `pre_clip_history` | Action sur `bypass_unbypass_prime_remaining` | Action sur latence hôte |
|---|---|---|---|---|
| `StereoPunchDsp::reset()` / `Plugin::initialize()` / `Plugin::reset()` | `reset()` | `dry_delay.reset()` et `pre_clip_history.reset()` (`filled = 0`, `prewarm = false`) | `0` (ou `L` si `sync_bypass_state(true)`) | `context.set_latency_samples(L)` dans `initialize()` |
| `set_sample_rate()` (changement réel `> 1e-3 Hz`) | `reset()` | `dry_delay.reset()` et `pre_clip_history.reset()` (`filled = 0`, `prewarm = false`) | `L` si `bypass_settled \|\| prime > 0 \|\| bypass_wet <= 0.0`, sinon `0` | Inchangée (latence en échantillons fixe par facteur) |
| Changement de `cfg.oversampling` (`1x <-> 2x <-> 4x`) | `reset()`, puis préchauffage instantané (`62` / `78` spl) si actif (`!silent && filled > 0`) | **Conservés actifs** (zéro trou de silence en bypass et en lecture active) | Si `bypass_settled \|\| prime > 0 \|\| bypass_wet <= 0.0` : `L_new` (`prewarm = false`), sinon `0` | `context.set_latency_samples(L_new)` dans `process()` |
| Entrée en bypass global établi (`cfg.bypass && bypass_wet <= 0.0 && !bypass_settled`) | `reset()` (une seule fois) | `dry_delay` **conservé actif** ; `pre_clip_history.reset()` (`filled = 0`, `prewarm = false`) | Armé à `L` (`0` en `1x`, `31` en `2x`, `39` en `4x`) | Inchangée (`L`) |
| Sortie de bypass global (`cfg.bypass == false`) avec `prime_remaining > 0` | Tourne et se remplit pendant `L` échantillons | `dry_delay` fournit `delayed_dry` ; `pre_clip_history` enregistre le flux post-EQ | Décrémenté jusqu'à `0`, puis `bypass_wet` rampe `0 -> 1` sur `10 ms` | Inchangée (`L`) |
| Changement de `ClipperMode` (`SoftClip <-> HardClip <-> Bypass`) | Reste actif et préchauffé (en `2x`/`4x`) | Inchangés | Inchangé | Inchangée (`L`) |
