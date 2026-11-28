# Audit temps réel — Omore Punch

- **Date :** 2026-11-27
- **Révision auditée :** `main` @ `bdb925a` (version `0.3.1-dev`)
- **Dépendance :** `nih_plug` @ `de421011f41a6d10fc8c7a6084e4f4dee0143683` (épinglé par `Cargo.lock`)
- **Nature :** audit en lecture seule. Aucun fichier du dépôt n'a été modifié pendant l'audit.
- **Référentiel :** `GEMINI.md`, section 3 (règles 3.1 à 3.5) et constitution `.specify/memory/constitution.md`.

> Ce rapport ne contient que des constats. Aucun n'est un bug avéré : les corrections et améliorations suivent le workflow du projet (`/speckit-bug-assess` pour un défaut confirmé, sinon une branche `ci/…`, `perf/…` ou une feature Spec-Kit).

---

## 1. Verdict

**Conforme aux règles 3.1 à 3.4.** Le code qui s'exécute sur le thread audio ne fait aucune allocation ni désallocation, ne prend aucun verrou, ne fait aucun appel bloquant et ne peut pas paniquer. La sanitisation NaN/Inf/dénormaux est complète.

Six points d'amélioration ou de vigilance sont relevés (section 4) : un de sévérité moyenne (couverture CI), deux faibles (performance), deux informatifs (risques latents) et un détail de cohérence.

---

## 2. Périmètre

Tout le code du projet susceptible de s'exécuter sur le thread audio :

| Zone | Emplacement | Remarque |
|---|---|---|
| `Plugin::process()` | `src/lib.rs:1587` | Boucle par échantillon, publication de la télémétrie |
| `StereoPunchDsp::process_sample` | `src/lib.rs:714` | Moteur DSP complet |
| `update_ballistics` / `update_sidechain_hpf` / `update_eq` | `src/lib.rs:477`, `528`, `645` | Appelés à chaque échantillon depuis `process_sample` |
| `StereoBiquad::process_sample` | `src/lib.rs:193` | EQ 3 bandes |
| `PeakMeterBallistics::tick` | `src/lib.rs:1472` | Vu-mètres |
| `Plugin::reset()` | `src/lib.rs:1562` | nih-plug peut l'appeler depuis le thread audio |
| Proxy CLAP : `clap_reset`, `clap_stop_processing` | `src/lib.rs:3022`, `3011` | `[audio-thread]` selon la spec CLAP |
| Proxy CLAP : `clap_get_extension` | `src/lib.rs:3033` | `[thread-safe]` |
| Proxy CLAP : `clap_gain_adjustment_get` | `src/lib.rs:2921` | `[audio-thread]` |
| Proxy VST3 : `process` | `src/lib.rs:3460` | Délégation directe |
| Proxy VST3 : `set_processing` | `src/lib.rs:3453` | Le SDK VST3 autorise l'appel depuis le thread audio |
| Proxy VST3 : `get_gain_reduction_value_in_db` | `src/lib.rs:3609` | Lecture atomique |

Hors périmètre : UI `egui` (thread GUI), chargement/sauvegarde d'état côté hôte (thread principal), outillage `xtask`.

---

## 3. Constats de conformité

| Règle | Constat | Méthode |
|---|---|---|
| **3.1** Zéro allocation / désallocation | Aucun `Vec`, `String`, `Box`, `format!`, `.to_string()` ni `.clone()` alloué sur le chemin audio ; aucune valeur sur le tas n'y est droppée. | Lecture + test dynamique (§ 3.1) |
| **3.2** Zéro verrou bloquant | Le seul `Mutex` du projet (`component_handler`, proxy VST3, `src/lib.rs:3226`) n'est utilisé que dans `setState`, `setComponentHandler`, `terminate` et `Drop`, tous sur le thread UI. La télémétrie n'utilise que des `AtomicU32`/`AtomicBool` en `Relaxed`. | Lecture |
| **3.3** Précalcul | `exp`, `sin`, `cos` ne sont recalculés que sur variation de paramètre (cache avec tolérance `1e-4` / `1e-5`). Les coefficients de `PeakMeterBallistics`, du Gain Match et de la rampe Bypass sont calculés hors `process()` (`set_sample_rate`). | Lecture |
| **3.4** Sanitisation | Entrées et sortie passent par `sanitize_sample()`. Toutes les variables d'état sont protégées : états des biquads, HPF de sidechain, enveloppes `env_gr_db` / `auto_slow_gr_db`, accumulateurs RMS et trim du Gain Match, rampe Bypass, enveloppes des vu-mètres. En complément, nih-plug active le Flush-To-Zero SSE pendant `process` (`ScopedFtz`). | Lecture |
| Panics | Les `unwrap()` de `process()` (`src/lib.rs:1636-1645`) sont protégés par le test `channel_samples.len() < 2`. Aucun autre point de panique sur le chemin audio. | Lecture |

### 3.1 Vérification dynamique

