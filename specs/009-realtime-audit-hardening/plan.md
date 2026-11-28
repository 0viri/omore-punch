# Implementation Plan: Real-Time Audit Hardening

**Branch**: `feat/009-realtime-audit-hardening` | **Date**: 2026-11-28 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/009-realtime-audit-hardening/spec.md`

## Summary

Harden Omore Punch ahead of the `v0.4.0` release by implementing the four approved findings from the real-time audit (`P1`, `P2`, `P6`, `P4`):
1. **P1 (CI & RT automation coverage):** Execute `cargo test --workspace` (debug profile with `nih-plug`'s `assert_process_allocs` guard active) in GitHub Actions on both Linux and Windows MSVC, and add a CLAP mid-buffer sample-accurate automation test driving all 17 exposed parameters inside `process()`.
2. **P2 (Steady-state DSP gain caching):** Cache linear `input_gain` and `ceiling_lin` in `StereoPunchDsp` using exact finite-float comparison and non-finite guards, eliminating 2 per-sample `powf` calls when stationary with bit-exact output and dedicated numerical tests.
3. **P6 (Uniform subnormal flushing):** Eliminate all 7 duplicated `1.0e-20` literals by routing `StereoBiquad` directly through `flush_denormal` and non-negative dynamics/RMS states through `flush_non_negative_denormal` (delegating to `flush_denormal`), while preserving the separate `1.0e-5 dB` functional snap-to-zero cutoff for disabled Gain Match.
4. **P4 (Real-time boundary documentation):** Explicitly document in `ARCHITECTURE.md` and pure-ASCII doc comments on `sanitize_plugin_state` / `Plugin::filter_state` that state normalization allocates on the heap and must never be triggered via UI `GuiContext::set_state` during active playback.

## Technical Context

**Language/Version**: Rust (Edition 2021, stable toolchain)

**Primary Dependencies**: `nih_plug` (pinned in `Cargo.lock`, feature `assert_process_allocs` enabled), `nih_plug_egui`, `xtask` bundler

**Storage**: N/A (in-memory DSP state and DAW host state serialization unchanged)

**Testing**: `cargo test --workspace` (debug with `assert_process_allocs`), `cargo test --workspace --release`, pure-ASCII `grep` check, and `xtask` VST3/CLAP bundling

**Target Platform**: Reaper on Linux x86_64 (Debian 13 / CI `ubuntu-22.04`) and Windows 11 x86_64 (CI `windows-latest` MSVC)

**Project Type**: Audio plugin workspace (monolithic `src/lib.rs` cdylib/lib + `xtask/` bundler)

**Performance Goals**: Eliminate 2 `powf` calls (~16 ns) per stereo sample in steady state (~10%–30% CPU reduction at stationary input/ceiling) with zero audio-thread allocations or locks

**Constraints**: Single-file monolithic `src/lib.rs`; 100% pure ASCII in `src/lib.rs`; zero heap allocation/deallocation and zero blocking locks on the audio thread; bit-exact backward compatibility for all presets, DAW parameter IDs, VST3 Class ID, CLAP ID, and version `0.3.1-dev`

**Scale/Scope**: 4 targeted files modified (`.github/workflows/build.yml`, `src/lib.rs`, `ARCHITECTURE.md`, `CHANGELOG.md`); no UI layout changes; no new DAW parameters; `P3` deferred; `P5` left as manual Reaper listening check

## Constitution Check

*GATE: Evaluated before Phase 0 research and re-checked after Phase 1 design.*

| Principle | Pre-Research Gate | Post-Design Re-Check | Evidence / Compliance Notes |
|---|---|---|---|
| **I. Monolithic Single-File Architecture** | PASS | PASS | All DSP helpers (`flush_non_negative_denormal`, `resolve_input_gain`, `resolve_ceiling_lin`), doc comments, and unit tests live inside `src/lib.rs` in their respective logical blocks (`StereoPunchDsp`, `sanitize_plugin_state`/`OmorePunch`, `mod tests`). Zero new plugin source modules created. |
| **II. Pure ASCII Source** | PASS | PASS | All additions to `src/lib.rs` (code, comments, test labels) are strictly pure ASCII, verified via `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs`. |
| **III. Real-Time Audio Thread Safety** | PASS | PASS | Zero heap allocations/deallocations, zero locks/blocking primitives in `process()`/`StereoPunchDsp`. Removes 2 per-sample `powf` calls on stationary parameters. Adds automated CI debug `assert_process_allocs` enforcement + mid-buffer CLAP automation test. Documents `filter_state` RT boundary. |
| **IV. Signal Sanitization & Safety Clamp** | PASS | PASS | Unifies every audio-path subnormal flush onto `DENORMAL_FLUSH_THRESHOLD` (`1.0e-20`) via `flush_denormal` / `flush_non_negative_denormal`; preserves `[-4.0, 4.0]` `sanitize_sample()` clamp and non-finite guards on cached gains. |
| **V. Mandatory DSP & Workspace Unit Tests** | PASS | PASS | Preserves all existing 43 plugin + 2 `xtask` tests and adds 3 targeted tests covering mid-buffer CLAP automation, cached gain tracking/safety, and uniform subnormal flushing across DSP states. |
| **VI. Single-Source Versioning** | PASS | PASS | `Cargo.toml` remains `0.3.1-dev`; no hard-coded versions in `src/lib.rs`; notable changes recorded under `## [Unreleased]` in `CHANGELOG.md`. |

**Gate Result**: ALL PASS — no violations.

## Project Structure

### Documentation (this feature)

```text
specs/009-realtime-audit-hardening/
├── spec.md              # Feature specification (/speckit-specify)
├── checklists/
│   └── requirements.md  # Specification quality checklist
├── plan.md              # This file (/speckit-plan)
├── research.md          # Phase 0 technical research & design decisions
├── data-model.md        # Phase 1 internal DSP cache, flush helpers & test fixtures
├── quickstart.md        # Phase 1 end-to-end validation guide
└── tasks.md             # Phase 2 output (/speckit-tasks - not created by /speckit-plan)
```

*(No `contracts/` directory is generated because this feature introduces no new external DAW parameters, plugin ABI extensions, or preset serialization contracts.)*

### Source Code (repository root)

```text
.github/workflows/
└── build.yml            # Add debug workspace test step (assert_process_allocs) before release tests

src/
└── lib.rs               # Monolithic plugin source:
                         #   - Block 1 (StereoPunchDsp / StereoBiquad / helpers):
                         #       * flush_non_negative_denormal() + uniform flush_denormal()
                         #       * cached input_gain & ceiling_lin with resolve_*()
                         #   - Block 3 (sanitize_plugin_state / Plugin::filter_state):
                         #       * pure-ASCII doc comments on RT allocation boundary
                         #   - Block 6 (mod tests):
                         #       * test_clap_sample_accurate_automation_rt_safe
                         #       * test_cached_input_and_ceiling_gains_tracking_and_safety
                         #       * test_uniform_denormal_flush_across_all_dsp_states

ARCHITECTURE.md          # Section 2: document filter_state / GuiContext::set_state RT boundary
CHANGELOG.md             # Add entry under ## [Unreleased]
```

**Structure Decision**: Strictly follows Omore Punch's monolithic single-file plugin layout (`src/lib.rs`) plus CI workflow (`.github/workflows/build.yml`) and top-level technical documentation (`ARCHITECTURE.md`, `CHANGELOG.md`).

## Complexity Tracking

No Constitution Check violations; table intentionally left empty.
