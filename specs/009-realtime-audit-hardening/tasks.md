---

description: "Actionable, dependency-ordered tasks for Real-Time Audit Hardening (009-realtime-audit-hardening)"
---

# Tasks: Real-Time Audit Hardening

**Input**: Design documents from `/specs/009-realtime-audit-hardening/`
**Prerequisites**: `plan.md` (required), `spec.md` (required), `research.md`, `data-model.md`, `quickstart.md`

**Tests**: Required by specification (`FR-001`, `FR-002`, `FR-003`, `FR-006`) and Constitution Principle V (Mandatory DSP & Workspace Unit Tests).

**Organization**: Tasks are grouped by user story (`US1` through `US4`) in priority order so each slice can be verified independently.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: User story label (`[US1]`, `[US2]`, `[US3]`, `[US4]`)
- Every task includes exact file path(s)

## Path Conventions

- Monolithic plugin source & unit tests: `src/lib.rs`
- CI workflow: `.github/workflows/build.yml`
- Technical & release documentation: `ARCHITECTURE.md`, `CHANGELOG.md`

---

## Phase 1: Setup (Baseline Verification)

**Purpose**: Confirm repository branch, ignore rules, and clean starting baseline before editing source files.

- [X] T001 Verify active branch `feat/009-realtime-audit-hardening`, `.gitignore` Rust patterns, and clean tracked working tree in `.gitignore` and repository root

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Confirm shared single-source constants and `StereoPunchDsp` structure are ready before story-level edits to `src/lib.rs`.

- [X] T002 Audit all existing `1.0e-20` occurrences and `StereoPunchDsp` cache/reset entry points in `src/lib.rs` against `specs/009-realtime-audit-hardening/research.md` and `specs/009-realtime-audit-hardening/data-model.md`

**Checkpoint**: Foundation verified — user story implementation can proceed.

---

## Phase 3: User Story 1 - Automated Real-Time Memory Safety Verification Under Live Automation (Priority: P1) 🎯 MVP

**Goal**: Run `assert_process_allocs` debug tests on Linux and Windows in CI and exercise sample-accurate mid-buffer CLAP parameter automation across all 17 exposed parameters under `assert_no_alloc`.

**Independent Test**: Run `cargo test --workspace` (debug) and confirm `test_clap_sample_accurate_automation_rt_safe` plus all existing CLAP/VST3/DSP/xtask tests pass with zero allocation aborts, and confirm `.github/workflows/build.yml` runs both debug and release test steps.

### Implementation & Tests for User Story 1

- [X] T003 [P] [US1] Add `Run Workspace Unit Tests (Debug / assert_process_allocs)` (`cargo test --workspace`) step before `Run Workspace Unit Tests (Release)` (`cargo test --workspace --release`) for `ubuntu-22.04` and `windows-latest` in `.github/workflows/build.yml`
- [X] T004 [US1] Add `#[repr(C)]` CLAP automation test structs and zero-allocation slice callbacks implementing `TestClapEventHeader.size`, `TestClapEventHeader.time`, `TestClapEventHeader.space_id`, `TestClapEventHeader.type_`, `TestClapEventHeader.flags`, `TestClapEventParamValue.header`, `TestClapEventParamValue.param_id`, `TestClapEventParamValue.cookie`, `TestClapEventParamValue.note_id`, `TestClapEventParamValue.port_index`, `TestClapEventParamValue.channel`, `TestClapEventParamValue.key`, `TestClapEventParamValue.value`, `TestClapParamEventSlice.ptr`, and `TestClapParamEventSlice.len` (per `specs/009-realtime-audit-hardening/data-model.md`) plus helper `process_clap_stereo_block_with_events` in `src/lib.rs`
- [X] T005 [US1] Add `test_clap_sample_accurate_automation_rt_safe` in `src/lib.rs` injecting chronologically sorted mid-buffer `CLAP_EVENT_PARAM_VALUE` events across all 17 exposed parameters (`Input Trim`, `Threshold`, `Ratio`, `Attack`, `Release`, `Release Mode`, `SC HPF`, `Auto Makeup`, `Makeup Gain`, `EQ Low Cut`, `EQ 500Hz Cut`, `EQ High Shelf`, `Clipper Mode`, `Clip Ceiling`, `Mix Dry/Wet`, `Gain Match`, `Bypass`) and verifying finite non-subnormal output within safety clamp, GR engagement, and final CLAP parameter state

