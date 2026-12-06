---

description: "Actionable, dependency-ordered task list for feature 010-clipper-oversampling"
---

# Tasks: Suréchantillonnage à phase linéaire du clipper de sortie

**Input**: Design documents from `specs/010-clipper-oversampling/`

**Prerequisites**: `plan.md`, `spec.md`, `research.md`, `data-model.md`, `contracts/dsp-and-host-contract.md`, `quickstart.md`

**Tests**: Requis par la constitution du projet (Principe V — tout comportement DSP, ABI et UI ajouté ou modifié doit être couvert par des tests unitaires dans `src/lib.rs`).

**Organization**: Tâches groupées par User Story (`US1`, `US2`, `US3`) dans l'ordre de priorité afin que chaque incrément reste testable de façon autonome. Conformément au Principe I de la constitution, tout le code plugin vit dans le fichier unique `src/lib.rs` (les tâches modifiant `src/lib.rs` s'exécutent donc séquentiellement, sans marqueur `[P]`).

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Parallélisable (fichiers distincts, aucune dépendance sur une tâche incomplète)
- **[Story]**: User Story associée (`[US1]`, `[US2]`, `[US3]`) — uniquement dans les phases User Story

## Path Conventions

- **Code plugin monolithique (DSP, paramètres, sanitisation, UI `egui`, proxys, tests)** : `src/lib.rs`
- **Documentation** : `USER_GUIDE.md`, `ARCHITECTURE.md`, `CHANGELOG.md`
- **Bundling** : `xtask/src/main.rs` (inchangé, vérifié en validation finale)

---

## Phase 1: Setup (Baseline Verification)

**Purpose**: Confirmer l'état sain du dépôt sur `feat/010-clipper-oversampling` avant toute modification.

- [X] T001 Verify baseline workspace build, pure-ASCII invariant (`LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs`), and existing test suite (`cargo test --workspace --release`) on `src/lib.rs`

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Définir les types DSP purs, constantes FIR précalculées et primitives temps réel sans allocation nécessaires à toutes les User Stories.

**⚠️ CRITICAL**: Aucune User Story ne peut commencer avant la fin de cette phase.

- [X] T002 Define `Oversampling` enum (`Off`/`X2`/`X4` with `latency_samples()` returning `OS_LATENCY_2X` and `OS_LATENCY_4X`), precomputed Kaiser half-band constants (`OS_STAGE1_HALF_TAPS`, `OS_STAGE2_HALF_TAPS`, `OS_STAGE1_COEFFS`, `OS_STAGE2_COEFFS`, `DRY_DELAY_CAPACITY`), and add `DspConfig.oversampling` per canonical definitions in `specs/010-clipper-oversampling/data-model.md` in `src/lib.rs`
- [X] T003 Implement fixed-size power-of-2 `HalfBand2xChannel<const M: usize, const EVEN_N: usize>` (`HalfBand2xChannel.up_buf`, `HalfBand2xChannel.up_pos`, `HalfBand2xChannel.dn_even_buf`, `HalfBand2xChannel.dn_even_pos`, `HalfBand2xChannel.dn_odd_buf`, `HalfBand2xChannel.dn_odd_pos` per `specs/010-clipper-oversampling/data-model.md`) and `StereoClipperOversampler` (`StereoClipperOversampler.stage1_l`, `StereoClipperOversampler.stage1_r`, `StereoClipperOversampler.stage2_l`, `StereoClipperOversampler.stage2_r`, `StereoClipperOversampler.align_prev_l`, `StereoClipperOversampler.align_prev_r` per `specs/010-clipper-oversampling/data-model.md`) with `f64` symmetric tap folding and non-finite/overflow/denormal guards in `src/lib.rs`
- [X] T004 Implement fixed-size power-of-2 `StereoDelayLine<const N: usize>` (`StereoDelayLine.buf_l`, `StereoDelayLine.buf_r`, `StereoDelayLine.write_pos` per `specs/010-clipper-oversampling/data-model.md`) with zero-cost fast path for `delay_samples == 0` in `src/lib.rs`

**Checkpoint**: Fondations DSP prêtes (zéro allocation, zéro verrou, coefficients constants, tampons puissance de 2).

