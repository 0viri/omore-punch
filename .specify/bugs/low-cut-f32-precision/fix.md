# Bug Fix: Passage en double précision `f64` des biquads EQ (D3)

- **Slug**: low-cut-f32-precision
- **Fixed**: 2026-11-29
- **Assessment**: ./assessment.md
- **Status**: applied

## Summary

Dans `src/lib.rs`, les coefficients (`BiquadCoeffs`), les registres d'état DF2T (`StereoBiquad`) et les fonctions de calcul RBJ (`normalize_biquad_coeffs`, `calc_low_cut_coeffs`, `calc_mid_cut_coeffs`, `calc_high_shelf_coeffs`) ont été passés en double précision interne `f64` tout en conservant l'interface audio `f32` de `StereoBiquad::process_sample()`. Ce passage élimine à la fois le bruit d'arrondi grave du `Low Cut` (et du `500Hz Cut`) et la dérive de fréquence de coupure à `96`/`192 kHz`, tout en préservant le flush conjoint anti-cycle limite (`flush_state_pair`), en appliquant un flush uniforme de sortie `<= 1.0e-20` via `flush_denormal(raw_y as f32)` et en réinitialisant immédiatement l'état en cas de dépassement `> f32::MAX as f64`.

## Changes

| File | Change | Notes |
|------|--------|-------|
| `src/lib.rs` | modified | Ajout de `DENORMAL_FLUSH_THRESHOLD_F64 = 1.0e-20` (ligne 19) ; passage de `BiquadCoeffs` (`b0..a2`) et `StereoBiquad` (`z1_l..z2_r`), `flush_state_pair()` (incluant garde `> f32::MAX as f64`), `process_channel()` et `process_neutral_channel()` en `f64` avec flush uniforme de sortie via `flush_denormal(raw_y as f32)` et remise à zéro de `(z1, z2)` si `|raw_y| > f32::MAX as f64` ; passage en `f64` de `normalize_biquad_coeffs()`, `calc_low_cut_coeffs()`, `calc_mid_cut_coeffs()` et `calc_high_shelf_coeffs()` |
| `src/lib.rs` | added & updated tests | Ajout de `tests::test_eq_f64_precision_snr_and_cutoff_at_high_sample_rates` (SNR stéréo L et R `>= 120 dB`), mise à jour de `tests::test_sample_rate_change_updates_all_coeffs_and_guards_non_finite` (vérifie `b0..a2` en `f64`) et `tests::test_uniform_denormal_flush_across_all_dsp_states` (états `f64`, flush uniforme `1e-40` et `±5e-25 -> 0.0_f32`, et récupération après état corrompu `1e39_f64`) |
| `CHANGELOG.md` | modified | Ajout de l'entrée `Corrigé` sous `## [Unreleased]` pour `low-cut-f32-precision` |

## Diff Highlights

```rust
    #[inline(always)]
    fn process_channel(x: f32, coeffs: &BiquadCoeffs, z1: &mut f64, z2: &mut f64) -> f32 {
        const MAX_OUT: f64 = f32::MAX as f64;
        let clean_x = if x.is_finite() { x as f64 } else { 0.0 };
        let raw_y = coeffs.b0 * clean_x + *z1;
        if !raw_y.is_finite() || raw_y.abs() > MAX_OUT {
            *z1 = 0.0;
            *z2 = 0.0;
            return 0.0;
        }
        let next_z1 = coeffs.b1 * clean_x - coeffs.a1 * raw_y + *z2;
        let next_z2 = coeffs.b2 * clean_x - coeffs.a2 * raw_y;
        let (clean_z1, clean_z2) = Self::flush_state_pair(next_z1, next_z2);
        *z1 = clean_z1;
        *z2 = clean_z2;
        flush_denormal(raw_y as f32)
    }
```

```rust
    /// 2nd-order Butterworth high-pass filter (12 dB/oct, Q = 1/sqrt(2)), bypassed <= 20.5 Hz.
    #[inline(always)]
    fn calc_low_cut_coeffs(sample_rate: f32, low_cut_hz: f32) -> BiquadCoeffs {
        if low_cut_hz <= 20.5 {
            return BiquadCoeffs::default();
        }
        let sr = sample_rate as f64;
        let fc = (low_cut_hz as f64).min(0.45 * sr);
        let w0 = 2.0 * std::f64::consts::PI * fc / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let q = std::f64::consts::FRAC_1_SQRT_2;
        let alpha = sin_w0 / (2.0 * q);
        let one_plus_cos = 1.0 + cos_w0;
        Self::normalize_biquad_coeffs(
            0.5 * one_plus_cos,
            -one_plus_cos,
            0.5 * one_plus_cos,
            1.0 + alpha,
            -2.0 * cos_w0,
            1.0 - alpha,
        )
    }
```

