# Bug Assessment: Fuite des vtables COM sur le chemin d'erreur de Factory::create_instance (F2)

- **Slug**: vst3-create-instance-leak
- **Created**: 2026-11-29
- **Source**: pasted text (audit `unsafe` / FFI sur `main` @ `425f835`, constat F2)
- **Verdict**: valid
- **Severity**: low

## Report (verbatim or summarized)

> ### F2 — Faible — Fuite memoire sur le chemin d'erreur de `createInstance`
> - **Ou :** `src/lib.rs:3716-3719` (`drop(proxy)`).
> - **Constat :** quand `query_interface` echoue (IID demande non implemente), le `Box<Vst3GainReductionProxy>` est detruit directement. Le `Drop` du proxy s'execute bien, donc le wrapper interne est correctement libere. En revanche, les 8 vtables allouees par instance par `allocate()` de vst3-com ne sont liberees que par `release()` (`iunknown_impl.rs:110`) : elles fuient.
> - **Mesure (section 5) :** 616 octets en 8 blocs par appel en echec, soit +123 200 octets et +1 600 blocs pour 200 appels. Le chemin normal ne fuit pas.
> - **Declencheur :** un hote qui demande, a la creation, un IID non supporte. C'est rare : les hotes demandent `IComponent` ou `FUnknown`.
> - **Piste :** dans la branche d'erreur, appliquer le meme motif que la branche de succes, `proxy.release(); std::mem::forget(proxy);`. Le compteur passe de 1 a 0 et vst3-com libere proprement les vtables, la structure et, via `Drop`, le wrapper interne.

## Symptom

Dans `mod vst3::Factory::create_instance()` (`src/lib.rs:3701-3720`), lorsque l'hote demande un `cid` valide mais un `iid` non implemente par `Vst3GainReductionProxy`, `proxy.query_interface(&*iid, obj)` retourne `kNoInterface` sans incrementer le compteur de references COM (`__refcnt` reste a `1`). La branche `else` detruit alors `proxy` directement par `drop(proxy)`.

Or `Vst3GainReductionProxy::allocate(...)` (genere par `#[VST3(...)]` dans `vst3-com`) alloue 8 vtables sur le tas via `Box::into_raw(Box::new(...))` et ne les libere que dans `IUnknown::release()` lorsque `__refcnt` passe de `1` a `0` (`iunknown_impl.rs:63-121`). En detruisant le `Box<Vst3GainReductionProxy>` directement par `drop(proxy)`, les 8 vtables (`616` octets / `8` blocs par appel) fuient definitivement.

Comportement attendu : sur echec de `query_interface`, la reference initiale de la factory doit etre liberee via `IUnknown::release()` (faisant passer `__refcnt` de `1` a `0`), afin que `vst3-com` libere les 8 vtables, execute `Vst3GainReductionProxy::drop()` (qui relache `self.inner`) et libere la structure `Vst3GainReductionProxy` avec un bilan memoire net de `0` octet / `0` bloc.

## Reproduction

1. Obtenir une `IPluginFactory` via `GetPluginFactory()`.
2. Appeler `factory.create_instance(&cid, &unsupported_iid, &mut obj)` avec le `cid` valide d'Omore Punch (`OmorePunch::PLATFORM_VST3_CLASS_ID`) et un `IID` arbitraire non supporte.
3. Observer :
   - La fonction retourne `kNoInterface` et `*obj == null`,
   - `Vst3GainReductionProxy::drop()` s'execute alors que `self.__refcnt == 1` (signe que `IUnknown::release()` n'a jamais ete appele),
   - Avec un allocateur comptant les octets/blocs vivants sur 200 appels en mode release, le bilan memoire net augmente de `+123 200` octets (`+1 600` blocs), soit `616` octets / `8` blocs par appel.

## Suspected Code Paths

- `src/lib.rs:3701-3720` — `Factory::create_instance()` : detient `proxy: Box<Vst3GainReductionProxy>` ; en cas de succes appelle `proxy.release(); std::mem::forget(proxy);`, mais en cas d'echec appelle `drop(proxy);` au lieu de `release()`.
- `src/lib.rs:3289-3299` — `impl Drop for Vst3GainReductionProxy` : libere `self.inner` via `(*self.inner).release()`, mais ne libere pas (et ne doit pas liberer manuellement) les 8 vtables privees gerees par `vst3-com`.
- `vst3-sys` (`com/macros/support/src/co_class/iunknown_impl.rs:63-121`, `com_struct_impl.rs:108-135`) — `allocate()` initialise `__refcnt = AtomicU32::new(1)` et 8 pointeurs de vtables sur le tas ; seule `IUnknown::release()` (quand `old_count == 1`) execute `gen_vptr_drops` puis `drop(Box::from_raw(self))`.

