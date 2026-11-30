# Bug Verification: Passage en double précision `f64` des biquads EQ (D3)

- **Slug**: low-cut-f32-precision
- **Tested**: 2026-11-29
- **Assessment**: ./assessment.md
- **Fix**: ./fix.md
- **Result**: verified

## Summary

Le bruit d'arrondi grave et la dérive de coupure du `Low Cut` à haute fréquence d'échantillonnage ne se reproduisent plus : sur une tonalité cohérente de `1 kHz` à `−20 dBFS`, le rapport signal/bruit stéréo (canaux L et R) reste `>= 120 dB` à `48`, `96` et `192 kHz` pour `Low Cut 21 Hz` et `40 Hz` (ainsi que `500Hz Cut -12 dB` et `High Shelf +12 dB`), la fréquence de coupure `−3 dB` de `21` à `160 Hz` reste dans `±0,5 %` de la consigne de `44,1` à `192 kHz`, et la mesure temporelle à `192 kHz` pour `Low Cut 40 Hz` confirme `−3,01 ± 0,15 dB` à `40 Hz` et `−12,30 ± 0,15 dB` à `20 Hz`. Les retours de revue (flush uniforme de sortie via `flush_denormal(raw_y as f32)` sous `1e-20`, réinitialisation immédiate sur dépassement `> f32::MAX` testée à `±1e39_f64`, et couverture SNR stéréo L/R) sont intégrés et vérifiés. L'ensemble de la suite (debug avec `assert_process_allocs`, release, `clippy`, contrôle ASCII et bundles VST3/CLAP) passe sans régression.

## Checks Performed

| Check | Command / Action | Result | Notes |
|-------|------------------|--------|-------|
| Reproduction (post-fix) & nouveau test D3 | `cargo test --workspace -- test_eq_f64_precision_snr_and_cutoff_at_high_sample_rates` | pass | `1 passed, 0 failed` (SNR stéréo L & R `>= 120 dB` à `48/96/192 kHz`, coupure `−3 dB` à `±0,5 %` de `44,1` à `192 kHz`, mesure temporelle `40 Hz` & `20 Hz` à `192 kHz`) |
| Flush uniforme & garde overflow `f32::MAX` | `cargo test --workspace -- test_uniform_denormal_flush_across_all_dsp_states` | pass | Couvre `1e-40_f64`, `±5e-25_f64 -> 0.0_f32` et réinitialisation + reprise immédiate après `±1e39_f64` |
| Suite de régression (debug, `assert_process_allocs`) | `cargo test --workspace` | pass | `omore-punch`: `53 passed`, `xtask`: `2 passed`, `0 failed` (inclut `test_eq_return_to_neutral_no_clicks` et `test_uniform_denormal_flush_across_all_dsp_states`) |
| Suite de régression (release) | `cargo test --workspace --release` | pass | `omore-punch`: `52 passed`, `xtask`: `2 passed`, `0 failed` |
| Lint strict | `cargo clippy --workspace --lib --bins -- -D warnings` | pass | `0 warnings`, exit `0` |
| Contrôle ASCII pur (`GEMINI.md` 2.2) | `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs` | pass | Aucun caractère non-ASCII (`ASCII_CHECK=OK`) |
| Génération des bundles release | `cargo run --package xtask --release -- bundle omore-punch --release` | pass | `Omore Punch.clap` et `Omore Punch.vst3` (avec `Contents/Resources/moduleinfo.json`) générés sans erreur |

## Output Excerpts

```text
ASCII_CHECK=OK
```

```text
# cargo test --workspace -- test_eq_f64_precision_snr_and_cutoff_at_high_sample_rates
running 1 test
test tests::test_eq_f64_precision_snr_and_cutoff_at_high_sample_rates ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 52 filtered out; finished in 0.51s
```

```text
# cargo test --workspace --release
test result: ok. 52 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.95s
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
- **Mesure CPU comparative `f32` vs `f64` :** non mesurée formellement ; l'impact porte sur 3 biquads × 2 canaux en `f64` scalaire (quelques ns/échantillon sur x86_64 moderne) et ne modifie aucune allocation ni aucun appel transcendant en régime établi.

## Recommendation

Clore le bug — vérifié de bout en bout sur le SNR, la coupure `−3 dB` et la pente à `192 kHz`, et prêt pour revue / commit / Pull Request sur `fix/low-cut-f32-precision`.
