# Bug Fix: Lissage des bascules `Auto Makeup` et `Clipper Mode` (D2)

- **Slug**: unsmoothed-makeup-clipper-switch
- **Fixed**: 2026-11-29
- **Assessment**: ./assessment.md
- **Status**: applied

## Summary

Dans `src/lib.rs`, les bascules instantanées d'`Auto Makeup` et de `Clipper Mode` dans `StereoPunchDsp::process_sample()` ont été remplacées par deux transitions basées sur `smoothstep01(t) = t^2 (3 - 2t)` (lisses `C1` aux bornes `0.0`/`1.0`, continues `C0` en amplitude sur inversion mi-rampe ou bascule 3 modes) et des pas précalculés sur changement de `sample_rate` : (1) une rampe d'activation de `15 ms` (`AUTO_MAKEUP_RAMP_MS`) sur `auto_makeup_phase`, et (2) un fondu enchaîné par simplexe 3 modes de `10 ms` (`CLIPPER_XFADE_MS`) sur `clipper_phases: [f32; 3]` (coût nul et bit-exact en régime établi, respect strict du plafond en `SoftClip <-> HardClip`, rampe douce de l'entrée non écrêtée vers le plafond sur `Bypass -> SoftClip/HardClip`, et témoin `clipped` reflétant l'activité réelle d'au moins une courbe d'écrêtage pendant le fondu).

## Changes

| File | Change | Notes |
|------|--------|-------|
| `src/lib.rs` | modified | Constantes `AUTO_MAKEUP_RAMP_MS = 15.0` et `CLIPPER_XFADE_MS = 10.0` (lignes 32-33) ; helper `smoothstep01()` (ligne 70) ; `ClipperMode::index()` (ligne 109) ; champs `auto_makeup_phase`, `auto_makeup_ramp_step`, `auto_makeup_primed`, `clipper_phases`, `clipper_xfade_step`, `clipper_primed` dans `StereoPunchDsp` ; `update_switch_ramp_coeffs()` (ligne 503) appelée dans `Default::default()` et `apply_sample_rate_change()` ; remise à zéro dans `reset_transient_processing_state()` ; `process_auto_makeup_db()` (ligne 963), `apply_clipper_mode()` (ligne 993) et `process_clipper()` (ligne 1012) reliés dans `process_sample()` |
| `src/lib.rs` | added & updated tests | Ajout de `tests::test_auto_makeup_and_clipper_mode_switch_no_clicks` (ligne 4534), extension de `tests::test_sample_rate_change_updates_all_coeffs_and_guards_non_finite` (ligne 9770), et isolation des bascules `Bypass <-> HardClip` dans `tests::test_cached_input_and_ceiling_gains_tracking_and_safety` (ligne 10834) |
| `CHANGELOG.md` | modified | Ajout de l'entrée `Corrigé` sous `## [Unreleased]` pour `unsmoothed-makeup-clipper-switch` |

## Diff Highlights

```rust
    /// Computes auto-makeup gain in dB with an activation ramp (AUTO_MAKEUP_RAMP_MS,
    /// C1-smooth at endpoints, C0-continuous on mid-ramp reversal) so toggling Auto Makeup
    /// ON/OFF never produces an audible gain step.
    #[inline(always)]
    fn process_auto_makeup_db(&mut self, cfg: &DspConfig) -> f32 {
        let target = if cfg.auto_makeup && cfg.ratio.is_finite() && cfg.ratio > 1.01 {
            1.0_f32
        } else {
            0.0_f32
        };
        if !self.auto_makeup_phase.is_finite() || !self.auto_makeup_primed {
            self.auto_makeup_phase = target;
            self.auto_makeup_primed = true;
        } else if self.auto_makeup_phase < target {
            self.auto_makeup_phase = (self.auto_makeup_phase + self.auto_makeup_ramp_step).min(1.0);
        } else if self.auto_makeup_phase > target {
            self.auto_makeup_phase = (self.auto_makeup_phase - self.auto_makeup_ramp_step).max(0.0);
        }
        ...
        if self.auto_makeup_phase >= 1.0 {
            full_auto_db
        } else {
            full_auto_db * smoothstep01(self.auto_makeup_phase)
        }
    }
```