## Root Cause Hypothesis

`Vst3GainReductionProxy::allocate()` retourne un `Box<Vst3GainReductionProxy>` (choix d'API de `vst3-com`) dont la liberation complete exige de passer par `IUnknown::release()` et non par `Drop` direct du `Box`. La branche d'erreur de `Factory::create_instance()` a utilise `drop(proxy)` en supposant que le `Drop` de Rust suffisait, ce qui court-circuite `gen_vptr_drops` dans `IUnknown::release()` et laisse fuir les 8 vtables allouees par instance (confiance : **high**).

## Proposed Remediation

**Preferred**:
1. Dans `mod vst3::Factory::create_instance()` (`src/lib.rs:3701-3720`), convertir immediatement le `Box` retourne par `allocate()` en pointeur brut avant `query_interface` et `release`, puis relacher la reference initiale de la factory dans les deux branches via `(*proxy_ptr).release()` :
   ```rust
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
   **Pourquoi `Box::into_raw` plutot que `proxy.release(); std::mem::forget(proxy);` sur le chemin d'erreur :** lorsque `query_interface` echoue (`__refcnt == 1`), `release()` libere immediatement l'allocation du `Box<Vst3GainReductionProxy>` via `Box::from_raw(self)`. Passer ensuite `proxy` par valeur a `std::mem::forget(proxy)` transmettrait un `Box<T>` deja libere (dangling `Box`, violation de l'invariant de validite/dereferenceabilite de `Box<T>` en Rust). Passer par `Box::into_raw` d'emblee (comme deja fait pour `inner` ligne 3696 et `GetPluginFactory` ligne 3750) transfere immediatement la propriete au comptage COM et evite tout `Box` dangling ou aliasing superflu sur les deux branches.
2. Dans `impl Drop for Vst3GainReductionProxy` (`src/lib.rs:3289-3299`), ajouter une assertion de test (`#[cfg(test)]`) verifiant `self.__refcnt.load(Ordering::Acquire) == 0` afin de garantir que toute destruction passe bien par `IUnknown::release()` (et detecter immediatement toute regression vers `drop(proxy)` aussi bien en debug qu'en `--release`).

**Alternatives**:
- Ecrire `proxy.release(); std::mem::forget(proxy);` dans la branche `else` : corrige la fuite des 8 vtables, mais deplace un `Box` deja desalloue dans `std::mem::forget(proxy)`, introduisant un comportement indefini formel inutile sur le chemin d'erreur.

**Files likely to change**:
- `src/lib.rs` (`mod vst3::Factory::create_instance`, `impl Drop for Vst3GainReductionProxy`, et nouveau test unitaire dans `mod tests`)
- `CHANGELOG.md` (entree `Corrigé` sous `## [Unreleased]`)

**Tests to add or update**:
- Ajouter un test unitaire `tests::test_vst3_create_instance_unsupported_iid_releases_proxy` appelant `factory.create_instance(&cid, &unsupported_iid, &mut raw)` (ainsi qu'un `cid` inconnu et un `iid` valide de controle) et verifiant :
  - retour `kNoInterface`, `*obj == null`, `take_test_vst3_telemetry().is_none()`,
  - absence de panique sur l'assertion `self.__refcnt == 0` dans `Vst3GainReductionProxy::drop` (qui echouerait immediatement avec l'ancien `drop(proxy)`),
  - execution repetee (ex. 32 iterations) sans erreur ni regression sur le chemin nominal (`IComponent`).
- En complement lors de `/speckit-bug-test`, confirmer empiriquement avec un mini-hote jetable hors depot a allocateur compteur (200 iterations en release, puis supprime) que le bilan memoire net tombe a `0` octet / `0` bloc.

## Risks & Considerations

- **Comportement sur le chemin nominal :** strictement identique (`query_interface` monte `__refcnt` a `2`, `(*proxy_ptr).release()` le ramene a `1`, l'hote detient la reference unique).
- **Couplage a `__refcnt` en `#[cfg(test)]` :** le nom `__refcnt` est genere par la macro `#[VST3]` de `vst3-sys` (epingle dans `Cargo.lock`). La garde etant limitee a `#[cfg(test)]`, aucun impact sur le binaire de production ; si une future mise a jour de `vst3-sys` renommait ce champ, cela produirait une erreur de compilation immediate en test plutot qu'une regression silencieuse.
- **Contrainte 100 % ASCII & temps reel (`GEMINI.md`) :** `create_instance` s'execute hors thread audio ; tout ajout dans `src/lib.rs` doit rester en anglais ASCII pur.

## Open Questions

- Aucune ambiguite : le correctif est localise a `Factory::create_instance()` et ne modifie aucune interface publique ni compatibilite DAW.
