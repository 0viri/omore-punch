# Bug Verification: Suppression des clics au retour en position neutre des bandes d'EQ (D1)

- **Slug**: eq-band-bypass-click
- **Tested**: 2026-11-29
- **Assessment**: ./assessment.md
- **Fix**: ./fix.md
- **Result**: verified

## Summary

Le clic au retour en position neutre sur les 3 bandes de l'EQ (`Low Cut`, `500Hz Cut` et `High Shelf`) ne se reproduit plus : le saut maximal échantillon à échantillon reste `<= 1.5x` la pente naturelle de référence, le résidu notch résonant du 2e ordre reste `<= 0.005` sur `500Hz Cut` (500 Hz) et `<= 0.008` sur `High Shelf` (10 kHz à `+12 / +6 / -6 dB`) dès l'échantillon de franchissement `k = ramp_len - 1`, sur 8 phases de bascule et 4 fréquences d'échantillonnage (`44.1`, `48`, `96`, `192 kHz`). Le cycle limite à ~`2e-20` du `High Shelf` à `96 kHz` relevé en revue a d'abord été reproduit par le test durci (`is_state_zero()` + sonde `0.0`), puis éliminé par `StereoBiquad::flush_state_pair()` ; les 12 registres d'état convergent désormais exactement à `0.0` sans aucun dénormal intermédiaire. Aucune régression détectée sur l'ensemble de la suite (debug avec `assert_process_allocs`, release, `clippy`, contrôle ASCII et génération des bundles VST3/CLAP).

## Checks Performed

| Check | Command / Action | Result | Notes |
|-------|------------------|--------|-------|
| Reproduction (post-fix) & nouveaux tests EQ | `cargo test --workspace -- test_eq_` | pass | `5 passed, 0 failed` (`test_eq_return_to_neutral_no_clicks` couvre sinus 60 Hz / 500 Hz / 10 kHz à `-6 dBFS`, 8 phases, 44.1–192 kHz, rampes 5 ms + sauts instantanés + inversion mi-rampe + réengagement + résidu notch 2e ordre + `is_state_zero()` + sonde `0.0` + garde anti-dénormaux) |
| Non-régression cycle limite `High Shelf` `96 kHz` | Échec reproduit avant `flush_state_pair()` (`sr=96000 phase=2 z1_l=1.68e-20 z2_l=0.0`), puis succès après correctif | pass | Vérifié sur `44.1`, `48`, `96`, `192 kHz` × 8 phases × `{+12, +6, -6} dB` |
| Suite de régression (debug, `assert_process_allocs`) | `cargo test --workspace` | pass | `omore-punch`: `51 passed`, `xtask`: `2 passed`, `0 failed` |
| Suite de régression (release) | `cargo test --workspace --release` | pass | `omore-punch`: `50 passed`, `xtask`: `2 passed`, `0 failed` |
| Lint strict | `cargo clippy --workspace --lib --bins -- -D warnings` | pass | `0 warnings`, exit `0` |
| Contrôle ASCII pur (`GEMINI.md` 2.2) | `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs` | pass | Aucun caractère non-ASCII (`ASCII_CHECK=OK`) |
| Génération des bundles release | `cargo run --package xtask --release -- bundle omore-punch --release` | pass | `Omore Punch.clap` et `Omore Punch.vst3` (avec `Contents/Resources/moduleinfo.json`) générés sans erreur |

## Output Excerpts

```text
ASCII_CHECK=OK
```

```text
# cargo test --workspace -- test_eq_
running 5 tests
test tests::test_eq_neutral_bypass_transparency ... ok
test tests::test_eq_low_cut_sub_attenuation ... ok
test tests::test_eq_high_shelf_boost_and_cut ... ok
test tests::test_eq_500hz_cut_attenuation ... ok
test tests::test_eq_return_to_neutral_no_clicks ... ok

test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 46 filtered out; finished in 1.34s
```

```text
# cargo test --workspace --release
test result: ok. 50 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.96s
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

```text
# cargo run --package xtask --release -- bundle omore-punch --release
Created a CLAP bundle at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.clap'
Created a VST3 bundle at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.vst3'
Generated VST3 moduleinfo at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.vst3/Contents/Resources/moduleinfo.json'
```

## Residual Risks

- **Compilation et tests Windows (`x86_64-pc-windows-msvc`) :** non exécutés localement (machine Linux) ; seront vérifiés par la CI GitHub Actions lors de la PR.
- **Écoute subjective dans Reaper sur une vraie boucle de batterie :** non réalisée dans cet environnement CLI ; un essai rapide dans Reaper (clic sur `Reset` / double-clic sur `Low Cut` et `500Hz Cut` en lecture) confirmera le ressenti à l'oreille.

## Recommendation

Clore le bug — vérifié de bout en bout sur les 3 bandes d'EQ et prêt pour commit / Pull Request sur `fix/eq-band-bypass-click`.