---

## Phase 3: User Story 1 - Écrêtage propre sans repliement spectral audible en mixage (Priority: P1) 🎯 MVP

**Goal**: Activer le suréchantillonnage `2x` / `4x` sur l'étage clipper (`Soft Clip` et `Hard Clip`) pour réduire fortement le repliement spectral (SC-001) tout en gardant `1x` (Off) bit-identique et sans latence par défaut, et en détectant le clipping dans le domaine suréchantillonné.

**Independent Test**: Exécuter `cargo test --workspace --release -- test_clipper_oversampling_aliasing_reduction_and_1x_compat` pour vérifier la réduction d'aliasing `7 kHz @ +6 dB` (`Hard` et `Soft`, `1x/2x/4x`), la compatibilité bit-exacte `1x`, la détection `[CLIP]` inter-échantillons et la sûreté numérique (`44,1` à `192 kHz`).

### Implementation for User Story 1

- [X] T005 [US1] Add `StereoPunchDsp.active_oversampling` and `StereoPunchDsp.clipper_os` per `specs/010-clipper-oversampling/data-model.md`, split `StereoPunchDsp::process_clipper()` into `resolve_clipper_weights()` and `eval_clipper_weighted()`, and dispatch `1x` (bit-exact fast path), `2x` and `4x` oversampled clipping with sub-sample `OR` clipping detection in `src/lib.rs`
- [X] T006 [US1] Wire `apply_oversampling_change()` on factor transitions (`1x <-> 2x <-> 4x`) and clear `StereoPunchDsp.clipper_os` on `reset()` and `set_sample_rate()` without allocations in `src/lib.rs`

### Tests for User Story 1

- [X] T007 [US1] Add unit test `tests::test_clipper_oversampling_aliasing_reduction_and_1x_compat` verifying SC-001 coherent `7 kHz @ +6 dB` aliasing bounds (`Hard`: `2x <= -35 dB`, `4x <= -45 dB`; `Soft`: `2x <= -42 dB`, `4x <= -67 dB`), bit-exact `1x` compatibility and strict `1x` ceiling, inter-sample `[CLIP]` trigger in `2x`/`4x`, and `NaN`/`Inf`/denormal safety clamp recovery across `44.1`, `48`, `96` and `192 kHz` in `src/lib.rs`

**Checkpoint**: User Story 1 (MVP DSP anti-repliement) est complète et testable de façon autonome.

---

## Phase 4: User Story 2 - Alignement de phase en mix parallèle, transparence en bypass et PDC du DAW (Priority: P1)

**Goal**: Aligner exactement le chemin sec (`Mix Dry/Wet`, `Bypass` global et `Gain Match`) sur la latence entière du suréchantillonneur (`0 / 31 / 39`), préchauffer les FIR sans clic au retour de bypass global, maintenir une latence constante sur `Clipper Mode`, et déclarer exactement cette latence aux hôtes VST3 et CLAP.

**Independent Test**: Exécuter `cargo test --workspace --release -- test_clipper_oversampling_alignment_bypass_and_clipper_modes test_clipper_oversampling_vst3_and_clap_latency_reporting` pour vérifier l'alignement `Mix 50 %`, la transparence bit-exacte retardée (`Mix 0 %` / `Bypass`), les transitions sans clic et les retours ABI de latence VST3/CLAP.

### Implementation for User Story 2

- [X] T008 [US2] Add `StereoPunchDsp.dry_delay` and `StereoPunchDsp.bypass_unbypass_prime_remaining` per `specs/010-clipper-oversampling/data-model.md`, feed `(dry_l, dry_r)` into `dry_delay` on every frame (including settled global bypass) for `Mix Dry/Wet`, `Gain Match` (`in_sq`) and global `Bypass`, and wire `dry_delay.reset()` + `bypass_unbypass_prime_remaining` (`L` when `bypass_settled`, `0` otherwise) across `process_sample()`, `apply_oversampling_change()`, `set_sample_rate()`, `reset_bypassed_audio_stage_state()`, `reset_transient_processing_state()`, `sync_bypass_state()`, and `reset()` in `src/lib.rs`
- [X] T009 [US2] Add `OmorePunchParams.oversampling` and `OmorePunch.reported_latency` per `specs/010-clipper-oversampling/data-model.md`, pass `oversampling` into `DspConfig`, sync `active_oversampling` before `sync_bypass_state()` in `OmorePunch::initialize()` and `OmorePunch::reset()`, and synchronize host PDC via `context.set_latency_samples()` in `OmorePunch::initialize()` and on latency change in `OmorePunch::process()` in `src/lib.rs`

