# Bug Fix: Sursaut de niveau en sortie de bypass dû à la remise à zéro de l'enveloppe GR (D5)

- **Slug**: unbypass-gr-restart-burst
- **Fixed**: 2026-11-29
- **Assessment**: ./assessment.md
- **Status**: applied

## Summary

Dans `src/lib.rs`, `StereoPunchDsp::process_sample()` maintient désormais le détecteur feed-forward et les enveloppes du compresseur (`env_gr_db`, `auto_slow_gr_db`, `sc_prev_*`) en suivi continu du signal d'entrée sanitisé `(dry_l, dry_r)` pendant le bypass établi, au lieu de les remettre à zéro à chaque échantillon. Seuls les étages audio post-détecteur ignorés en bypass (EQ, rampes `eq_low_cut`, `auto_makeup` et `clipper`) sont réinitialisés une seule fois à l'entrée du bypass établi via le booléen `bypass_settled` et le helper `reset_bypassed_audio_stage_state()`. La transparence bit-exacte en bypass, le metering GR à `0.0 dB` (UI et hôtes VST3/CLAP), l'absence de faux clip et le gel du `Gain Match` restent strictement préservés, tandis que le retour en mode actif avec attaque lente (`30 ms`, `−40 dB`, `20:1`, `Auto Makeup ON`) ne produit plus le sursaut de `+20 dB` sur `90 ms`.

## Changes

| File | Change | Notes |
|------|--------|-------|
| `src/lib.rs` | modified | Ajout du champ `bypass_settled: bool` dans `StereoPunchDsp` (lignes 406, 460), synchronisé dans `sync_bypass_state()` (ligne 606), `reset()` (ligne 620) et le garde de finitude de `bypass_wet` (lignes 1141–1146) ; extraction de `StereoPunchDsp::reset_bypassed_audio_stage_state()` (lignes 577–590) appelée depuis `reset_transient_processing_state()` (lignes 592–601) et une seule fois à l'entrée du bypass établi (`!self.bypass_settled`, lignes 1226–1242) ; déplacement du retour anticipé de bypass établi après les étapes 1–4 du détecteur/enveloppe et exécution de `update_eq()` uniquement hors bypass établi (lignes 1244–1250) |
| `src/lib.rs` | added test | Ajout de `tests::test_unbypass_slow_attack_no_level_burst` (lignes 8383–8676) couvrant 4 scénarios stéréo sur `44,1`, `48`, `96` et `192 kHz`, incluant la vérification du reset unique `bypass_settled`, la fidélité échantillon par échantillon par rapport au fondu idéal `dry * (1 - wet) + ref * wet` (`max_ideal_err <= 2e-3`, pas résiduel `max_err_step <= 5e-4`) sur changement d'EQ pendant le bypass (`Low Cut 20 -> 120 Hz` et `500Hz Cut -12 -> 0 dB`), et la comparaison contre une instance de référence jamais bypassée à réglages d'EQ identiques |
| `CHANGELOG.md` | modified | Ajout de l'entrée `Corrigé` sous `## [Unreleased]` pour `unbypass-gr-restart-burst` |

## Diff Highlights

```rust
    /// Resets post-detector audio stages skipped during settled bypass while keeping the
    /// feed-forward compressor detector and envelopes live for burst-free unbypass.
    #[inline(always)]
    fn reset_bypassed_audio_stage_state(&mut self) {
        self.eq_low_cut.reset();
        self.eq_mid_cut.reset();
        self.eq_high_shelf.reset();
        self.eq_low_cut_wet = 0.0;
        self.eq_low_cut_primed = false;
        self.auto_makeup_phase = 0.0;
        self.auto_makeup_primed = false;
        self.clipper_phases = [1.0, 0.0, 0.0];
        self.clipper_primed = false;
    }

    #[inline(always)]
    fn reset_transient_processing_state(&mut self) {
        self.env_gr_db = 0.0;
        self.auto_slow_gr_db = 0.0;
        self.sc_prev_in_l = 0.0;
        self.sc_prev_in_r = 0.0;
        self.sc_prev_out_l = 0.0;
        self.sc_prev_out_r = 0.0;
        self.reset_bypassed_audio_stage_state();
    }

    #[inline(always)]
    pub fn sync_bypass_state(&mut self, bypass: bool) {
        self.bypass_wet = if bypass { 0.0 } else { 1.0 };
        self.bypass_settled = bypass;
        if bypass {
            self.reset_transient_processing_state();
        }
    }
```

