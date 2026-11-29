# Bug Verification: Provenance complete du pointeur CLAP remis a l'hote (F1)

- **Slug**: clap-pointer-provenance
- **Tested**: 2026-11-29
- **Assessment**: ./assessment.md
- **Fix**: ./fix.md
- **Result**: partial

## Summary

Le motif fautif `&(*Box::into_raw(boxed)).plugin` a ete elimine dans `mod clap::clap_create_plugin()` au profit de `Box::into_raw(boxed) as *const clap_plugin`, `clap_destroy()` transmet egalement `plugin` avant `drop(Box::from_raw(...))`, l'invariant `offset_of!(ClapGainReductionBox, plugin) == 0` est verifie a la compilation, et tous les controles executables localement passent sans regression (ASCII, 47 + 2 tests en debug et en release, bundles VST3/CLAP et symboles exportes). Le statut reste `partial` parce que la detection dynamique d'une regression de provenance exige Miri (`cargo +nightly miri test test_clap_`), non executable sur cette machine faute de toolchain nightly.

## Checks Performed

| Check | Command / Action | Result | Notes |
|-------|------------------|--------|-------|
| Reproduction statique (post-fix) | Inspection de `src/lib.rs:2941` (`offset_of!` assert), `src/lib.rs:3023-3035` (`clap_destroy`) et `src/lib.rs:3168-3170` (`Box::into_raw(boxed) as *const clap_plugin`) | pass | Plus aucune reference partagee `&` intermediaire sur le champ `plugin` dans `clap_create_plugin` ni `clap_destroy` |
| Reproduction dynamique Miri (post-fix) | `cargo +nightly miri test test_clap_` | not-run | Toolchain `nightly` et composant `miri` absents (`stable-x86_64-unknown-linux-gnu` `1.99.0` uniquement) ; seul Miri detecterait dynamiquement un retour du bug de provenance |
| Nouveau test cible (cycle de vie / cible Miri) | `test_clap_proxy_lifecycle_callbacks` (inclus dans debug et release) | pass | Couvre les 9 sites de cast `ClapGainReductionBox` en un seul test ; en natif, valide la non-regression fonctionnelle uniquement |
| Suite de regression (debug, `assert_process_allocs`) | `cargo test --workspace` | pass | `omore-punch`: 47 passed, `xtask`: 2 passed, 0 failed |
| Suite de regression (release) | `cargo test --workspace --release` | pass | `omore-punch`: 47 passed, `xtask`: 2 passed, 0 failed |
| Controle ASCII pur (`GEMINI.md` 2.2) | `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs` | pass | Aucun caractere non-ASCII (code sortie `1`) |
| Generation bundles & exports | `cargo run --package xtask --release -- bundle omore-punch --release` + `nm -D --defined-only "target/bundled/Omore Punch.clap"` | pass | `Omore Punch.clap`, `Omore Punch.vst3/Contents/Resources/moduleinfo.json` et exactement 4 symboles exportes (`clap_entry`, `GetPluginFactory`, `ModuleEntry`, `ModuleExit`) |

## Output Excerpts

```text
ASCII_CHECK=OK
```

```text
# cargo test --workspace (debug, assert_process_allocs)
test result: ok. 47 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 11.84s
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

```text
# cargo test --workspace --release
test result: ok. 47 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.94s
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

```text
Created a CLAP bundle at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.clap'
Created a VST3 bundle at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.vst3'
Generated VST3 moduleinfo at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.vst3/Contents/Resources/moduleinfo.json'
0000000000406b20 D clap_entry
00000000001ef0b0 T GetPluginFactory
00000000001ef1c0 T ModuleEntry
00000000001ef1d4 T ModuleExit
```

## Residual Risks

- La verification dynamique des regles Stacked Borrows / Tree Borrows sous Miri (`cargo +nightly miri test test_clap_`) n'a pas ete executee sur cette machine (absence de toolchain nightly) ; les tests natifs seuls ne detectent pas une regression de provenance.
- Les tests Windows (`x86_64-pc-windows-msvc`) n'ont pas ete executes localement (machine Linux) ; ils seront valides par la CI GitHub Actions sur la PR.

## Recommendation

Le correctif est pret pour commit et PR sur `fix/clap-pointer-provenance` : la cause racine de provenance est eliminee dans `clap_create_plugin()` et `clap_destroy()`, l'offset `0` est garanti a la compilation, et l'ensemble des controles CI locaux passe au vert. Un passage `cargo +nightly miri test test_clap_` reste recommande des qu'une toolchain nightly sera disponible.
