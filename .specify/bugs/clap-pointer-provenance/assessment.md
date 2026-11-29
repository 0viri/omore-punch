# Bug Assessment: Provenance reduite du pointeur CLAP remis a l'hote (F1)

- **Slug**: clap-pointer-provenance
- **Created**: 2026-11-29
- **Source**: pasted text (audit `unsafe` / FFI sur `main` @ `425f835`, constat F1)
- **Verdict**: valid
- **Severity**: medium

## Report (verbatim or summarized)

> ### F1 — Moyen — Comportement indefini formel : provenance du pointeur CLAP
> - **Ou :** `src/lib.rs:3162` (`&(*Box::into_raw(boxed)).plugin`), puis `src/lib.rs:2948`, `2956`, `2967`, `2986`, `3025`, `3035`, `3046`, `3057`, `3079`.
> - **Constat :** le pointeur remis a l'hote est derive d'une **reference partagee vers le seul premier champ** (`plugin`). Tous les callbacks le reconvertissent ensuite en pointeur vers la structure entiere (`&*(plugin as *const ClapGainReductionBox)`), et `clap_destroy` libere la memoire a travers lui (`Box::from_raw`, ligne 3025).
> - **Pourquoi c'est un comportement indefini :**
>   - Sous Stacked Borrows, ce pointeur n'a de droits que sur les octets de `clap_plugin` : acceder aux champs suivants (`host`, `inner_*`, `inner_state`, `telemetry`) est indefini.
>   - Sous Stacked Borrows comme sous Tree Borrows, desallouer ou ecrire a travers un pointeur issu d'une reference `&` est indefini.
> - **Piste :** renvoyer `Box::into_raw(boxed) as *const clap_plugin`, ce qui conserve la provenance sur toute l'allocation. C'est valide puisque la structure est `#[repr(C)]` avec `plugin` au decalage 0. Optionnellement, verrouiller cet invariant par `const _: () = assert!(std::mem::offset_of!(ClapGainReductionBox, plugin) == 0);`. Le helper de test `clap::test_telemetry` utilise le meme motif.

## Symptom

Dans `mod clap::clap_create_plugin()` (`src/lib.rs:3162`), le pointeur `*const clap_plugin` renvoye a l'hote CLAP est construit par `&(*Box::into_raw(boxed)).plugin`, ce qui cree une reference partagee `&clap_plugin` limitee au premier champ puis la coerce en pointeur brut. Or tous les callbacks du proxy CLAP (ainsi que `clap::test_telemetry`) reconvertissent ce pointeur vers l'allocation complete `ClapGainReductionBox` pour lire les champs situes apres `plugin`, modifier les atomiques (`inner_state`, `rescanning_state`) et finalement liberer le `Box` dans `clap_destroy` via `Box::from_raw(plugin as *mut ClapGainReductionBox)`.

Comportement attendu : le pointeur renvoye a l'hote doit provenir directement du pointeur brut de l'allocation complete (`Box::into_raw(boxed) as *const clap_plugin`) sans passer par une reference `&` de sous-champ, afin de preserver la provenance et les droits de lecture/ecriture/desallocation sur l'ensemble de `ClapGainReductionBox` sous Stacked Borrows et Tree Borrows.

## Reproduction

1. Inspection statique de `src/lib.rs:3132-3163` : `boxed: Box<ClapGainReductionBox>` est converti via `&(*Box::into_raw(boxed)).plugin`, ce qui restreint immediatement la provenance au sous-objet `clap_plugin` en lecture seule (`SharedReadOnly`).
2. Tout appel suivant a `clap_gain_adjustment_get`, `clap_get_extension` (avec `clap.state`, qui ecrit dans `inner_state`), `clap_state_load` (qui ecrit dans `rescanning_state`), `clap_deactivate`, `clap_stop_processing`, `clap_reset`, `clap::test_telemetry`, et surtout `clap_destroy` (`Box::from_raw`, ligne 3025) dereference ou desalloue en dehors de la provenance autorisee.
3. Verification dynamique sous Miri (non executable sur cet hote, seule la toolchain `stable-x86_64-unknown-linux-gnu` `1.99.0` est installee) : `cargo +nightly miri test test_clap_` signalerait immediatement la violation d'aliasing/provenance lors du premier callback ou de `clap_destroy`.

## Suspected Code Paths

- `src/lib.rs:2924-2939` — Definition de `#[repr(C)] struct ClapGainReductionBox` : le commentaire indique que `plugin: clap_plugin` doit rester le premier champ, mais aucun `assert!` de compilation ne verrouille `offset_of!(ClapGainReductionBox, plugin) == 0`.
- `src/lib.rs:3162` — `clap_create_plugin()` : `&(*Box::into_raw(boxed)).plugin` detruit la provenance complete du `Box` en passant par une reference partagee sur le seul champ `plugin`.
- `src/lib.rs:2947-2950` — `clap::test_telemetry()` : reconvertit `plugin` en `&ClapGainReductionBox` et lit `boxed.telemetry`.
- `src/lib.rs:2956`, `2967`, `2986`, `3035`, `3046`, `3057`, `3079` — Callbacks CLAP du proxy (`clap_gain_adjustment_get`, `clap_state_save`, `clap_state_load`, `clap_deactivate`, `clap_stop_processing`, `clap_reset`, `clap_get_extension`) qui reconvertissent `plugin` en `&ClapGainReductionBox` et lisent/modifient les champs situes apres `plugin`.
- `src/lib.rs:3025` — `clap_destroy()` : `Box::from_raw(plugin as *mut ClapGainReductionBox)` exige une provenance complete et mutable issue de `Box::into_raw`.