```rust
        // Settled bypass: detector/envelopes keep tracking live input so unbypass with slow attack
        // never bursts, while output stays bit-transparent passthrough, GR/clip report 0/false,
        // Gain Match remains frozen, and bypassed audio stages are reset once on entry.
        if cfg.bypass && self.bypass_wet <= 0.0 {
            if !self.bypass_settled {
                self.reset_bypassed_audio_stage_state();
                self.bypass_settled = true;
            }
            return SampleOutput {
                out_l: dry_l,
                out_r: dry_r,
                gr_db: 0.0,
                clipped: false,
                gain_match_db: self.gm_gain_db,
            };
        }
        self.bypass_settled = false;

        // Update EQ coefficients only when active or ramping out of bypass
        self.update_eq(
            self.sample_rate,
            cfg.eq_low_cut_hz,
            cfg.eq_mid_cut_db,
            cfg.eq_high_shelf_db,
        );
```

## Tests Added or Updated

- `src/lib.rs::tests::test_unbypass_slow_attack_no_level_burst` — ajouté (`44,1`, `48`, `96` et `192 kHz`, canaux L et R) :
  1. **Reproduction exacte D5 (`30 ms`, `−40 dB`, `20:1`, `Auto Makeup ON`, sinus `60 Hz` à `−6 dBFS`) :** vérifie la transparence bit-exacte en bypass (`sanitize_sample(±s).to_bits()`), `gr_db == 0.0`, `!clipped`, l'absence de dépassement de la crête sèche pendant la rampe soft-bypass de `10 ms`, et un excès `<= +0,5 dB` par rapport au régime établi sur `[10 ms, 110 ms]` sur L et R.
  2. **Transition dynamique fort → bypass → silence (`0,5 s`) → unbypass sur signal faible (`−50 dBFS`) :** vérifie que `env_gr_db < 0.5` et `auto_slow_gr_db < 0.5` après le silence en bypass, puis que le retour sur une tonalité sous le seuil (`Auto Makeup OFF`) ne subit aucun trou de niveau (`peak >= 0.94 * quiet_amp` sur L et R, validant le suivi live face à un simple gel).
  3. **Démarrage déjà bypassé (`sync_bypass_state(true)`) + flux fort en bypass :** vérifie `bypass_settled == true` puis `false` au retour, la transparence bit-exacte L/R, `gr_db == 0.0`, `!clipped` et l'absence de sursaut (`<= +0,5 dB`) au premier retour en mode actif.
  4. **Mode `ReleaseMode::AutoPunch` + `sc_hpf_hz = 120.0` + modification d'EQ pendant le bypass (`Low Cut 20 -> 120 Hz` et `500Hz Cut -12 -> 0 dB`) :**
     - prouve que `reset_bypassed_audio_stage_state()` a remis à zéro les biquads (`eq_low_cut.z1_l == 0.0`, `eq_mid_cut.z1_l == 0.0`) et n'est pas ré-exécuté une fois `bypass_settled == true` (sentinelle sur `eq_low_cut.z1_l` non écrasée sur l'échantillon bypassé suivant, puis remise à `0.0`) ;
     - compare échantillon par échantillon, pendant toute la rampe `ramp_10ms`, la sortie de `dsp_auto` au fondu idéal `dry * (1 - wet) + ref_out * wet` calculé contre une instance parallèle de référence (`ref_auto`) jamais bypassée tournant aux mêmes réglages cibles (`Low Cut 120 Hz`, `500Hz Cut 0 dB`), en exigeant `max_ideal_err <= 2.0e-3` et un pas résiduel anti-clic `max_err_step <= 5.0e-4` (`−66 dBFS`, uniforme de `44,1` à `192 kHz`), ainsi qu'une crête de rampe `<= amp + 1e-3` ;
     - sensibilité vérifiée par injection de faute temporaire (puis annulée) : la désactivation de `eq_mid_cut.reset()` échoue immédiatement sur l'état résiduel (`-1.02e-8 != 0.0`) et la désactivation de `eq_low_cut_primed = false` échoue sur `max_ideal_err = 0.010924 > 2.0e-3` ;
     - compare la fenêtre `[10 ms, 110 ms]` à `ref_auto` en exigeant un écart dans `±0,5 dB` sur L et R, ainsi que `!eq_low_cut.coeffs.neutral`, `eq_low_cut_wet == 1.0` et `!bypass_settled`.

## Local Verification

