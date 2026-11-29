# Audit `unsafe` / FFI des proxys VST3 et CLAP — Omore Punch

- **Date :** 2026-11-29
- **Révision auditée :** `main` @ `425f835` (version `0.4.1-dev`)
- **Dépendances confrontées :** `nih_plug` @ `de421011` et `vst3-sys` / `vst3-com` @ `b3ff4d77` (branche `fix/drop-box-from-raw`), toutes deux épinglées par `Cargo.lock`
- **Nature :** audit en lecture seule. Aucun fichier du dépôt n'a été modifié ; les contrôles dynamiques ont tourné dans un crate jetable hors dépôt.
- **Périmètre :** `mod clap` (`src/lib.rs:2876-3198`), `mod vst3` (`src/lib.rs:3199-3791`) et la remise de télémétrie par thread-local (`src/lib.rs:1443-1450`, `1520`).

> Ce rapport ne contient que des constats. F1 et F2 sont des défauts dans du code livré : leur correction passe par `/speckit-bug-assess` (section 7 de `GEMINI.md`). Les autres points relèvent du refactor, de la documentation ou de la dépendance.
>
> **Suivi (2026-11-29) :** tous les points locaux ont été traités sur `main` — **F1** (PR #29, `b8263e9`), **F2** (PR #30, `a2a864f`) et **F3 / F4 / F6** (PR #31, `80b4a3c`). Seul **F5** relève de la dépendance amont `vst3-com`. Le corps du rapport ci-dessous est conservé intact tel qu'audité sur `425f835`.

---

## 1. Verdict

**Le cycle de vie des deux proxys est correct en usage normal.** Ni fuite, ni double libération, ni use-after-free observés sur 200 cycles de création et destruction VST3 et CLAP. Le comptage de références COM est juste, les délégations sont complètes et les contrats de thread des specs sont respectés.

Deux défauts sont relevés :

- **F1 (moyen)** : un comportement indéfini formel côté CLAP, lié à la provenance du pointeur remis à l'hôte. Il n'a aucun effet observable aujourd'hui et se corrige en une ligne.
- **F2 (faible)** : une fuite mémoire sur un chemin d'erreur rare de `createInstance` côté VST3, mesurée à 616 octets par appel.

S'y ajoutent quatre points de moindre importance (F3 à F6).

---

## 2. Méthode

| Contrôle | Résultat |
|---|---|
| Lecture des 91 occurrences d'`unsafe` des proxys, confrontée aux sources de nih-plug et vst3-com | Voir sections 3 et 4 |
| `cargo test --workspace` en debug (garde-fou `assert_no_alloc` actif) | 46 + 2 tests verts |
| Mini-hôte jetable (build release + allocateur comptant les octets vivants) qui appelle les vrais points d'entrée exportés `GetPluginFactory` et `clap_entry` par leurs vtables, 200 cycles par scénario | Section 5 |
| `nm -D --defined-only` sur les bundles `target/bundled/` | Exactement `clap_entry`, `GetPluginFactory`, `ModuleEntry`, `ModuleExit` |

**Non réalisé :**

- **Miri et ASan** : il faut une toolchain nightly, absente de la machine (son installation serait un téléchargement, hors périmètre lecture seule).
- **`clap-validator` et `validator` du SDK VST3** : non installés.
- **Windows** : machine Linux uniquement, donc les points spécifiques à Windows sont vérifiés par lecture seulement.

---

## 3. Constats de conformité

### 3.1 Proxy CLAP

| Point | Constat |
|---|---|
| Propriété du wrapper nih-plug | `ClapWrapper::new` renvoie un `Arc` (strong = 1) dont `plugin_data` est déjà `Arc::as_ptr`. `std::mem::forget(wrapper)` (`src/lib.rs:3160`) transfère ce compte ; le `destroy` de nih-plug fait `Arc::from_raw(plugin_data)` et vérifie `strong_count == 1` (`nih_plug/src/wrapper/clap/wrapper.rs:1862-1868`). Correct. |
| Copie de `clap_plugin` | nih-plug ne réutilise jamais sa propre structure `clap_plugin` après construction (seule écriture : `plugin_data`, `wrapper.rs:697`). Tous ses callbacks retrouvent le wrapper via `plugin_data`, donc la copie du proxy est la seule utilisée par l'hôte. Correct. |
| Fonctions surchargées | `destroy`, `deactivate`, `stop_processing`, `reset`, `get_extension`. Les autres sont transmises telles quelles. |
| Contrats de thread | `reset` et `stop_processing` `[audio-thread]` : uniquement des écritures atomiques. `get_extension` `[thread-safe]` : `AtomicPtr` Release/Acquire. `state.load` `[main-thread]` appelle `clap_host_params.rescan` `[main-thread]`. `gain-adjustment-metering.get` `[audio-thread]` : lecture atomique. |
| Layouts ABI | `ClapPluginState`, `ClapHostParams` et `ClapPluginGainAdjustmentMetering` correspondent à l'ABI C : pointeurs de fonction nullables via `Option`, `bool`, drapeaux `u32`, `clap_id` = `u32`. L'extension gain-adjustment n'existe pas dans `clap-sys` 0.5 : la définition locale correspond au header draft `clap.gain-adjustment-metering/0` (à confronter une fois au header CLAP officiel). |
| Couverture du hook d'état | nih-plug expose `audio-ports`, `audio-ports-config`, `gui`, `latency`, `note-ports`, `params`, `remote-controls`, `render`, `state`, `tail`, `voice-info`, mais pas `state-context` : tout chargement d'état par l'hôte passe donc par `clap_state_load`. |
| `rescan` après chargement | Justifié : nih-plug ne demande un rescan qu'après un chargement initié par l'UI (`set_state_object_from_gui`, `wrapper.rs:1694-1733`), ce que confirmait déjà `specs/008-reaper-presets/research.md`. La garde de réentrance `rescanning_state` est correcte. |
| Entrées invalides | Tous les points d'entrée testent les pointeurs nuls ; un identifiant de plugin inconnu renvoie `null` (vérifié dynamiquement). |
| Entrée du module | `init` est idempotent (`setup_logger` ignore une deuxième initialisation via `build_global().is_ok()`), `deinit` ne fait rien. Sûr même si l'hôte appelle `init` plusieurs fois. |

### 3.2 Proxy VST3

| Point | Constat |
|---|---|
| Couverture des interfaces | Le proxy implémente les 7 interfaces du `Wrapper` nih-plug (`IComponent`, `IEditController`, `IAudioProcessor`, `IMidiMapping`, `INoteExpressionController`, `IProcessContextRequirements`, `IUnitInfo`) plus `IGainReductionInfo`. Toutes les méthodes délèguent 1:1, arguments dans l'ordre. L'ambiguïté `set_state` / `get_state` entre `IComponent` et `IEditController` est levée par la syntaxe pleinement qualifiée. |
| Comptage de références | Dans vst3-com, le compteur est un `AtomicU32` initialisé à 1, avec `AddRef`/`Release` en `AcqRel` (`com_struct_impl.rs:111`, `iunknown_impl.rs:44`, `128`). Dans `create_instance` : `allocate` (1) → `query_interface` (2) → `release` (1) → `forget`, donc l'hôte détient exactement une référence. Le `Drop` du proxy libère le wrapper interne (1 → 0). Correct. |
| CID inconnu | Renvoie `kNoInterface` avant toute allocation (vérifié dynamiquement). Arguments nuls refusés avec `kInvalidArgument`. |
| IID `IGainReductionInfo` | `8E3C292C-9592-4F9D-B259-0B1E100E4198`, conforme à la valeur PreSonus (`0x8E3C292C, 0x95924F9D, 0xB2590B1E, 0x100E4198`). La macro `com_interface` génère l'ordre d'octets COM sous `target_os = "windows"` (permutation des trois premiers groupes, `iid.rs:70-104`). Interrogation et appel vérifiés dynamiquement sous Linux ; ordre Windows vérifié par lecture. |
| `component_handler` | Le `Mutex` n'est pris que depuis `setComponentHandler`, `setState`, `terminate` et `Drop`, tous sur le thread UI. Le verrou est relâché avant `restartComponent`, ce qui évite tout interblocage si l'hôte rappelle le plugin. La garde `restarting_params` empêche la récursion. |
| `restartComponent` après `setState` | Justifié : nih-plug ne le déclenche qu'après un chargement initié par l'UI (`inner.rs:479-523`). |
| Exports | `GetPluginFactory` (`extern "system"`), `ModuleEntry`/`ModuleExit` (Linux), `InitDll`/`ExitDll` (Windows), `bundleEntry`/`bundleExit` (macOS) : mêmes signatures et ABI que la macro `nih_export_vst3!` de nih-plug. |
| Factory | Une nouvelle factory par appel à `GetPluginFactory`, libérée au `release` de l'hôte (vérifié dynamiquement). |

### 3.3 Panics à travers la frontière FFI

Avec rustc 1.99, une panique qui sortirait d'une fonction `extern "C"` ou `extern "system"` provoque un abort (pas de comportement indéfini). Le code des proxys ne contient aucun chemin de panique propre ; l'empoisonnement du `Mutex` est géré par `if let Ok(...)`.

---

## 4. Points relevés

### F1 — Moyen — Comportement indéfini formel : provenance du pointeur CLAP

- **Où :** `src/lib.rs:3162` (`&(*Box::into_raw(boxed)).plugin`), puis `src/lib.rs:2948`, `2956`, `2967`, `2986`, `3025`, `3035`, `3046`, `3057`, `3079`.
- **Constat :** le pointeur remis à l'hôte est dérivé d'une **référence partagée vers le seul premier champ** (`plugin`). Tous les callbacks le reconvertissent ensuite en pointeur vers la structure entière (`&*(plugin as *const ClapGainReductionBox)`), et `clap_destroy` libère la mémoire à travers lui (`Box::from_raw`, ligne 3025).
- **Pourquoi c'est un comportement indéfini :**
  - Sous Stacked Borrows, ce pointeur n'a de droits que sur les octets de `clap_plugin` : accéder aux champs suivants (`host`, `inner_*`, `inner_state`, `telemetry`) est indéfini.
  - Sous Stacked Borrows comme sous Tree Borrows, désallouer ou écrire à travers un pointeur issu d'une référence `&` est indéfini.
- **Impact actuel :** aucun effet observable. L'adresse est la même et le pointeur transite par l'hôte C, donc le compilateur ne peut pas exploiter ce comportement aujourd'hui. Miri le signalerait, et rien ne garantit qu'une future version du compilateur ne l'exploitera pas.
- **Piste :** renvoyer `Box::into_raw(boxed) as *const clap_plugin`, ce qui conserve la provenance sur toute l'allocation. C'est valide puisque la structure est `#[repr(C)]` avec `plugin` au décalage 0. Optionnellement, verrouiller cet invariant par `const _: () = assert!(std::mem::offset_of!(ClapGainReductionBox, plugin) == 0);`. Le helper de test `clap::test_telemetry` utilise le même motif.
- **Vérification proposée :** `cargo +nightly miri test test_clap_` (nih-plug désactive déjà son assembleur FTZ sous `cfg(miri)`).

### F2 — Faible — Fuite mémoire sur le chemin d'erreur de `createInstance`

- **Où :** `src/lib.rs:3716-3719` (`drop(proxy)`).
- **Constat :** quand `query_interface` échoue (IID demandé non implémenté), le `Box<Vst3GainReductionProxy>` est détruit directement. Le `Drop` du proxy s'exécute bien, donc le wrapper interne est correctement libéré. En revanche, les 8 vtables allouées par instance par `allocate()` de vst3-com ne sont libérées que par `release()` (`iunknown_impl.rs:110`) : elles fuient.
- **Mesuré (section 5) :** 616 octets en 8 blocs par appel en échec, soit +123 200 octets et +1 600 blocs pour 200 appels. Le chemin normal ne fuit pas.
- **Déclencheur :** un hôte qui demande, à la création, un IID non supporté. C'est rare : les hôtes demandent `IComponent` ou `FUnknown`.
- **Piste :** dans la branche d'erreur, appliquer le même motif que la branche de succès, `proxy.release(); std::mem::forget(proxy);`. Le compteur passe de 1 à 0 et vst3-com libère proprement les vtables, la structure et, via `Drop`, le wrapper interne.

### F3 — Faible (maintenabilité) — Invariants `unsafe` non documentés

- **Constat :** 91 occurrences d'`unsafe` dans les proxys, aucun commentaire `// SAFETY:`. Les invariants dont dépend la sûreté restent implicites :
  - le premier champ de `ClapGainReductionBox` (F1) ;
  - le transfert de propriété du wrapper nih-plug vers `plugin_data`, puis sa libération dans `inner_destroy` ;
  - la comptabilité de références dans `create_instance` (F2) ;
  - les contrats de thread (le `Mutex` et `restartComponent` seulement sur le thread UI).
- **`unsafe impl` (`src/lib.rs:3225-3226`, `3261-3262`) :**
  - `ComponentHandlerPtr` reprend le motif de nih-plug, qui déclare les mêmes `Send`/`Sync` pour son propre wrapper `VstPtr` (`nih_plug/src/wrapper/vst3/util.rs:113-114`). Cohérent.
  - `Send`/`Sync` pour `Vst3GainReductionProxy` ne semble requis par aucun code Rust : nih-plug ne les déclare pas pour son propre objet COM `Wrapper`. C'est à confirmer en les retirant, et sinon à justifier.
- **Piste :** documenter chaque invariant, et activer le lint `clippy::undocumented_unsafe_blocks` sur les deux modules.

### F4 — Info — Remise de télémétrie par thread-local : repli silencieux

- **Mécanisme :** `OmorePunch::default()` dépose l'`Arc<MeterTelemetry>` dans `LAST_CREATED_TELEMETRY` (`src/lib.rs:1520`). Chaque proxy le récupère juste après avoir construit le wrapper nih-plug (`src/lib.rs:3127`, `3697`), après avoir vidé une éventuelle entrée périmée.
- **Validité :** le mécanisme est correct parce que nih-plug appelle `P::default()` exactement une fois, de façon synchrone, sur le thread appelant (`clap/wrapper.rs:431`, `vst3/inner.rs:191`). L'autre appel existant concerne le wrapper standalone, non utilisé.
- **Faiblesse :** si ce contrat change lors d'une mise à jour de nih-plug, `unwrap_or_default()` crée sans bruit une télémétrie déconnectée. Le GR affiché par l'hôte reste alors à 0, sans erreur ni log. Les tests de parité du GR hôte attraperaient cette régression.
- **Piste :** journaliser le repli ou ajouter un `debug_assert!`, et ajouter ce point à la checklist de mise à jour de nih-plug.

### F5 — Info (dépendance vst3-com) — Deux écarts côté bibliothèque

Ces deux points concernent tous les plugins nih-plug, proxy compris. Ils ne se corrigent pas dans ce dépôt.

- **Valeur de retour de `release()` :** la fonction renvoie le compte **avant** décrément (`iunknown_impl.rs:63-70`). Mesuré : le `release` de la dernière référence renvoie 1 alors que l'objet est détruit, de même pour la factory. Le contrat COM/VST3 prévoit le compte **après** décrément (0 à la destruction). Les hôtes s'appuient rarement sur cette valeur.
- **Destruction de l'objet :** vst3-com détruit l'objet par `Box::from_raw(self as *const _ as *mut Self)` à partir de `&self` (`iunknown_impl.rs:119`). C'est la même catégorie de comportement indéfini formel que F1, mais dans la dépendance. À signaler en amont si besoin.

### F6 — Détail — Nettoyages mineurs

- **Commentaire périmé :** `src/lib.rs:8-10` cite `nih_plug::nih_export_vst3!`, que le projet n'utilise plus (exports maison). Le lint vient de `vst3_com::vtable!`, invoqué par nos structures `#[VST3]`.
- **Littéraux C :** `CStr::from_bytes_with_nul_unchecked` (`src/lib.rs:3073`, `3085`) peut être remplacé par des littéraux `c"..."` (stables depuis Rust 1.77, toolchain actuelle 1.99). Deux appels `unsafe` disparaissent, ainsi que les constantes d'octets terminées par `\0`.
- **Transfert de propriété :** `std::mem::forget(wrapper)` (`src/lib.rs:3160`) pourrait devenir `let _ = Arc::into_raw(wrapper);`, qui rend le transfert explicite. Le pointeur est identique à `plugin_data`.

---

## 5. Résultats du mini-hôte

Build release sans `debug_assertions`, donc sans l'allocateur de contrôle de nih-plug. Allocateur global comptant octets et blocs vivants. Mesures prises après 3 cycles de chauffe.

### VST3

| Scénario (200 itérations) | Retour | Bilan mémoire net |
|---|---|---|
| `GetPluginFactory` → `getClassInfo` → `createInstance(IComponent)` → QI `IGainReductionInfo` / `IEditController` / `IAudioProcessor` / `FUnknown` → `addRef` / `release` → dernier `release` → `release` de la factory | `kResultOk` | **0 octet, 0 bloc** |
| `createInstance` avec un IID non supporté | `kNoInterface` (`0xffffffff`), `*obj = null` | **+123 200 octets, +1 600 blocs** (616 octets / 8 blocs par appel), voir F2 |
| `createInstance` avec un CID inconnu | `kNoInterface` | 0 octet, 0 bloc |

Autres observations :

- `getGainReductionValueInDb()` renvoie 0 dB au repos.
- `addRef()` renvoie 2 ; les valeurs de `release()` sont 2, 2, puis 1 pour la dernière référence, et 1 pour la factory (voir F5).

### CLAP

| Scénario (200 itérations) | Bilan mémoire net |
|---|---|
| `create_plugin` → `init` → `get_extension` (gain-adjustment, state, params) → `destroy` | **0 octet, 0 bloc** |
| Idem avec `activate(48 kHz, 32, 512)` → `reset` → `deactivate` | **0 octet, 0 bloc** |
| `create_plugin` avec un identifiant inconnu | renvoie `null` |

Autres observations : identifiant `local.omore-audio.omore-punch`, `gain-adjustment-metering.get()` renvoie 0 dB au repos, `activate()` renvoie `true`.

---

## 6. Reproduction

```bash
# Tests en debug (garde-fou assert_no_alloc actif)
cargo test --workspace
```

```bash
# Symboles exportés par les bundles
nm -D --defined-only "target/bundled/Omore Punch.clap"
```

```bash
# Confirmation de F1 (nécessite une toolchain nightly avec Miri)
cargo +nightly miri test test_clap_
```

Le mini-hôte de la section 5 est un crate jetable hors dépôt. Il dépend d'`omore-punch` par chemin, reprend le `Cargo.lock` du projet pour garantir les mêmes versions, et déclare `GetPluginFactory` et `clap_entry` en `extern`. Il ne fait pas partie du dépôt.

Validations externes recommandées, non réalisées : `clap-validator` (free-audio) et le `validator` du SDK VST3 sur les bundles, sous Linux et sous Windows.

---

## 7. Synthèse pour la correction

| ID | Sévérité | Type | Workflow suggéré | Statut (`main`) |
|---|---|---|---|---|
| F1 | Moyen | Comportement indéfini formel (provenance) | `/speckit-bug-assess` → `/speckit-bug-fix` (correctif d'une ligne + assertion de décalage) | Résolu — PR #29 (`b8263e9`, `clap-pointer-provenance`) |
| F2 | Faible | Fuite sur un chemin d'erreur | `/speckit-bug-assess` → `/speckit-bug-fix` | Résolu — PR #30 (`a2a864f`, `vst3-create-instance-leak`) |
| F3 | Faible | Documentation des invariants `unsafe` | Refactor sans changement de comportement | Résolu — PR #31 (`80b4a3c`, lints + Clippy en CI + retrait `Send`/`Sync`) |
| F4 | Info | Robustesse face aux mises à jour de nih-plug | Durcissement léger (log ou `debug_assert!`), groupable avec F3 | Résolu — PR #31 (`80b4a3c`, `nih_debug_assert_failure!` + `nih_warn!`) |
| F5 | Info | Dépendance vst3-com | Aucun correctif local ; signalement en amont si souhaité | Amont (`vst3-com`, hors périmètre local) |
| F6 | Détail | Nettoyages | Refactor, groupable avec F3 | Résolu — PR #31 (`80b4a3c`, commentaire, littéraux `c"..."`, `Arc::into_raw`) |
