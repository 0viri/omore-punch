# Bug Verification: Sursaut de niveau en sortie de bypass dû à la remise à zéro de l'enveloppe GR (D5)

- **Slug**: unbypass-gr-restart-burst
- **Tested**: 2026-11-29
- **Assessment**: ./assessment.md
- **Fix**: ./fix.md
- **Result**: verified

## Summary

Le sursaut de niveau en sortie de bypass sur attaque lente (`30 ms`, `−40 dB`, `20:1`, `Auto Makeup ON`, sinus `60 Hz` à `−6 dBFS`) ne se reproduit plus : de `44,1` à `192 kHz` et sur les deux canaux L et R, la rampe soft-bypass de `10 ms` reste sous la crête sèche (`<= 0.5 + 1e-3`) et la fenêtre `[10 ms, 110 ms]` reste dans `<= +0,5 dB` du régime établi (contre `+20 dB` sur `90 ms` avant correctif). Les scénarios dynamiques confirment également l'absence de trou de niveau après `0,5 s` de silence en bypass lors d'un unbypass sur une tonalité faible (`−50 dBFS`), l'absence de sursaut sur un démarrage déjà bypassé (`sync_bypass_state(true)`), et — suite aux retours de revue (rounds 1 & 2) — le caractère unique du reset d'étages audio à l'entrée du bypass établi (`bypass_settled`), la fidélité échantillon par échantillon face au fondu idéal `dry * (1 - wet) + ref * wet` (`max_ideal_err <= 2e-3`, pas résiduel anti-clic `max_err_step <= 5e-4`, validée par injection de faute) lors d'un changement d'EQ pendant le bypass (`Low Cut 20 -> 120 Hz`, `500Hz Cut -12 -> 0 dB`), et la concordance à `±0,5 dB` contre une instance de référence jamais bypassée à réglages d'EQ identiques. Tous les tests existants de bypass et de metering (transparence bit-exacte, `gr_db == 0.0` sur UI et hôtes VST3/CLAP, gel du `Gain Match`, absence de faux clip), la suite complète debug (`assert_process_allocs`) et release, `clippy`, le contrôle ASCII et le bundling VST3/CLAP passent sans régression.

## Checks Performed

| Check | Command / Action | Result | Notes |
|-------|------------------|--------|-------|
| Reproduction (post-fix) & tests bypass complets | `cargo test --workspace --release -- test_unbypass_slow_attack_no_level_burst test_bypass_` | pass | `5 passed, 0 failed` (`0.16s`) : `test_unbypass_slow_attack_no_level_burst` (4 scénarios, `bypass_settled` one-shot, résiduel de fondu `<= 2e-3` / pas `<= 5e-4` et référence parallèle `120 Hz`) + les 4 tests existants `test_bypass_*` |
| Sensibilité par injection de faute (temporaire, puis restaurée) | Désactivation de `eq_mid_cut.reset()` puis de `eq_low_cut_primed = false` | pass | Échecs immédiats observés (`-1.02e-8 != 0.0` sur `eq_mid_cut.z1_l`, puis `max_ideal_err=0.010924 > 2e-3` sur la rampe) ; code normal restauré ensuite |
| Suite de régression (debug, `assert_process_allocs`) | `cargo test --workspace` | pass | `omore-punch`: `54 passed`, `xtask`: `2 passed`, `0 failed` |
| Suite de régression (release) | `cargo test --workspace --release` | pass | `omore-punch`: `53 passed`, `xtask`: `2 passed`, `0 failed` (`3.29s`) |
| Lint strict | `cargo clippy --workspace --lib --bins -- -D warnings` | pass | `0 warnings`, exit `0` |
| Contrôle ASCII pur (`GEMINI.md` 2.2) | `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs` | pass | Aucun caractère non-ASCII (`ASCII_CHECK=OK`) |
| Génération des bundles release | `cargo run --package xtask --release -- bundle omore-punch --release` | pass | `Omore Punch.clap` (`4 291 344` octets) et `Omore Punch.vst3` (avec `Contents/Resources/moduleinfo.json`, `732` octets) générés sans erreur |

## Output Excerpts

```text
ASCII_CHECK=OK
```

```text
# cargo test --workspace --release -- test_unbypass_slow_attack_no_level_burst test_bypass_
running 5 tests
test tests::test_bypass_smooth_transition_no_clicks ... ok
test tests::test_bypass_transparency_and_safety_clamp ... ok
test tests::test_bypass_parameter_daw_integration_and_compat ... ok
test tests::test_bypass_freezes_gain_match_and_clears_gr_and_clip ... ok
test tests::test_unbypass_slow_attack_no_level_burst ... ok

test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 48 filtered out; finished in 0.16s
```

```text
# cargo test --workspace --release
test result: ok. 53 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.29s
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

```text
# cargo run --package xtask --release -- bundle omore-punch --release
Created a CLAP bundle at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.clap'
Created a VST3 bundle at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.vst3'
Generated VST3 moduleinfo at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.vst3/Contents/Resources/moduleinfo.json'
```

## Residual Risks

- **Compilation et tests Windows (`x86_64-pc-windows-msvc`) :** non exécutés localement (machine Linux) ; seront vérifiés par la CI GitHub Actions sur la PR.
- **Test d'écoute en DAW (Reaper) :** non exécuté de façon interactive ; le comportement DSP, la transparence bit-exacte et l'exposition bypass/metering VST3 (`kIsBypass`, `IGainReductionInfo`) et CLAP (`CLAP_PARAM_IS_BYPASS`, `clap.gain-adjustment-metering/0`) sont validés par les tests unitaires automatisés.
- **Chemins hors périmètre (suspension hôte / `Plugin::reset()`) :** si l'hôte cesse totalement d'appeler `process()` (FX hors ligne / auto-suspendu) ou déclenche un `Plugin::reset()` / `initialize()`, le détecteur ne reçoit pas d'audio ou repart à `0.0` par conception ; tout cas reproductible en DAW sur ces chemins relèverait d'un nouveau `/speckit-bug-assess`.

## Recommendation

Clore le bug — vérifié de bout en bout (reproduction D5, transitions dynamiques fort ↔ silence, démarrage pré-bypassé, reset unique `bypass_settled`, continuité EQ `20 -> 120 Hz` face à une référence jamais bypassée, metering hôte VST3/CLAP et bundling release) et prêt pour commit / Pull Request sur `fix/unbypass-gr-restart-burst`.
