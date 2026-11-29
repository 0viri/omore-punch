# Bug Fix: Provenance complete du pointeur CLAP remis a l'hote (F1)

- **Slug**: clap-pointer-provenance
- **Fixed**: 2026-11-29
- **Assessment**: ./assessment.md
- **Status**: applied

## Summary

Dans `mod clap::clap_create_plugin()` (`src/lib.rs`), le retour du pointeur `*const clap_plugin` a ete remplace par un cast direct depuis `Box::into_raw(boxed) as *const clap_plugin` afin de preserver la provenance complete de l'allocation `ClapGainReductionBox` pour tous les callbacks et `Box::from_raw`. Par coherence (suite a revue), `clap_destroy()` relaie egalement `plugin` directement a `inner_destroy` avant `drop(Box::from_raw(...))` au lieu de passer `&boxed.plugin`. L'invariant `offset_of!(ClapGainReductionBox, plugin) == 0` est verrouille a la compilation, accompagne d'un test de cycle de vie CLAP (cible Miri regroupant tous les callbacks) et d'une entree `CHANGELOG.md`.

## Changes

| File | Change | Notes |
|------|--------|-------|
| `src/lib.rs` | modified | Ajout de `const _: () = assert!(std::mem::offset_of!(ClapGainReductionBox, plugin) == 0);` (ligne 2941), alignement de `clap_destroy()` pour appeler `inner_destroy(plugin)` avant `drop(Box::from_raw(...))` (lignes 3023-3035), remplacement de `&(*Box::into_raw(boxed)).plugin` par `Box::into_raw(boxed) as *const clap_plugin` (lignes 3168-3170), et ajout du test `tests::test_clap_proxy_lifecycle_callbacks` (ligne 9974) |
| `CHANGELOG.md` | modified | Ajout d'une entree `Corrigé` sous `## [Unreleased]` pour `clap-pointer-provenance` |

## Diff Highlights

```rust
    #[repr(C)]
    struct ClapGainReductionBox {
        // Must remain the first field so `*const clap_plugin` casts cleanly to `*mut Self`.
        plugin: clap_plugin,
        ...
        telemetry: Arc<MeterTelemetry>,
    }

    const _: () = assert!(std::mem::offset_of!(ClapGainReductionBox, plugin) == 0);
```

```rust
    unsafe extern "C" fn clap_destroy(plugin: *const clap_plugin) {
        if plugin.is_null() {
            return;
        }
        // Forward the full-provenance `plugin` pointer to `inner_destroy` before
        // reclaiming exclusive ownership with `Box::from_raw`, matching all other
        // proxy callbacks and avoiding an active `Unique` borrow during `inner_destroy`.
        let inner_destroy = (*(plugin as *const ClapGainReductionBox)).inner_destroy;
        if let Some(destroy) = inner_destroy {
            destroy(plugin);
        }
        drop(Box::from_raw(plugin as *mut ClapGainReductionBox));
    }
```

```rust
        // Cast directly from Box::into_raw so the returned pointer preserves full
        // allocation provenance across ClapGainReductionBox for callbacks and Box::from_raw.
        Box::into_raw(boxed) as *const clap_plugin
```

## Tests Added or Updated

- `src/lib.rs::tests::test_clap_proxy_lifecycle_callbacks` — exerce en un seul test l'ensemble des 9 points de reconstruction de `ClapGainReductionBox` depuis `plugin` (`test_telemetry`, `clap.gain-adjustment-metering/0`, `clap.state` `save`/`load` + rescan, `activate`, `start_processing`, `reset`, `stop_processing`, `deactivate`, `destroy`). En execution native, ce test ne detecte pas un retour du bug de provenance (les adresses numeriques etant identiques) ; il sert de cible unifiee pour `cargo +nightly miri test test_clap_proxy_lifecycle_callbacks` et verifie l'absence de regression fonctionnelle dans `clap_destroy`.

## Local Verification

- Commands run:
  - `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs` -> exit `1` (aucun caractere non-ASCII)
  - `cargo test --workspace` (debug, `assert_process_allocs` actif) -> `47 passed` (`omore-punch`) + `2 passed` (`xtask`), `0 failed`
  - `cargo test --workspace --release` -> `47 passed` (`omore-punch`) + `2 passed` (`xtask`), `0 failed`
  - `cargo run --package xtask --release -- bundle omore-punch --release` -> bundles VST3 (`moduleinfo.json`) et CLAP generes
- Manual checks: verification statique que plus aucun site de `mod clap` ne derive un `*const clap_plugin` a partir de `&(...).plugin`.

## Deviations from Assessment

- **Alignement de `clap_destroy()` (`src/lib.rs:3023-3035`) :** en complement de la remediation proposee dans `./assessment.md`, `clap_destroy()` a ete aligne sur les autres callbacks pour transmettre `plugin` (provenance complete) a `inner_destroy` avant `drop(Box::from_raw(...))`, eliminant le dernier passage par `&boxed.plugin` et evitant de detenir un `Box` (`Unique`) actif pendant l'appel a `inner_destroy`.
- **Pas de verification runtime redondante de layout :** l'invariant `offset_of!(ClapGainReductionBox, plugin) == 0` etant deja garanti a la compilation par `const _: () = assert!(...);`, aucun helper `#[cfg(test)]` supplementaire de verification d'offset/alignement n'a ete conserve.

## Follow-ups

- Executer `/speckit-bug-test slug=clap-pointer-provenance` (mis a jour dans `./test.md`).
- Si une toolchain nightly + Miri est installee ulterieurement, confirmer dynamiquement avec `cargo +nightly miri test test_clap_`.