En build debug, `nih_plug` (feature `assert_process_allocs`) installe l'allocateur global `assert_no_alloc::AllocDisabler`, et ses wrappers CLAP et VST3 exécutent `process` sous `assert_no_alloc` (`process_wrapper`). Plusieurs tests du module `tests` passent par ces wrappers (`process_clap_stereo_block`, `process_vst3_stereo_block`) et exécutent donc le vrai `Plugin::process()` sous le garde-fou.

- `cargo test --workspace` en **debug** : 43 tests (plugin) + 2 tests (`xtask`) passent, aucun abort.
- **Contrôle négatif** (crate jetable hors dépôt, mêmes versions de dépendances) : 48 000 appels à `StereoPunchDsp::process_sample` sous `assert_no_alloc` passent ; une allocation de 64 octets fait avorter le binaire (`memory allocation of 64 bytes failed`, code de sortie 134).
- Le garde-fou piège à la fois `alloc` et `dealloc` (source `rust-assert-no-alloc` @ `a6fb4f6`, `src/lib.rs:180-188`).

---

## 4. Points relevés

### P1 — Moyen — Le garde-fou d'allocation ne tourne jamais en CI

- **Constat :** la CI exécute uniquement `cargo test --workspace --release` (`.github/workflows/build.yml:88`). En release, `debug_assertions` est désactivé et l'allocateur de contrôle n'est pas compilé : aucune allocation sur le thread audio ne peut être détectée en CI.
- **Nuance par rapport à `GEMINI.md` (règle 3.1) :** la règle indique que les tests appellent le DSP directement. C'est vrai pour la majorité, mais les tests passant par les wrappers CLAP/VST3 exécutent bien `process()` sous le garde-fou **lorsqu'ils tournent en debug**.
- **Lacune associée :** aucun test n'envoie d'événements de paramètres (`CLAP_EVENT_PARAM_VALUE`, `IParameterChanges`) pendant `process`. Le découpage sample-accurate (`SAMPLE_ACCURATE_AUTOMATION = true`), les smoothers et le recalcul des coefficients ne sont donc jamais exercés sous le garde-fou.
- **Piste :** ajouter une étape `cargo test --workspace` (debug) à la CI — déjà verte en local — et un test injectant des événements d'automation via le wrapper CLAP pendant `process`. Cela automatiserait une partie de la relecture manuelle exigée par la règle 3.5.
- **Attention :** nih-plug refuse de compiler `assert_process_allocs` en debug sur la cible `x86_64-pc-windows-gnu` (`compile_error!`) ; la cible MSVC (par défaut sur `windows-latest`) n'est pas concernée.

### P2 — Faible — Deux `powf` par échantillon sur des paramètres statiques

- **Constat :** `db_to_lin(cfg.input_db)` (`src/lib.rs:758`) et `db_to_lin(cfg.ceiling_db)` (`src/lib.rs:842`) sont recalculés à chaque échantillon même quand les paramètres ne bougent pas.
- **Règle :** la 3.3 cite `exp`, `sin`, `cos`, `tan` ; `powf` n'est pas listé mais relève du même esprit (`10^x = exp(x · ln 10)`).
- **Impact mesuré (§ 5) :** environ 16 ns par échantillon stéréo (2 × ~8 ns), soit ~30 % du coût avec les réglages par défaut et ~10 % avec un réglage chargé. Aucun risque de décrochage.
- **Piste :** mettre en cache le gain linéaire et ne le recalculer que si le paramètre en dB change, comme pour les autres coefficients.

### P3 — Faible — Coefficients recalculés à chaque échantillon pendant l'automation

- **Constat :** tous les paramètres continus utilisent `SmoothingStyle::Linear(5.0)`. Pendant chaque rampe, `update_eq` recalcule `sin` + `cos` + `powf` pour chacune des 3 bandes, et `update_ballistics` recalcule ses `exp`, à chaque échantillon. Sous automation continue, cela devient permanent.
- **Règle :** conforme à la lettre de la 3.3 (recalcul uniquement sur variation).
- **Impact mesuré (§ 5) :** +46 % de coût (173 → 252 ns par échantillon stéréo) quand EQ, attack et release bougent en continu ; reste à ~1,2 % d'un cœur à 48 kHz.
- **Piste :** mise à jour à cadence de contrôle (tous les 16 à 32 échantillons), au prix d'un léger effet d'escalier sur les coefficients.

### P4 — Info (risque latent) — `filter_state` alloue