## Root Cause Hypothesis

Lors de l'ecriture du proxy CLAP (`007-gain-reduction-metering`), le retour de `clap_create_plugin()` a ete ecrit `&(*Box::into_raw(boxed)).plugin` pour obtenir un `*const clap_plugin` sans cast explicite. En Rust, prendre une reference `&` sur un champ d'un pointeur issu de `Box::into_raw` retagge le pointeur avec une provenance partagee en lecture seule bornee aux octets de ce champ, ce qui rend formellement indefinis les casts vers la structure englobante et la desallocation par `Box::from_raw` (confiance : **high**).

## Proposed Remediation

**Preferred**:
1. Dans `mod clap::clap_create_plugin()` (`src/lib.rs:3162`), remplacer `&(*Box::into_raw(boxed)).plugin` par :
   ```rust
   Box::into_raw(boxed) as *const clap_plugin
   ```
   Le pointeur brut conserve ainsi la provenance `SharedReadWrite` sur l'integralite de l'allocation `ClapGainReductionBox`, sans creation de reference intermediaire, ce qui valide tous les casts en aval (`&*(plugin as *const ClapGainReductionBox)` y compris `clap::test_telemetry`, les ecritures atomiques sur `inner_state`/`rescanning_state`, ainsi que `Box::from_raw(plugin as *mut ClapGainReductionBox)` dans `clap_destroy`).
2. Juste apres la definition de `ClapGainReductionBox` (`src/lib.rs:2939`), verrouiller l'invariant de disposition memoire a la compilation :
   ```rust
   const _: () = assert!(std::mem::offset_of!(ClapGainReductionBox, plugin) == 0);
   ```
   (`std::mem::offset_of!` est stable depuis Rust 1.77 ; la toolchain du projet est `rustc 1.99.0`).

**Alternatives**:
- Utiliser `Box::into_raw(boxed).cast::<clap_plugin>().cast_const()` au lieu de `as *const clap_plugin` : strictement equivalent a l'execution et pour la provenance ; `as *const clap_plugin` reste coherent avec le style deja utilise dans tout `mod clap`.
- Exposer `plugin_data` pour pointer sur `ClapGainReductionBox` au lieu d'encapsuler `clap_plugin` en premier champ : inutilement invasif car `nih-plug` exige que `plugin_data` contienne son propre `Arc<ClapWrapper<OmorePunch>>`.

**Files likely to change**:
- `src/lib.rs` (`mod clap` : assertion `offset_of!` + ligne 3162 ; `mod tests` : ajout d'un test ciblant la disposition/alignement et le cycle de vie complet du proxy CLAP)
- `CHANGELOG.md` (entree `Corrigé` sous `## [Unreleased]`)

**Tests to add or update**:
- Ajouter un test unitaire dans `mod tests` (`test_clap_proxy_box_layout_and_lifecycle`) verifiant via `clap_entry` :
  - l'invariant de layout (`offset_of!(ClapGainReductionBox, plugin) == 0`) et l'alignement du pointeur retourne par `create_plugin` sur `align_of::<ClapGainReductionBox>()`,
  - l'enchainement complet de tous les chemins qui reconstruisent `ClapGainReductionBox` depuis `plugin` (`test_telemetry`, `get_extension` sur `clap.gain-adjustment-metering/0` et `clap.state`, `gain_adjustment.get`, `activate`, `start_processing`, `reset`, `stop_processing`, `deactivate`, `destroy`) sans erreur ni allocation indesirable en debug.
- Verifier que les tests CLAP existants (`test_clap_gain_adjustment_metering_abi_and_closed_ui`, `test_clap_wrapper_state_roundtrip_and_host_sync`, `test_clap_sample_accurate_automation_rt_safe`) passent en debug (`assert_process_allocs`) et en release.

## Risks & Considerations

- **Compatibilite ABI / comportement observable :** aucun changement d'adresse, de taille ou de comportement fonctionnel ; l'adresse de `boxed` et de `boxed.plugin` sont identiques puisque `#[repr(C)]` place `plugin` a l'offset `0`.
- **Contrainte 100 % ASCII & temps reel (`GEMINI.md`) :** tout code et commentaire ajoute dans `src/lib.rs` doit rester en anglais ASCII pur ; `clap_create_plugin` et `clap_destroy` ne s'executent pas sur le thread audio, et aucun chemin audio n'est modifie.
- **Validation Miri :** l'hote courant ne dispose pas d'une toolchain nightly/Miri ; la correction elimine l'origine exacte du comportement indefini par construction, mais une verification Miri ulterieure (`cargo +nightly miri test test_clap_`) restera un controle complementaire utile si une toolchain nightly est installee.

## Open Questions

- Aucune ambiguite : le correctif est localise, sans impact sur l'API ni sur la compatibilite des sessions DAW.
