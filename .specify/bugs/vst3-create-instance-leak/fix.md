# Bug Fix: Liberation des vtables COM sur le chemin d'erreur de Factory::create_instance (F2)

- **Slug**: vst3-create-instance-leak
- **Fixed**: 2026-11-29
- **Assessment**: ./assessment.md
- **Status**: applied

## Summary

Dans `mod vst3::Factory::create_instance()` (`src/lib.rs`), le `Box<Vst3GainReductionProxy>` retourne par `Vst3GainReductionProxy::allocate(...)` est desormais converti immediatement en pointeur brut via `Box::into_raw`, puis sa reference initiale de factory est liberee systematiquement via `(*proxy_ptr).release()` dans les deux branches (succes et echec de `query_interface`). Lorsqu'un hote demande un `IID` non supporte, `__refcnt` passe ainsi de `1` a `0` dans `IUnknown::release()`, liberant les 8 vtables `vst3-com`, le wrapper interne et la structure proxy sans laisser de `Box` dangling sur la pile.

## Changes

| File | Change | Notes |
|------|--------|-------|
| `src/lib.rs` | modified | Ajout de la garde `#[cfg(test)] assert_eq!(self.__refcnt.load(Ordering::Acquire), 0, ...)` dans `impl Drop for Vst3GainReductionProxy` (lignes 3289-3305), remplacement de `drop(proxy)` / `std::mem::forget(proxy)` par `Box::into_raw` + `(*proxy_ptr).release()` dans `Factory::create_instance()` (lignes 3707-3727), et ajout du test `tests::test_vst3_create_instance_unsupported_iid_releases_proxy` (lignes 9968-10040) |
| `CHANGELOG.md` | modified | Ajout d'une entree `Corrigé` sous `## [Unreleased]` pour `vst3-create-instance-leak` |

## Diff Highlights

```rust
    impl Drop for Vst3GainReductionProxy {
        fn drop(&mut self) {
            #[cfg(test)]
            assert_eq!(
                self.__refcnt.load(Ordering::Acquire),
                0,
                "Vst3GainReductionProxy dropped directly without IUnknown::release(); vst3-com vtables would leak"
            );
            self.clear_component_handler();
            ...
        }
    }
```

```rust
            // Transfer Box ownership to COM refcounting immediately so release() can
            // drop both the 8 vst3-com vtables and the proxy cleanly on error without
            // leaving a dangling Box on the stack.
            let proxy_ptr = Box::into_raw(Vst3GainReductionProxy::allocate(
                inner,
                telemetry,
                Mutex::new(None),
                AtomicBool::new(false),
            ));
            let result = (*proxy_ptr).query_interface(&*iid, obj);
            (*proxy_ptr).release();
            if result == kResultOk {
                #[cfg(test)]
                TEST_LAST_VST3_TELEMETRY.with(|slot| {
                    *slot.borrow_mut() = Some(test_telemetry);
                });
                kResultOk
            } else {
                *obj = std::ptr::null_mut();
                result
            }
```

## Tests Added or Updated

- `src/lib.rs::tests::test_vst3_create_instance_unsupported_iid_releases_proxy` — verifie les gardes d'arguments nuls (`kInvalidArgument`), un `CID` inconnu (`kNoInterface`), 32 appels repetes avec `CID` valide et `IID` non supporte (`kNoInterface`, `*obj == null`, `take_test_vst3_telemetry().is_none()`, et destruction via `IUnknown::release()` verifiee par `self.__refcnt == 0` dans `Drop`), ainsi que le chemin nominal `IComponent` + `IGainReductionInfo`.

## Local Verification

- Commands run:
  - `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs` -> exit `1` (aucun caractere non-ASCII)
  - `cargo test test_vst3_` -> `ok. 3 passed; 0 failed` (debug, `assert_process_allocs` actif)
- Manual checks: la garde `#[cfg(test)] assert_eq!(self.__refcnt.load(Ordering::Acquire), 0, ...)` dans `Vst3GainReductionProxy::drop` verifie sur tous les tests VST3 (y compris le nouveau test sur `IID` non supporte) qu'aucune instance ne court-circuite `IUnknown::release()`.

## Deviations from Assessment

Aucune deviation par rapport a la remediation preferee dans `./assessment.md`.

## Follow-ups

- Executer `/speckit-bug-test slug=vst3-create-instance-leak` : suite complete debug/release, bundling `xtask` et mesure empirique sur 200 appels en echec d'`IID` via un mini-hote jetable a allocateur compteur (bilan net attendu : `0` octet, `0` bloc).
