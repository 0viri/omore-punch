# Phase 0 Research: Real-Time Audit Hardening

**Feature**: `009-realtime-audit-hardening`
**Date**: 2026-11-28
**Input**: [spec.md](./spec.md) and repository audit report `AUDIT-TEMPS-REEL.md`

## Research Decisions

### 1. Enabling `assert_process_allocs` in Cross-Platform CI (P1)

- **Decision**: Add a dedicated `cargo test --workspace` (debug profile) step in `.github/workflows/build.yml` immediately before `cargo test --workspace --release` on both `ubuntu-22.04` and `windows-latest`.
- **Rationale**:
  - `Cargo.toml` enables `nih_plug`'s `assert_process_allocs` feature, which installs `assert_no_alloc::AllocDisabler` and wraps CLAP/VST3 `process()` callbacks with `assert_no_alloc` only when `cfg!(debug_assertions)` is active.
  - Running `cargo test --workspace --release` alone skips the allocation guard completely.
  - On `windows-latest`, `dtolnay/rust-toolchain@stable` defaults to `x86_64-pc-windows-msvc`, which supports `assert_process_allocs` (only `x86_64-pc-windows-gnu` triggers `nih_plug`'s `compile_error!`).
  - Existing CLAP and VST3 wrapper tests (`process_clap_stereo_block`, `process_vst3_stereo_block`) already execute `OmorePunch::process()` inside `nih_plug`'s allocation guard when compiled in debug mode.
- **Alternatives considered**:
  - Adding a separate Linux-only CI job for debug tests: rejected because running debug tests inside the existing matrix validates Windows MSVC as well while reusing the same `Swatinem/rust-cache@v2` cache.
  - Relying solely on manual code review (Rule 3.5): rejected because automated CI coverage catches regressions deterministically on every PR.

### 2. Mid-Buffer CLAP Parameter Automation Testing Under `assert_no_alloc` (P1)

- **Decision**: Add a unit test (`test_clap_sample_accurate_automation_rt_safe`) in `src/lib.rs` (`mod tests`) using `#[repr(C)]` CLAP event structs (`TestClapEventHeader`, `TestClapEventParamValue`) and a zero-allocation slice-backed `TestClapInputEvents` vtable to inject chronologically sorted `CLAP_EVENT_PARAM_VALUE` events at multiple non-zero sample offsets inside 512-frame stereo blocks.
- **Rationale**:
  - Inspection of `nih_plug`'s CLAP wrapper (`wrapper.rs`) confirms that with `SAMPLE_ACCURATE_AUTOMATION = true`, `CLAP_EVENT_PARAM_VALUE` events split buffers at event sample offsets (`header.time`), update parameters via `PlainValueSet(event.value)` (scaled `[0.0, 1.0]` for continuous params, `[0.0, step_count]` for stepped/enum/bool params), and advance `SmoothingStyle::Linear(5.0)` smoothers sample-by-sample inside `assert_no_alloc`.
  - Driving all 17 exposed parameters across compressor, `Release Mode`, `SC HPF`, 3-band EQ, clipper, `Mix Dry/Wet`, `Gain Match`, and `Bypass` exercises every coefficient recomputation path (`update_ballistics`, `update_sidechain_hpf`, `update_eq`, gain caches) under active allocation guards.
- **Alternatives considered**:
  - Calling `StereoPunchDsp::process_sample` directly in a loop with changing `DspConfig`: rejected because direct DSP calls bypass `nih_plug`'s `assert_no_alloc` wrapper, `SAMPLE_ACCURATE_AUTOMATION` block splitting, and parameter smoothers.
  - Injecting VST3 `IParameterChanges` only: rejected as primary target because CLAP `clap_event_param_value` has a minimal, self-contained C ABI already aligned with existing `TestClapProcess` helpers in `src/lib.rs` (VST3 wrapper tests already exercise `process_vst3_stereo_block` in debug mode).

### 3. Caching `input_gain` and `ceiling_lin` in `StereoPunchDsp` (P2)

- **Decision**: Add `cached_input_db`, `cached_input_gain`, `cached_ceiling_db`, and `cached_ceiling_lin` to `StereoPunchDsp` with two `#[inline(always)]` helpers (`resolve_input_gain` and `resolve_ceiling_lin`) that sanitize non-finite inputs to `0.0 dB`, compare finite target dB directly (`db != self.cached_*_db`), and recompute `db_to_lin(db)` (with `.max(1.0e-4)` on ceiling and `.is_finite()` fallback to `1.0`) only on change.
- **Rationale**:
  - Direct exact float comparison (`db != self.cached_input_db`) on finite inputs avoids any `1e-5` deadband error: stationary parameters hit cache on every sample with a single float comparison (`0 ULP` bit-exact equivalence to uncached `db_to_lin`), and `-0.0 == 0.0` avoids spurious misses.
  - Eliminating 2 `powf` calls per stereo sample saves ~16 ns/sample (~30% CPU at default settings, ~10% under heavy load per `AUDIT-TEMPS-REEL.md` Section 5).
  - Non-finite inputs (`NaN`, `±Inf`) or overflowed `powf` fall back cleanly to finite unity gain (`1.0`) without poisoning cached values.
  - Because `input_gain` and `ceiling_lin` are sample-rate independent, `apply_sample_rate_change()` does not need to recompute them, and `Default::default()` initializes them consistently (`0.0 dB -> 1.0`).
- **Alternatives considered**:
  - Tolerance-based comparison (`(db - cached).abs() > 1.0e-5`): rejected because exact equality on stationary `f32` parameters is simpler, faster (no subtraction or `abs`), and produces strictly bit-exact output even for tiny modulation steps.
  - Clamping `input_db` / `ceiling_db` to UI ranges inside `StereoPunchDsp`: rejected because direct DSP unit tests may pass arbitrary finite dB values and clamping could alter test expectations outside UI parameter bounds.

### 4. Uniform Subnormal Flushing Across All Audio States (P6)

- **Decision**:
  - Remove the duplicate `sanitize_biquad_state` function and call `flush_denormal` directly in `StereoBiquad::process_channel`.
  - Add a tiny `#[inline(always)]` helper `flush_non_negative_denormal(x: f32) -> f32` delegating to `flush_denormal(x)` when `x > 0.0` (else `0.0`), and apply it to the 5 strictly non-negative state updates in `StereoPunchDsp::process_sample`: `auto_slow_gr_db`, `env_gr_db`, `gm_presence_ms`, `gm_in_ms`, and `gm_post_ms`.
  - Apply `flush_denormal(self.gm_gain_db).clamp(GAIN_MATCH_MIN_DB, GAIN_MATCH_MAX_DB)` to the active signed `gm_gain_db` update.
  - Keep the disabled Gain Match snap-to-zero threshold (`self.gm_gain_db.abs() < 1.0e-5`) untouched, as it is a functional fade-out cutoff rather than a subnormal guard.
- **Rationale**:
  - Audit grep across `src/lib.rs` identified exactly 7 duplicated `1.0e-20` literals (lines 154, 803, 819, 884, 896, 901, 922).
  - Using `if x > 0.0 { flush_denormal(x) } else { 0.0 }` handles `NaN`, `-Inf`, negative artifacts, `±0.0`, subnormals `<= DENORMAL_FLUSH_THRESHOLD`, and `+Inf` uniformly while preserving the non-negative invariant (`>= 0.0`) on GR envelopes and RMS power accumulators.
  - Leaving only `const DENORMAL_FLUSH_THRESHOLD: f32 = 1.0e-20;` eliminates any risk of silent drift if the threshold ever changes.
- **Alternatives considered**:
  - Calling `flush_denormal(x)` directly on `env_gr_db` and RMS accumulators without a non-negative guard: rejected because `flush_denormal` uses `x.abs()`, which would permit negative values below `-1.0e-20` to survive instead of resetting to `0.0`.
  - Calling `flush_denormal(x.max(0.0))`: works for `f32::NAN.max(0.0) == 0.0`, but `flush_non_negative_denormal` makes the non-negative + NaN-safe contract explicit and immune to subtle `max` NaN semantics.

### 5. Documenting the `Plugin::filter_state` Real-Time Boundary (P4)

- **Decision**: Document the non-real-time allocation behavior of `sanitize_plugin_state` / `Plugin::filter_state` in `ARCHITECTURE.md` (Section 2) and in pure-ASCII doc comments on both `sanitize_plugin_state` and `Plugin::filter_state` in `src/lib.rs`.
- **Rationale**:
  - Today `Plugin::filter_state` is only called by host preset/state loading on the main thread, and the `egui` UI never calls `GuiContext::set_state`.
  - In `nih_plug`, calling `GuiContext::set_state` from an editor dispatches state restoration onto the audio thread at the end of `process()` wrapped in `permit_alloc`, making heap allocations invisible even to `assert_process_allocs`.
  - Recording this boundary explicitly in both architecture docs and source prevents future preset-browser features from inadvertently breaking real-time safety.
- **Alternatives considered**:
  - Rewriting `sanitize_plugin_state` to be allocation-free: rejected as impossible/futile because `nih_plug`'s `PluginState` deserialization itself (`serde_json` + `BTreeMap<String, ParamValue>`) allocates on the heap.