## Tests Added or Updated

- `src/lib.rs::tests::test_eq_f64_precision_snr_and_cutoff_at_high_sample_rates` — ajouté :
  - Mesure le SNR stéréo (canaux L et R, entrées `s` et `-s`) par projection `cos`/`sin` exacte en `f64` sur 100 périodes cohérentes d'un sinus `1 kHz` à `−20 dBFS` après `0,5 s` de stabilisation, à `48`, `96` et `192 kHz` pour `Low Cut 21 Hz`, `Low Cut 40 Hz`, `500Hz Cut -12 dB` et `High Shelf +12 dB`, et exige `SNR >= 120.0 dB` sur chaque canal.
  - Vérifie l'exactitude de la fréquence de coupure `−3 dB` (`|H(fc * 0.995)|^2 < 0.5 < |H(fc * 1.005)|^2` et `|20 log10 |H(fc)| + 3.0103| < 0.05 dB`) pour `21`, `40`, `80` et `160 Hz` de `44,1` à `192 kHz`.
  - Vérifie bout en bout dans le domaine temporel à `192 kHz` avec `Low Cut = 40 Hz` : `−3,01 ± 0,15 dB` à `40 Hz` et `−12,30 ± 0,15 dB` à `20 Hz` (contre `−10,8 dB` en `f32`).
- `src/lib.rs::tests::test_sample_rate_change_updates_all_coeffs_and_guards_non_finite` — mis à jour : vérifie `.is_finite()` sur les 5 coefficients `f64` (`b0, b1, b2, a1, a2`) des 3 bandes d'EQ.
- `src/lib.rs::tests::test_uniform_denormal_flush_across_all_dsp_states` — mis à jour : adapte les assertions d'états `z1`/`z2` en `f64`, vérifie le flush uniforme de sortie pour `1e-40` et `±5e-25` (`0.0_f32`), et vérifie qu'un état `f64` corrompu à `±1e39` (> `f32::MAX`) est réinitialisé immédiatement à `0.0` avec reprise normale dès l'échantillon suivant.

## Local Verification

- Commands run:
  - `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs` → `ASCII_CHECK=OK` (0 caractère non-ASCII)
  - `cargo test --workspace -- test_eq_f64_precision_snr_and_cutoff_at_high_sample_rates` → `1 passed, 0 failed`
  - `cargo test --workspace` (debug, `assert_process_allocs` actif) → `53 passed` (`omore-punch`) + `2 passed` (`xtask`), `0 failed`
  - `cargo test --workspace --release` → `52 passed` (`omore-punch`) + `2 passed` (`xtask`), `0 failed`
  - `cargo clippy --workspace --lib --bins -- -D warnings` → `0 warnings`, exit `0`
- Manual checks:
  - Relecture temps réel (`GEMINI.md` 3.1 à 3.5) du diff de `StereoBiquad` et des fonctions `calc_*_coeffs` : zéro allocation, zéro verrou, zéro appel trigonométrique en régime établi, flush uniforme `<= 1.0e-20` sur les états `f64` (`flush_state_pair`) et la sortie `f32` (`flush_denormal`), plus réinitialisation d'état en cas de dépassement `> f32::MAX as f64`.

## Deviations from Assessment

- **Flush uniforme de sortie via `flush_denormal(raw_y as f32)` et garde de dépassement `f32::MAX` (retours de revue) :** au lieu d'un helper `to_clean_f32()` ne filtrant que sous `f32::MIN_POSITIVE`, la sortie passe directement par `flush_denormal(raw_y as f32)` (flush uniforme sous `1.0e-20`, règle 3.4 de `GEMINI.md`), et tout dépassement `|raw_y| > f32::MAX as f64` ou `|z| > f32::MAX as f64` remet immédiatement `(z1, z2)` à `(0.0, 0.0)` pour éviter que le filtre reste muet sur un état `f64` gonflé.
- `DENORMAL_FLUSH_THRESHOLD_F64` est défini directement comme littéral exact `1.0e-20_f64`, et `test_sample_rate_change_updates_all_coeffs_and_guards_non_finite` vérifie la finitude des 5 coefficients (`b0..a2`).

## Follow-ups

- Exécuter `/speckit-bug-test slug=low-cut-f32-precision` pour la validation complète (tests debug/release + `clippy` + bundling release VST3/CLAP + rédaction de `./test.md`).