**Checkpoint**: User Story 1 is independently functional and verifiable via `cargo test --workspace`.

---

## Phase 4: User Story 2 - Steady-State Efficiency for Input Trim and Clipper Ceiling (Priority: P2)

**Goal**: Cache linear `input_gain` and `ceiling_lin` in `StereoPunchDsp` so stationary controls avoid per-sample `powf` calls while remaining bit-exact and immediately responsive to dynamic updates, resets, sample-rate changes, and non-finite inputs.

**Independent Test**: Run `test_cached_input_and_ceiling_gains_tracking_and_safety` alongside all existing DSP tests in `src/lib.rs` and confirm bit-exact tracking, dynamic updates, reset/sample-rate consistency, and non-finite fallback recovery.

### Implementation & Tests for User Story 2

- [X] T006 [US2] Add gain cache fields (`StereoPunchDsp.cached_input_db`, `StereoPunchDsp.cached_input_gain`, `StereoPunchDsp.cached_ceiling_db`, `StereoPunchDsp.cached_ceiling_lin` per `specs/009-realtime-audit-hardening/data-model.md`), initialize them in `StereoPunchDsp::default()`, and implement `#[inline(always)]` helpers `resolve_input_gain()` and `resolve_ceiling_lin()` in `src/lib.rs`
- [X] T007 [US2] Replace direct per-sample `db_to_lin(cfg.input_db)` and `db_to_lin(cfg.ceiling_db).max(1.0e-4)` calls in `StereoPunchDsp::process_sample` with `self.resolve_input_gain(cfg.input_db)` and `self.resolve_ceiling_lin(cfg.ceiling_db)` in `src/lib.rs`
- [X] T008 [US2] Add numerical unit test `test_cached_input_and_ceiling_gains_tracking_and_safety` in `src/lib.rs` verifying equivalence to direct conversion across stationary/dynamic `input_db` and `ceiling_db` values, consistency across `reset()` and `set_sample_rate()`, minimum clipper floor, and clean recovery after `NaN`/`Inf`/`-Inf` inputs

**Checkpoint**: User Stories 1 and 2 both pass independently.

---

## Phase 5: User Story 3 - Uniform Subnormal Protection Across All Processing States (Priority: P3)

**Goal**: Route every internal DSP subnormal flush through the single shared `DENORMAL_FLUSH_THRESHOLD` and `flush_denormal` / `flush_non_negative_denormal` helpers, leaving zero duplicated `1.0e-20` literals while preserving non-negative invariants and Gain Match's `1.0e-5 dB` disabled snap cutoff.

**Independent Test**: Verify `grep -n "1\.0e-20\|1e-20\|sanitize_biquad_state" src/lib.rs` matches only `const DENORMAL_FLUSH_THRESHOLD` and run `test_uniform_denormal_flush_across_all_dsp_states` plus `test_nan_inf_and_safety_clamp`.

### Implementation & Tests for User Story 3

- [X] T009 [US3] Add `#[inline(always)] fn flush_non_negative_denormal(x: f32) -> f32` delegating to `flush_denormal` (per `specs/009-realtime-audit-hardening/data-model.md`), remove duplicate `sanitize_biquad_state`, and call `flush_denormal` directly in `StereoBiquad::process_channel` in `src/lib.rs`
- [X] T010 [US3] Replace all remaining inline `1.0e-20` checks in `StereoPunchDsp::process_sample` (`auto_slow_gr_db`, `env_gr_db`, `gm_presence_ms`, `gm_in_ms`, `gm_post_ms` using `flush_non_negative_denormal`; active `gm_gain_db` using `flush_denormal(...).clamp(...)`) while keeping disabled Gain Match's `1.0e-5 dB` snap-to-zero threshold unchanged in `src/lib.rs`
- [X] T011 [US3] Add unit test `test_uniform_denormal_flush_across_all_dsp_states` in `src/lib.rs` verifying exact zero flushing at/below `DENORMAL_FLUSH_THRESHOLD` across biquads, dynamics envelopes, and Gain Match accumulators, non-negative clamping on envelopes/power states, and preservation of the `1.0e-5 dB` disabled Gain Match cutoff