- **Constat :** `sanitize_plugin_state` (`src/lib.rs:1373`), appelé via `Plugin::filter_state`, crée une `BTreeMap` et des `String`, remplace `state.params` (désallocation de l'ancienne map) et retire `editor-state`.
- **Aujourd'hui :** sans conséquence. Pour un chargement d'état par l'hôte, nih-plug l'exécute sur le thread principal.
- **Risque :** si l'éditeur appelle un jour `GuiContext::set_state` (navigateur de presets intégré, par exemple) pendant la lecture, nih-plug restaure l'état **sur le thread audio** à la fin de `process` (`nih_plug/src/wrapper/clap/wrapper.rs:2288` → `set_state_inner` → `deserialize_object` → `P::filter_state`). Ces allocations y passeraient alors, masquées par `permit_alloc` (donc invisibles même en debug).
- **Vérifié :** l'UI actuelle n'appelle jamais `set_state` / `get_state`.
- **Piste :** documenter cette contrainte (dans `ARCHITECTURE.md` ou en commentaire de `filter_state`) pour toute future fonctionnalité de presets côté UI.

### P5 — Info (dépendance) — Changement de preset pendant la lecture

- **Constat :** lors d'un `clap.state.load` ou d'un `IComponent::setState` VST3 sur un plugin déjà initialisé, nih-plug prend le `Mutex` du plugin sur le thread principal pour rappeler `initialize()` puis `reset()` (`nih_plug/src/wrapper/clap/wrapper.rs:1805-1818`, `nih_plug/src/wrapper/vst3/inner.rs:572-583`, avec un `FIXME` reconnaissant que ce n'est pas temps réel). Le thread audio attend la libération du verrou pour son prochain `process`.
- **Notre part :** `initialize()` et `reset()` sont très légers (aucune allocation, au plus un `exp` dans `PeakMeterBallistics::set_sample_rate`) : la fenêtre de blocage est courte. Il faut qu'elle le reste.
- **Point à écouter (hypothèse, non vérifiée) :** `reset()` remet brutalement à zéro l'enveloppe de GR, les états des biquads, le trim Gain Match et la rampe Bypass en pleine lecture. Un clic ou un saut de niveau au changement de preset live est plausible. S'il est entendu, il relève de `/speckit-bug-assess`.

### P6 — Détail — Flush des dénormaux non uniforme

- **Constat :** `sanitize_biquad_state` (`src/lib.rs:153`) duplique `flush_denormal` avec le littéral `1.0e-20` au lieu de `DENORMAL_FLUSH_THRESHOLD`. Plusieurs gardes en ligne font de même : `src/lib.rs:803`, `819`, `884`, `896`, `901`, `922`.
- **Règle :** la 3.4 demande un flush uniforme via `flush_denormal()`.
- **Risque :** divergence silencieuse si le seuil change un jour. Comportement actuel correct.
- **Piste :** passer par `flush_denormal()` (ou au minimum par la constante) partout.

---

## 5. Mesures de coût CPU

Bench release (`lto = "thin"`, `codegen-units = 1`), `StereoPunchDsp::process_sample` appelé directement, 48 kHz, 262 144 échantillons stéréo d'un signal synthétique type batterie, meilleur de 7 passes. Deux exécutions concordantes (écart < 3 %).

| Scénario | ns / échantillon stéréo | % d'un cœur à 48 kHz | % à 96 kHz |
|---|---|---|---|
| Réglages par défaut | 52 | 0,25 % | 0,50 % |
| Réglage chargé (input +3 dB, −24 dB 8:1, Auto Punch, SC HPF 100 Hz, EQ 80 Hz / −4 dB / +3 dB, soft clip −1 dB, mix 70 %, Gain Match ON) | 173 | 0,83 % | 1,66 % |
| Réglage chargé + automation continue (EQ ×3, attack, release) | 252 | 1,21 % | 2,42 % |
| Réglage chargé, hard clip | 168 | 0,81 % | 1,62 % |
| Bypass établi | 4 | 0,02 % | 0,04 % |

Coûts unitaires libm mesurés sur la même machine : `powf` ≈ 8 ns, `log10` ≈ 8 ns, `tanh` ≈ 9 ns, `exp` ≈ 5 ns, `sin + cos` ≈ 5 ns.

**Conclusion :** P2 et P3 relèvent de l'optimisation. Le coût total reste très faible et ne présente pas de risque de décrochage audio.

---

## 6. Reproduction

```bash
# Contrôles statiques
grep -n "Mutex\|RwLock\|\.lock()" src/lib.rs
grep -n "\.exp()\|\.sin()\|\.cos()\|\.powf(\|\.log10()\|\.tanh()\|db_to_lin(" src/lib.rs
```

```bash
# Tests en debug : active le garde-fou assert_no_alloc de nih-plug
cargo test --workspace
```

Le bench et le contrôle négatif ont été exécutés dans un crate jetable hors dépôt (dépendance `omore-punch` par chemin, `Cargo.lock` du projet recopié pour garantir les mêmes versions). Ils ne font pas partie du dépôt.

---

## 7. Synthèse pour la correction

| ID | Sévérité | Type | Workflow suggéré |
|---|---|---|---|
| P1 | Moyen | Couverture CI / tests | Branche `ci/…` + test d'automation |
| P2 | Faible | Performance | Changement DSP : test numérique requis (section 5 de `GEMINI.md`) |
| P3 | Faible | Performance | Idem P2, décision de design (cadence de contrôle) |
| P4 | Info | Risque latent | Documentation |
| P5 | Info | Dépendance + hypothèse de clic | `/speckit-bug-assess` uniquement si le clic est constaté |
| P6 | Détail | Cohérence règle 3.4 | Refactor sans changement de comportement |
