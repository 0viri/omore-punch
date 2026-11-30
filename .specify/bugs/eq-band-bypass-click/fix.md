# Bug Fix: Suppression des clics au retour en position neutre des bandes d'EQ (D1)

- **Slug**: eq-band-bypass-click
- **Fixed**: 2026-11-29
- **Assessment**: ./assessment.md
- **Status**: applied

## Summary

Dans `src/lib.rs`, la coupure binaire `bypass + reset()` de `StereoBiquad` a été remplacée par deux mécanismes temps réel adaptés à chaque famille de filtre : (1) une extinction naturelle à gain unitaire exact (`neutral: true`, récurrence découplée `-a1 * z1 + z2`, `-a2 * z1` utilisant les pôles RBJ exacts à `A = 1.0`) pour `500Hz Cut` et `High Shelf` sous `|gain| < 1e-3 dB`, et (2) un fondu enchaîné linéaire sec/filtré de `15 ms` (`EQ_LOW_CUT_BYPASS_RAMP_MS`) autour du seuil `20.5 Hz` pour `Low Cut`, avec maintien des derniers coefficients actifs pendant la descente puis remise à zéro bit-exacte une fois la rampe stabilisée.

## Changes

| File | Change | Notes |
|------|--------|-------|
| `src/lib.rs` | modified | Constante `EQ_LOW_CUT_BYPASS_RAMP_MS = 15.0` (ligne 31) ; remplacement de `bypass` par `neutral` et ajout de `is_state_zero()`, `flush_state_pair()` (flush conjoint de `(z1, z2)` évitant le cycle limite à ~`2e-20` du `High Shelf` à `96 kHz` tout en éliminant tout dénormal individuel `< f32::MIN_POSITIVE`) et `process_neutral_channel()` dans `StereoBiquad` (lignes 141-265) ; champs de rampe `Low Cut` (`eq_low_cut_wet`, `eq_low_cut_target_wet`, `eq_low_cut_ramp_step`, `eq_low_cut_primed`, `last_active_low_cut_hz`), `update_eq_ramp_coeff()`, mise à jour dans `apply_sample_rate_change()`, `reset_transient_processing_state()`, `set_sample_rate()`, `calc_mid_cut_coeffs()`, `calc_high_shelf_coeffs()`, `update_eq()`, `process_low_cut()` et `process_sample()` |
| `src/lib.rs` | updated & added tests | Adaptation de `tests::test_eq_neutral_bypass_transparency`, ajout de `tests::test_eq_return_to_neutral_no_clicks` (avec contrôle `is_state_zero()`, sonde de silence `0.0`, garde anti-dénormaux à chaque échantillon et résidu notch résonant du 2e ordre sur `500Hz Cut` 500 Hz et `High Shelf` 10 kHz à `+12 / +6 / -6 dB`) et extension de `tests::test_sample_rate_change_updates_all_coeffs_and_guards_non_finite` |
| `CHANGELOG.md` | modified | Ajout de l'entrée `Corrigé` sous `## [Unreleased]` pour `eq-band-bypass-click` |

## Diff Highlights

```rust
    /// Decoupled unity-gain ring-out when b0 = 1, b1 = a1, b2 = a2:
    /// y = x + z1, next_z1 = -a1 * z1 + z2, next_z2 = -a2 * z1.
    /// Lets DF2T transient state decay smoothly along the filter's damped poles without
    /// injecting input roundoff noise, converging to exact 0.0 state.
    #[inline(always)]
    fn process_neutral_channel(x: f32, coeffs: &BiquadCoeffs, z1: &mut f32, z2: &mut f32) -> f32 {
        let clean_x = if x.is_finite() { x } else { 0.0 };
        let raw_y = clean_x + *z1;
        let y = if raw_y.is_finite() { raw_y } else { 0.0 };
        let cur_z1 = *z1;
        let next_z1 = -coeffs.a1 * cur_z1 + *z2;
        let next_z2 = -coeffs.a2 * cur_z1;
        *z1 = flush_denormal(next_z1);
        *z2 = flush_denormal(next_z2);
        y
    }
```

```rust
    #[inline(always)]
    fn process_low_cut(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        if !self.eq_low_cut_wet.is_finite() {
            self.eq_low_cut_wet = self.eq_low_cut_target_wet;
        }
        if !self.eq_low_cut_primed {
            self.eq_low_cut_wet = self.eq_low_cut_target_wet;
            self.eq_low_cut_primed = true;
        } else if self.eq_low_cut_wet < self.eq_low_cut_target_wet {
            self.eq_low_cut_wet = (self.eq_low_cut_wet + self.eq_low_cut_ramp_step).min(1.0);
        } else if self.eq_low_cut_wet > self.eq_low_cut_target_wet {
            self.eq_low_cut_wet = (self.eq_low_cut_wet - self.eq_low_cut_ramp_step).max(0.0);
        }

        if self.eq_low_cut_target_wet <= 0.0 && self.eq_low_cut_wet <= 0.0 {
            if !self.eq_low_cut.is_state_zero() || !self.eq_low_cut.coeffs.neutral {
                self.eq_low_cut.reset();
                self.eq_low_cut.coeffs = BiquadCoeffs::default();
                self.cached_eq_low_cut_hz = 20.0;
            }
            return (in_l, in_r);
        }

        let (hp_l, hp_r) = self.eq_low_cut.process_sample(in_l, in_r);
        if self.eq_low_cut_wet >= 1.0 {
            (hp_l, hp_r)
        } else {
            let wet = self.eq_low_cut_wet;
            let dry = 1.0 - wet;
            (in_l * dry + hp_l * wet, in_r * dry + hp_r * wet)
        }
    }
```