**Checkpoint**: User Stories 1, 2, and 3 all pass independently.

---

## Phase 6: User Story 4 - Documented Real-Time Boundary for State Normalization (Priority: P4)

**Goal**: Explicitly document the non-real-time heap-allocation behavior of `Plugin::filter_state` / `sanitize_plugin_state` and the prohibition against calling `GuiContext::set_state` from the editor during playback.

**Independent Test**: Inspect Section 2 of `ARCHITECTURE.md` and the doc comments on `sanitize_plugin_state` and `Plugin::filter_state` in `src/lib.rs` (ensuring pure ASCII in `src/lib.rs`).

### Implementation for User Story 4

- [X] T012 [P] [US4] Document the `Plugin::filter_state` / `sanitize_plugin_state` allocation boundary and `GuiContext::set_state` audio-thread risk in Section 2 (`Garanties Temps Réel`) of `ARCHITECTURE.md`
- [X] T013 [P] [US4] Add pure-ASCII doc comments recording the main-thread-only allocation boundary on `sanitize_plugin_state` and `Plugin::filter_state` in `src/lib.rs`

**Checkpoint**: All four user stories are complete and independently verified.

---

## Phase 7: Polish & Cross-Cutting Validation

**Purpose**: Update changelog under `[Unreleased]` and execute every quality gate in `quickstart.md` and the Constitution.

- [X] T014 Document the real-time audit hardening changes under `## [Unreleased]` in `CHANGELOG.md` while keeping `Cargo.toml` at `0.3.1-dev`
- [X] T015 Execute all validation gates from `specs/009-realtime-audit-hardening/quickstart.md` (pure-ASCII check on `src/lib.rs`, grep audit for `1.0e-20`/`sanitize_biquad_state`, `cargo test --workspace`, `cargo test --workspace --release`, and `cargo run --package xtask --release -- bundle omore-punch --release`)

---

## Dependencies & Execution Order

### Phase Dependencies

- **Phase 1 (Setup)** → **Phase 2 (Foundational)** → **Phases 3–6 (User Stories)** → **Phase 7 (Polish)**
- Because `src/lib.rs` is monolithic (Constitution Principle I), tasks modifying `src/lib.rs` (`T004–T011`, `T013`) execute sequentially to avoid conflicting edits, whereas cross-file tasks (`T003` in `.github/workflows/build.yml` and `T012` in `ARCHITECTURE.md`) can execute in parallel with `src/lib.rs` work.

### User Story Dependencies

- **US1 (P1)**: Independent MVP — no dependency on US2–US4.
- **US2 (P2)**: Independent DSP optimization — tested alongside US1 under `assert_process_allocs`.
- **US3 (P3)**: Independent DSP denormal-flush unification — no dependency on US2.
- **US4 (P4)**: Pure documentation — independent of US1–US3.

### Parallel Opportunities

```bash
# US1 parallel split across separate files:
T003: Update .github/workflows/build.yml
T004: Add CLAP automation event fixtures in src/lib.rs

# US4 parallel split across separate files:
T012: Update ARCHITECTURE.md Section 2
T013: Add pure-ASCII doc comments in src/lib.rs
```

## Implementation Strategy

1. **MVP First**: Complete Phase 1 + Phase 2 + Phase 3 (`US1`) to enable CI debug allocation guards and mid-buffer CLAP automation coverage.
2. **Incremental Hardening**: Apply `US2` (gain caching + numerical test), then `US3` (uniform denormal flush + state test), then `US4` (RT boundary docs).
3. **Final Verification**: Update `CHANGELOG.md` (`T014`) and run all `quickstart.md` quality gates (`T015`).
