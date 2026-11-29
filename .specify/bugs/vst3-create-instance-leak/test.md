# Bug Verification: Liberation des vtables COM sur le chemin d'erreur de Factory::create_instance (F2)

- **Slug**: vst3-create-instance-leak
- **Tested**: 2026-11-29
- **Assessment**: ./assessment.md
- **Fix**: ./fix.md
- **Result**: verified

## Summary

La fuite memoire sur le chemin d'erreur de `mod vst3::Factory::create_instance()` (mesuree a `+123 200` octets / `+1 600` blocs sur 200 appels avant correctif) ne se reproduit plus : le bilan memoire net mesure sur 200 iterations avec allocateur global compteur est tombe a `0` octet et `0` bloc. La garde `#[cfg(test)] assert_eq!(self.__refcnt.load(Ordering::Acquire), 0, ...)` dans `Vst3GainReductionProxy::drop` et le test `test_vst3_create_instance_unsupported_iid_releases_proxy` verrouillent la non-regression en debug et en release, sans aucune regression sur la suite workspace ni sur les bundles VST3/CLAP.

## Checks Performed

| Check | Command / Action | Result | Notes |
|-------|------------------|--------|-------|
| Reproduction (post-fix) — bilan memoire 200 cycles | Mini-hote hors depot (`scratch/vst3-leak-check`, `--release --offline`, `Cargo.lock` identique) avec `#[global_allocator]` compteur sur `GetPluginFactory` -> `createInstance(valid_cid, unsupported_iid)` (200 iters apres 3 chauffes) | pass | `delta_bytes=0, delta_blocks=0` (contre `+123 200` octets / `+1 600` blocs avant correctif) ; idem `0/0` pour `unknown_cid` et `nominal_icomponent` |
| Nouveau test de non-regression (debug & release) | `test_vst3_create_instance_unsupported_iid_releases_proxy` + garde `self.__refcnt == 0` dans `Vst3GainReductionProxy::drop` | pass | Passe en debug et en release ; echouerait immediatement si la branche d'erreur revenait a `drop(proxy)` |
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
test result: ok. 47 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 11.85s
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

```text
# cargo test --workspace --release
test result: ok. 47 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.09s
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

```text
# Mini-hote hors depot (200 iterations, release, allocateur compteur)
vst3_create_instance_unsupported_iid (200 iters): delta_bytes=0, delta_blocks=0
vst3_create_instance_unknown_cid (200 iters): delta_bytes=0, delta_blocks=0
vst3_create_instance_nominal_icomponent (200 iters): delta_bytes=0, delta_blocks=0
ALL_MEMORY_LEAK_CHECKS=OK
```

```text
Created a CLAP bundle at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.clap'
Created a VST3 bundle at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.vst3'
Generated VST3 moduleinfo at '/home/tdavio/src/omore-punch/target/bundled/Omore Punch.vst3/Contents/Resources/moduleinfo.json'
0000000000406a60 D clap_entry
00000000001ef050 T GetPluginFactory
00000000001ef160 T ModuleEntry
00000000001ef174 T ModuleExit
```

## Residual Risks

- Les tests Windows (`x86_64-pc-windows-msvc`) n'ont pas ete executes localement (machine Linux) ; ils seront valides par la CI GitHub Actions sur la PR.
- Le comportement interne de `vst3-com` dans `IUnknown::release()` (`Box::from_raw(self as *const _ as *mut Self)`, constat F5 de l'audit) releve de la dependance amont et sort du perimetre de ce correctif.

## Recommendation

Clore le bug — verifie de bout en bout (y compris par mesure empirique a `0` octet / `0` bloc sur 200 cycles en release) et pret pour revue, commit et PR sur `fix/vst3-create-instance-leak`.