## Tests Added or Updated

- `src/lib.rs::tests::test_eq_neutral_bypass_transparency` — mis à jour : vérifie toujours la transparence bit-exacte dès l'échantillon 0 au démarrage neutre, puis après activation des 3 bandes et retour à `20.5 Hz / 0 dB / 0 dB`, vérifie qu'après 50 ms de stabilisation la sortie redevient bit-exacte (`to_bits()`) avec `eq_low_cut_wet == 0.0` et tous les registres `z1`/`z2` des 3 bandes à `0.0`.
- `src/lib.rs::tests::test_eq_return_to_neutral_no_clicks` — ajouté : vérifie sur 4 fréquences d'échantillonnage (`44.1`, `48`, `96`, `192 kHz`) et 8 phases de bascule que le saut maximal échantillon à échantillon reste `<= 1.5x` la pente de référence pour : `Low Cut` (`160/80/40/21 -> 20 Hz` en rampe 5 ms, sauts instantanés `160 -> 20 Hz` et `20 -> 160 Hz`, inversion en milieu de fondu `80 -> 20 -> 80 Hz`, et cohérence de cache lors d'un réengagement à `80 Hz` après fondu complet), `500Hz Cut` (`-6 -> 0 dB` à 60 Hz et 500 Hz, plus résidu notch du 2e ordre `<= 0.005`) et `High Shelf` (`+12 / +6 / -6 -> 0 dB` à 10 kHz, vérifié par résidu notch du 2e ordre `<= 0.008` dès l'échantillon de franchissement `k = ramp_len - 1`). Vérifie également l'absence de dénormal sur chaque échantillon intermédiaire, l'annulation exacte des 12 registres d'état (`is_state_zero()`), une sonde de silence `0.0` (qui détectait immédiatement le cycle limite `96 kHz` avant `flush_state_pair`) et la sonde non nulle bit-exacte `(0.3125, -0.1875)`.
- `src/lib.rs::tests::test_sample_rate_change_updates_all_coeffs_and_guards_non_finite` — mis à jour : vérifie également la mise à jour bit-exacte et la finitude de `eq_low_cut_ramp_step` lors d'un changement de `sample_rate` ou d'entrées `NaN`/`Inf`.

## Local Verification

- Commands run:
  - `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs` → exit `1` (0 caractère non-ASCII)
  - `cargo test --workspace` (debug, `assert_process_allocs` actif) → `51 passed` (`omore-punch`) + `2 passed` (`xtask`), `0 failed`
  - `cargo test --workspace --release` → `50 passed` (`omore-punch`) + `2 passed` (`xtask`), `0 failed`
  - `cargo clippy --workspace --lib --bins -- -D warnings` → `0 warnings`, exit `0`
- Manual checks:
  - Relecture temps réel (`GEMINI.md` 3.1 à 3.5) du diff de `StereoBiquad` et `StereoPunchDsp` : zéro allocation, zéro verrou, zéro appel trigonométrique par échantillon en régime établi (y compris pendant le fondu `Low Cut`), précalcul de `eq_low_cut_ramp_step` hors chemin chaud, gardes `is_finite()` et `flush_denormal()` sur tous les états.

## Deviations from Assessment

- **Détail de cohérence dans `reset_transient_processing_state()` et `set_sample_rate()` :** en plus des champs décrits dans `./assessment.md`, `reset_transient_processing_state()` remet explicitement `eq_low_cut_wet = 0.0` avec `eq_low_cut_primed = false`, et `set_sample_rate()` préserve l'intention neutre (`eq_lc = 20.0`) lorsque `eq_low_cut_target_wet <= 0.0` afin qu'un changement de fréquence d'échantillonnage survenant en plein fondu de sortie recalcule correctement les coefficients maintenus (`last_active_low_cut_hz`) sans basculer la cible vers `1.0`.
- **Remise à zéro conjointe `StereoBiquad::flush_state_pair()` (retour de revue) :** au lieu d'appliquer `flush_denormal()` indépendamment sur `z1` et `z2`, la paire `(z1, z2)` n'est remise à `(0.0, 0.0)` sous `DENORMAL_FLUSH_THRESHOLD` (`1e-20`) que lorsque les deux états sont sous le seuil (ou non finis), tout en éliminant tout dénormal IEEE 754 individuel (`< f32::MIN_POSITIVE`). Cela supprime le cycle limite à ~`2e-20` identifié en revue sur le `High Shelf` à `96 kHz` (`|a1| = 1.11`), où flusher `z2` seul supprimait la contre-réaction stabilisatrice et maintenait `z1` en oscillation indéfinie.

## Follow-ups

- Exécuter `/speckit-bug-test slug=eq-band-bypass-click` pour valider formellement le correctif et produire `./test.md` (incluant la génération des bundles VST3/CLAP en release).
