# Bug Verification: Lissage des bascules `Auto Makeup` et `Clipper Mode` (D2)

- **Slug**: unsmoothed-makeup-clipper-switch
- **Tested**: 2026-11-29
- **Assessment**: ./assessment.md
- **Fix**: ./fix.md
- **Result**: verified

## Summary

Les clics au basculement d'`Auto Makeup` (`OFF <-> ON`, jusqu'à ±13,3 dB) et de `Clipper Mode` (les 6 transitions orientées `SoftClip <-> HardClip <-> Bypass` à +6 dB au-dessus du plafond) ne se reproduisent plus : le saut maximal échantillon à échantillon reste `<= 1.5x` la pente naturelle de référence sur 4 fréquences d'échantillonnage (`44.1`, `48`, `96`, `192 kHz`), 8 phases pour `Auto Makeup` et 12 phases pour `Clipper Mode` (incluant `30°` sur `|s| = ceiling` et `90°` sur la crête), ainsi que sur les inversions mi-rampe et les enchaînements rapides à 3 modes. Le plafond du clipper est strictement respecté pendant `SoftClip <-> HardClip` et le régime établi redevient bit-exact après `10 ms` / `15 ms`. Aucune régression détectée (debug avec `assert_process_allocs`, release, `clippy`, contrôle ASCII et bundling release VST3/CLAP).

## Checks Performed

| Check | Command / Action | Result | Notes |
|-------|------------------|--------|-------|
| Reproduction (post-fix) & nouveau test D2 | `cargo test --workspace -- test_auto_makeup_and_clipper_mode_switch_no_clicks` | pass | `1 passed, 0 failed` (44.1–192 kHz, 8 phases `Auto Makeup` à `−20 dB/4:1` et `−40 dB/20:1`, 12 phases sur les 6 transitions `Clipper Mode` à `+6 dB`, inversions mi-rampe, bascule rapide 3 modes, gain statique et bit-exactitude en régime établi) |
| Suite de régression (debug, `assert_process_allocs`) | `cargo test --workspace` | pass | `omore-punch`: `52 passed`, `xtask`: `2 passed`, `0 failed` |
| Suite de régression (release) | `cargo test --workspace --release` | pass | `omore-punch`: `51 passed`, `xtask`: `2 passed`, `0 failed` |
| Lint strict | `cargo clippy --workspace --lib --bins -- -D warnings` | pass | `0 warnings`, exit `0` |
| Contrôle ASCII pur (`GEMINI.md` 2.2) | `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs` | pass | Aucun caractère non-ASCII (`ASCII_CHECK=OK`) |
| Génération des bundles release | `cargo run --package xtask --release -- bundle omore-punch --release` | pass | `Omore Punch.clap` et `Omore Punch.vst3` (avec `Contents/Resources/moduleinfo.json`) générés sans erreur |

## Output Excerpts

```text
ASCII_CHECK=OK
```

```text
# cargo test --workspace -- test_auto_makeup_and_clipper_mode_switch_no_clicks
running 1 test
test tests::test_auto_makeup_and_clipper_mode_switch_no_clicks ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 51 filtered out; finished in 2.13s
```

```text
# cargo test --workspace --release
test result: ok. 51 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.71s
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

```text
# cargo run --package xtask --release -- bundle omore-punch --release
Created a CLAP bundle at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.clap'
Created a VST3 bundle at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.vst3'
Generated VST3 moduleinfo at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.vst3/Contents/Resources/moduleinfo.json'
```

## Residual Risks

- **Fenêtre de transition `Bypass -> SoftClip/HardClip` (10 ms) :** par contrainte physique, lorsqu'un signal déjà au-dessus du plafond en mode `Bypass` bascule vers `SoftClip` ou `HardClip`, le niveau rejoint le plafond progressivement sur `10 ms` (sans jamais dépasser l'amplitude du signal d'entrée non écrêté, et sous la garde finale `SAFETY_CLAMP_LIMIT = 4.0`) ; appliquer le plafond dès l'échantillon 0 reproduirait exactement le clic de `−13,6 dBFS` (×64) mesuré dans D2. En `SoftClip <-> HardClip` (clipper déjà actif), le plafond reste strictement respecté à chaque échantillon (`<= ceiling_lin`).
- **Compilation et tests Windows (`x86_64-pc-windows-msvc`) :** non exécutés localement (machine Linux) ; seront vérifiés par la CI GitHub Actions sur la PR.
- **Écoute subjective dans Reaper :** non réalisée dans cet environnement CLI ; un test rapide de clic sur `[Auto Makeup]` et `[Soft Clip] / [Hard Clip] / [Bypass]` en lecture dans Reaper confirmera la fluidité à l'oreille.

## Recommendation

Clore le bug — vérifié de bout en bout sur `Auto Makeup` et `Clipper Mode` et prêt pour revue / commit / Pull Request sur `fix/unsmoothed-makeup-clipper-switch`.