- Commands run:
  - `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs` → `ASCII_CHECK=OK` (0 caractère non-ASCII)
  - `cargo test --workspace --release -- test_unbypass_slow_attack_no_level_burst test_bypass_` → `5 passed, 0 failed` (`0.16s`)
  - `cargo test --workspace` (debug, `assert_process_allocs` actif) → `54 passed` (`omore-punch`) + `2 passed` (`xtask`), `0 failed`
  - `cargo test --workspace --release` → `53 passed` (`omore-punch`) + `2 passed` (`xtask`), `0 failed` (`3.29s`)
  - `cargo clippy --workspace --lib --bins -- -D warnings` → `0 warnings`, exit `0`
  - `cargo run --package xtask --release -- bundle omore-punch --release` → `Omore Punch.clap` + `Omore Punch.vst3` (`Contents/Resources/moduleinfo.json`)
- Manual checks:
  - Relecture temps réel (`GEMINI.md` 3.1 à 3.5) du diff de `StereoPunchDsp` (y compris l'ajout de `bypass_settled`) : zéro allocation, zéro verrou, caches intacts (`update_ballistics`, `update_sidechain_hpf`, `resolve_input_gain`), reset des étages audio limité à une seule exécution à l'entrée du bypass établi, garde de finitude de `bypass_wet` couvrant `bypass_settled`, entrée du détecteur déjà sanitisée/bornée dans `[-4.0, 4.0]`, états protégés par `flush_denormal()` et `flush_non_negative_denormal()`.
  - Vérification du contrat bypass DAW (`test_bypass_parameter_daw_integration_and_compat`, `src/lib.rs:8678-8878`) : `params.bypass` porte l'unique `ParamFlags::BYPASS`, exposé en VST3 comme `ParameterFlags::kIsBypass | kCanAutomate` et en CLAP comme `CLAP_PARAM_IS_BYPASS | CLAP_PARAM_IS_AUTOMATABLE`. Le bypass standard de Reaper pilote donc ce paramètre tout en continuant d'appeler `process()`.

## Deviations from Assessment

- **Reset unique des étages audio en bypass établi (`bypass_settled`, retour de revue point 1) :** au lieu d'appeler `reset_bypassed_audio_stage_state()` à chaque échantillon bypassé, un booléen `bypass_settled` garantit que la remise à zéro des 3 biquads et des flags `primed` n'a lieu qu'une seule fois à l'entrée en bypass établi (et est déjà marquée comme faite après `sync_bypass_state(true)`).
- **Compromis CPU assumé en bypass établi :** les étapes 1 à 4 du détecteur feed-forward (caches `update_ballistics`/`update_sidechain_hpf`/`resolve_input_gain`, HPF sidechain 1er ordre, `log10()` du détecteur crête et 2 filtres d'enveloppe 1er ordre) restent actives pendant le bypass afin d'assurer un retour sans sursaut ni trou de niveau sur tous les signaux dynamiques ; les étages les plus coûteux (`update_eq`, `powf` de compensation, 3 biquads stéréo `f64`, clipper `tanh`, mix parallèle et `Gain Match` RMS/`log10`/`powf`) restent court-circuités.
- **Périmètre explicite (retour de revue point 2) :** ce correctif couvre le bypass piloté par le paramètre `bypass` (incluant le bypass natif de Reaper via VST3 `kIsBypass` et CLAP `CLAP_PARAM_IS_BYPASS`, où `process()` continue d'être appelé). Les chemins où l'hôte cesse complètement d'appeler `process()` (FX mis hors ligne / auto-suspendu par l'hôte) ainsi que les appels explicites à `Plugin::reset()` / `initialize()` (qui réinitialisent volontairement l'état DSP lors d'un redémarrage de transport ou d'un seek) sont hors périmètre de `unbypass-gr-restart-burst`.
- **Renforcement des tests (retours de revue points 3 & 4) :** le scénario 2 valide en plus l'absence de trou de niveau lors d'un unbypass sur signal faible (`−50 dBFS`) après silence en bypass, et le scénario 4 ajoute la preuve de reset unique (`bypass_settled`), une comparaison échantillon par échantillon pendant la rampe contre le fondu idéal `dry * (1 - wet) + ref * wet` (`max_ideal_err <= 2e-3`, pas résiduel `max_err_step <= 5e-4`, validé par injection de faute), et une comparaison sur `[10 ms, 110 ms]` contre une instance de référence jamais bypassée utilisant les mêmes réglages d'EQ (`Low Cut 120 Hz`, `500Hz Cut 0 dB`).

## Follow-ups

- Validation complète mise à jour dans `./test.md` ; prêt pour commit et Pull Request sur `fix/unbypass-gr-restart-burst`.