```rust
    /// Processes the output clipper with a 3-mode simplex crossfade (CLIPPER_XFADE_MS,
    /// C1-smooth at endpoints and C0-continuous on mid-ramp reversals or 3-mode switches).
    /// Zero extra overhead and bit-exact when settled; SoftClip <-> HardClip stays strictly
    /// bounded by ceiling_lin; Bypass -> SoftClip/HardClip ramps smoothly from unclipped
    /// input down to ceiling_lin over CLIPPER_XFADE_MS to avoid a step click.
    #[inline(always)]
    fn process_clipper(
        &mut self,
        eq_l: f32,
        eq_r: f32,
        mode: ClipperMode,
        ceiling_lin: f32,
    ) -> (f32, f32, bool) {
        let target_idx = mode.index();
        let over = eq_l.abs() > ceiling_lin || eq_r.abs() > ceiling_lin;
        let settled_clipped = mode != ClipperMode::Bypass && over;
        ...
        if self.clipper_phases[target_idx] >= 1.0 {
            let (out_l, out_r) = Self::apply_clipper_mode(mode, eq_l, eq_r, ceiling_lin);
            return (out_l, out_r, settled_clipped);
        }
        ...
        if w2 <= 0.0 {
            // Prevent 1-ULP f32 rounding overshoot above ceiling_lin when blending SoftClip and HardClip.
            out_l = out_l.clamp(-ceiling_lin, ceiling_lin);
            out_r = out_r.clamp(-ceiling_lin, ceiling_lin);
        }

        // Report clipping whenever any active clipping curve (SoftClip or HardClip) has non-zero weight
        // and the input exceeds ceiling_lin, matching actual clipping activity during crossfades.
        let active_clipped = (w0 > 0.0 || w1 > 0.0) && over;
        (out_l, out_r, active_clipped)
    }
```

## Tests Added or Updated