### Tests for User Story 2

- [X] T010 [US2] Add unit test `tests::test_clipper_oversampling_alignment_bypass_and_clipper_modes` verifying exact integer impulse symmetry at `31` (`2x`) and `39` (`4x`), bit-exact delayed `Mix = 0%` and global `Bypass` passthrough, `Mix = 50%` passband flatness within `+-0.2 dB` (`20 Hz-18 kHz` at `48/96/192 kHz` and `20 Hz-16 kHz` at `44.1 kHz`), click-free `ClipperMode` switching (`SoftClip <-> HardClip <-> Bypass`), click-free global unbypass with `L`-sample FIR priming, `Gain Match` convergence in `2x`/`4x`, and clean runtime factor switches (both while active and while global Bypass is settled, preserving delayed bit-exact passthrough and `0.0 dB` GR) in `src/lib.rs`
- [X] T011 [US2] Add ABI unit test `tests::test_clipper_oversampling_vst3_and_clap_latency_reporting` verifying VST3 `IAudioProcessor::get_latency_samples()` and CLAP `clap.latency::get()` return `0`, `31` and `39` across initialization, state load, and live parameter changes, and remain constant when toggling `ClipperMode` or global `Bypass` in `src/lib.rs`

**Checkpoint**: User Stories 1 et 2 fonctionnent de bout en bout au niveau DSP et ABI VST3/CLAP.

---

## Phase 5: User Story 3 - Contrôle intuitif dans l'interface, persistance DAW et rétrocompatibilité (Priority: P2)

**Goal**: Exposer le sélecteur pure-ASCII `[1x] [2x] [4x]` + indicateur `Latency: X spl` dans la section `2. OUTPUT CLIPPER & PARALLEL MIX` (`900x650`, `0 px` de hauteur ajoutée) et garantir la sanitisation et la rétrocompatibilité des sessions et presets existants vers `1x`.

**Independent Test**: Exécuter `cargo test --workspace --release -- test_filter_state_ test_preset_json_portability_and_backward_compat test_ui_layout_column_widths_fit_window test_ui_bypass_button_and_controls_remain_editable` pour valider la persistance, la sanitisation d'état et l'ergonomie UI sans débordement.

### Implementation for User Story 3

- [X] T012 [US3] Register `"oversampling"` (`default_id: "1x"`, `variant_ids: &["1x", "2x", "4x"]`) in `ENUM_PARAM_SPECS` per `specs/010-clipper-oversampling/contracts/dsp-and-host-contract.md` and update `tests::test_filter_state_fills_missing_legacy_params` (18 params + legacy `"1x"`), `tests::test_filter_state_normalizes_enums_and_strips_unknowns` (invalid `"oversampling"` fallback to `"1x"`), and `tests::test_preset_json_portability_and_backward_compat` (legacy preset defaults to `"1x"`) in `src/lib.rs`
- [X] T013 [US3] Add the pure-ASCII `Oversampling:` selector (`[1x]`, `[2x]`, `[4x]` wrapped in `begin_set_parameter`/`set_parameter`/`end_set_parameter`) and `Latency: X spl` readout to the right half of Section `2. OUTPUT CLIPPER & PARALLEL MIX` in `draw_omore_punch_ui()` and extend `tests::test_ui_layout_column_widths_fit_window` (and `tests::test_ui_bypass_button_and_controls_remain_editable`) to verify `900x650` layout fit across `1x`, `2x`, and `4x` in `src/lib.rs`

**Checkpoint**: Les 3 User Stories sont complètes, intégrées dans l'UI `900x650` et rétrocompatibles avec les sessions existantes.

---

## Phase 6: Polish & Cross-Cutting Concerns

**Purpose**: Documentation utilisateur/architecture, changelog, relecture temps réel obligatoire et contrôles qualité complets avant PR.