- `src/lib.rs::tests::test_auto_makeup_and_clipper_mode_switch_no_clicks` — ajouté : vérifie sur 4 fréquences d'échantillonnage (`44.1`, `48`, `96`, `192 kHz`) :
  - `Auto Makeup` `OFF -> ON` et `ON -> OFF` sur 8 phases aux réglages `−20 dB / 4:1` (+5,25 dB) et `−40 dB / 20:1` (±13,3 dB) + inversion mi-rampe (`7 ms`) : saut max `<= 1.5x` la pente de référence, convergence exacte à `0.0` / `1.0`, et gain statique exact `< 1e-5`.
  - `Clipper Mode` sur les 6 transitions orientées (`Soft <-> Hard <-> Bypass`) à `+6 dB` au-dessus du plafond sur **12 phases** (pas de 30° couvrant à la fois `sin(30°) = 0.5 = ceiling` où l'écart `Soft/Hard` est maximal et `sin(90°) = 1.0 = crête`), respect strict du plafond en `Soft <-> Hard`, convergence exacte sur le vecteur unité et sortie bit-exacte après stabilisation, plus inversion mi-rampe (`Soft -> Bypass -> Soft`) et enchaînement rapide 3 modes (`Soft -> Bypass -> Hard` à `4 ms`).
- `src/lib.rs::tests::test_sample_rate_change_updates_all_coeffs_and_guards_non_finite` — mis à jour : vérifie également la parité bit-exacte et la finitude de `auto_makeup_ramp_step` et `clipper_xfade_step`.
- `src/lib.rs::tests::test_cached_input_and_ceiling_gains_tracking_and_safety` — mis à jour : appelle `dsp.reset()` / utilise des instances séparées pour les transitions `Bypass <-> HardClip` dédiées au test du cache de `input_gain` et `ceiling_lin`.

## Local Verification

- Commands run:
  - `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs` → `ASCII_CHECK=OK` (0 caractère non-ASCII)
  - `cargo test --workspace -- test_auto_makeup_and_clipper_mode_switch_no_clicks` → `1 passed, 0 failed` (12 phases × 4 fréquences)
  - `cargo test --workspace` (debug, `assert_process_allocs` actif) → `52 passed` (`omore-punch`) + `2 passed` (`xtask`), `0 failed`
  - `cargo test --workspace --release` → `51 passed` (`omore-punch`) + `2 passed` (`xtask`), `0 failed`
  - `cargo clippy --workspace --lib --bins -- -D warnings` → `0 warnings`, exit `0`
- Manual checks:
  - Relecture temps réel (`GEMINI.md` 3.1 à 3.5) de `process_auto_makeup_db()`, `apply_clipper_mode()` et `process_clipper()` : zéro allocation, zéro verrou, zéro appel trigonométrique supplémentaire, pas précalculés hors chemin chaud, gardes `is_finite()`, rampes linéaires finies sans risque de dénormal ou de cycle limite, et clamp explicite `[-ceiling_lin, ceiling_lin]` lorsque `w2 <= 0.0` (protection contre tout dépassement de 1 ULP sur `SoftClip <-> HardClip`).

## Deviations from Assessment

*(Note Spec-Kit : `./assessment.md` reste inchangé comme contrat initial ; les arbitrages ci-dessous consignent les écarts retenus.)*

- **Compromis physique `Bypass -> SoftClip/HardClip` (10 ms) :** `./assessment.md` mentionne le respect strict du plafond en `SoftClip`/`HardClip` (qui est bien tenu à chaque échantillon en régime établi et pendant tout fondu `SoftClip <-> HardClip`), mais lorsqu'un signal déjà au-dessus du plafond en mode `Bypass` bascule vers `SoftClip` ou `HardClip`, le plafond est rejoint progressivement sur `10 ms` (sans jamais dépasser l'amplitude d'entrée `|eq|`, et sous `SAFETY_CLAMP_LIMIT = 4.0`). Imposer `<= ceiling_lin` dès l'échantillon `0` depuis `Bypass` recréerait la marche de `−13,6 dBFS` (×64) que ce correctif vise justement à supprimer.
- **Témoin `[CLIP]` pendant les fondus (écart assumé par rapport à `./assessment.md`, suite au retour de revue 1) :** `./assessment.md` proposait `cfg.clipper_mode != Bypass && over` afin que le passage en `Bypass` ne puisse pas réarmer la LED `[CLIP]` pendant les `10 ms` de descente. Après revue, la règle retenue dans `process_clipper()` est `active_clipped = (w0 > 0.0 || w1 > 0.0) && over` : `[CLIP]` reflète fidèlement la présence effective d'une courbe d'écrêtage active pendant les `10 ms` de fondu (y compris vers `Bypass`), puis s'éteint dès que `Bypass` est établi (`w0 == 0 && w1 == 0`).
- **Couverture 12 phases sur `Clipper Mode` :** le test utilise 12 phases (pas de 30° au lieu de 8 phases / 45°) afin d'inclure explicitement la phase `30°` où `|s| = 0.5 = ceiling_lin` (écart maximal entre `SoftClip` et `HardClip`, ~7,6× la pente naturelle sans crossfade) en plus de la crête `90°`.
- **Garde 1 ULP sur `SoftClip <-> HardClip` :** ajout d'un `clamp(-ceiling_lin, ceiling_lin)` lorsque `w2 <= 0.0` afin qu'aucun arrondi flottant IEEE 754 sur `w0 * inv_sum + w1 * inv_sum` (qui peut atteindre `1.0000001` en `f32`) ne puisse dépasser `ceiling_lin`.
- **Couverture mono-instance conservée dans `test_cached_input_and_ceiling_gains_tracking_and_safety` (retour de revue 1) :** en complément des instances fixes vérifiant la récupération immédiate à l'échantillon 0, le test continue d'exercer le stress `NaN`/`Inf` et la récupération après `10 ms` sur une seule instance `dsp` alternant `Bypass` et `HardClip`.

## Follow-ups

- Exécuter `/speckit-bug-test slug=unsmoothed-makeup-clipper-switch` pour la validation complète (tests debug/release post-modification 12 phases + `clippy` + bundling release VST3/CLAP + rédaction de `./test.md`).