- [X] T014 [P] Document the `Oversampling` (`1x / 2x / 4x`) control, linear-phase latency, parallel mix alignment, and band-limited post-decimation ceiling behavior in `USER_GUIDE.md`
- [X] T015 [P] Update DSP chain description, integer latency reporting (`0 / 31 / 39` samples), and parameter count (`18`) in `ARCHITECTURE.md`
- [X] T016 [P] Add `### Ajouté` entry for clipper linear-phase oversampling (`1x / 2x / 4x`) under `## [Unreleased]` in `CHANGELOG.md`
- [X] T017 Perform mandatory real-time safety review (`GEMINI.md` rules 3.1-3.5) and pure-ASCII check (`LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs`) on `src/lib.rs`
- [X] T018 Run full `specs/010-clipper-oversampling/quickstart.md` validation gate (`cargo test --workspace`, `cargo test --workspace --release`, `cargo clippy --workspace --lib --bins -- -D warnings`, and `cargo run --package xtask --release -- bundle omore-punch --release` verifying `target/bundled/Omore Punch.clap` and `target/bundled/Omore Punch.vst3/Contents/Resources/moduleinfo.json`)

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1 — T001)** : Aucune dépendance — démarre immédiatement.
- **Foundational (Phase 2 — T002 → T003 → T004)** : Dépend de T001 ; bloque toutes les User Stories.
- **User Story 1 (Phase 3 — T005 → T006 → T007)** : Dépend de Phase 2. Livre le MVP anti-repliement DSP.
- **User Story 2 (Phase 4 — T008 → T009 → T010 → T011)** : Dépend de Phase 3 (`process_clipper` et `active_oversampling` en place dans `src/lib.rs`).
- **User Story 3 (Phase 5 — T012 → T013)** : Dépend de T009 (`OmorePunchParams.oversampling` défini dans `src/lib.rs`).
- **Polish (Phase 6 — T014/T015/T016 en parallèle → T017 → T018)** : Dépend des Phases 3, 4 et 5.

### Parallel Opportunities

- Les tâches Rust (`T002`–`T013`) éditent toutes le fichier monolithique `src/lib.rs` (Principe I) et s'exécutent donc séquentiellement afin d'éviter tout conflit d'édition.
- En Phase 6, les trois tâches documentaires `T014` (`USER_GUIDE.md`), `T015` (`ARCHITECTURE.md`) et `T016` (`CHANGELOG.md`) touchent des fichiers distincts et peuvent s'exécuter en parallèle.

### Parallel Example: Phase 6 Documentation

```text
Parallel batch (different Markdown files, zero code conflicts):
- T014 [P] Update USER_GUIDE.md
- T015 [P] Update ARCHITECTURE.md
- T016 [P] Update CHANGELOG.md
```

---

## Implementation Strategy

### MVP First (User Story 1)

1. Exécuter Phase 1 (`T001`) + Phase 2 (`T002`–`T004`).
2. Implémenter et valider Phase 3 (`T005`–`T007`) : anti-repliement `2x`/`4x` vérifié numériquement + compatibilité `1x` bit-exacte.

### Incremental Delivery

3. Ajouter Phase 4 (`T008`–`T011`) : alignement sec `StereoDelayLine<64>`, préchauffage unbypass sans clic et PDC VST3/CLAP.
4. Ajouter Phase 5 (`T012`–`T013`) : sanitisation d'état rétrocompatible et sélecteur UI `egui` (`900x650`).
5. Terminer par Phase 6 (`T014`–`T018`) : docs, changelog, audit temps réel/ASCII, suite complète debug/release, `clippy` et bundling VST3/CLAP.

---

## Notes

- Ne pas modifier la version dans `Cargo.toml` (Principe VI — reste `0.4.1-dev` jusqu'à une release explicite).
- Ne jamais lire `src/lib.rs` en entier d'un bloc : utiliser `grep -n` + fenêtres ciblées de 100 à 250 lignes (`GEMINI.md` 2.1).
- Tout code, commentaire et libellé UI dans `src/lib.rs` doit être en anglais et 100 % ASCII pur (`GEMINI.md` 2.2).
