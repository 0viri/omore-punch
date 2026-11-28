# Feature Specification: Real-Time Audit Hardening

**Feature Branch**: `feat/009-realtime-audit-hardening`

**Created**: 2026-11-28

**Status**: Draft

**Input**: User description: "Harden Omore Punch based on the real-time audit findings (P1 automated allocation-guard verification in CI and live parameter automation coverage, P6 uniform subnormal flushing across audio states, P2 steady-state caching for input trim and clipper ceiling linear gains, and P4 documentation of the real-time boundary for state normalization) ahead of the v0.4.0 release, while deferring P3 and keeping P5 as a manual listening check."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Automated Real-Time Memory Safety Verification Under Live Automation (Priority: P1)

As the plugin maintainer preparing releases for Linux and Windows workstations, I want every automated build check to execute the test suite with real-time memory-allocation guards active, including an automated test that drives live parameter automation across all plugin controls mid-buffer during audio processing, so any accidental allocation or deallocation on the audio path is caught automatically before reaching users.

**Why this priority**: Automated real-time allocation checks prevent future regressions that would otherwise go undetected by optimized release builds alone and directly safeguard live playback stability across both target operating systems.

**Independent Test**: Run the automated verification suite with allocation guards enabled on both target desktop platforms and confirm that steady-state tests and the mid-buffer multi-parameter automation test all pass with zero audio-thread memory violations and clean audio output.

**Acceptance Scenarios**:

1. **Given** a pull request or update to the main branch affecting plugin or test code, **When** automated continuous verification runs on Linux and Windows, **Then** the test suite runs with real-time allocation guards active in addition to the optimized release test suite, and both pass.
2. **Given** an active plugin instance processing stereo audio blocks, **When** chronological parameter automation events arrive at multiple distinct sample offsets within each block across compressor, sidechain filter, equalizer, clipper, parallel mix, level-matching, and bypass controls, **Then** audio processing completes with zero memory allocations or deallocations, produces only finite non-subnormal output within the safety ceiling, engages gain reduction as automated, and reflects the automated parameter values in plugin state.

---

### User Story 2 - Steady-State Efficiency for Input Trim and Clipper Ceiling (Priority: P2)

As a mixing engineer running Omore Punch on drum buses in dense sessions, I want stationary input trim and clipper ceiling settings to reuse their converted linear gain values instead of recomputing decibel-to-linear conversions on every audio sample, so steady-state CPU usage drops without changing the audio output or delaying responsiveness when I move either control.

**Why this priority**: Eliminating redundant per-sample gain conversions reduces steady-state processing overhead by 10% to 30% with zero sonic compromise and brings gain controls in line with the rest of the cached signal-processing stages.

**Independent Test**: Process test signals with stationary and dynamically changing input trim and clipper ceiling values (including across resets and sample-rate changes), and verify that output values match exact decibel-to-linear gain and clipping targets at every step while redundant conversions are avoided when inputs are unchanged.

**Acceptance Scenarios**:

1. **Given** stationary input trim and clipper ceiling controls, **When** Omore Punch processes a stereo audio stream, **Then** the output is numerically equivalent to uncached per-sample conversion while reusing cached linear values between samples.
2. **Given** an active audio stream with cached input trim and clipper ceiling values, **When** either control changes mid-stream, after a reset, or across a sample-rate change, **Then** the updated linear gain or clipping ceiling takes effect immediately with no stale values retained.
3. **Given** an invalid (non-finite) input trim or clipper ceiling value supplied directly to the signal processor, **When** a sample is processed, **Then** the processor falls back safely without corrupting cached state or producing non-finite output.

---

### User Story 3 - Uniform Subnormal Protection Across All Processing States (Priority: P3)

As a mixing engineer processing drum tails and silence between hits, I want every internal processing state (equalizer filters, compressor and auto-release envelopes, and level-matching accumulators) to share a single uniform subnormal flushing threshold and helper, so no processing stage can silently diverge or suffer subnormal CPU spikes if the threshold is adjusted in the future.

**Why this priority**: Centralizing subnormal flushing eliminates silent configuration drift across signal-processing states while preserving exact existing audio behavior.

**Independent Test**: Process silence tails, ultra-quiet decaying signals, and invalid inputs across all internal states and verify that every stage flushes subnormal values uniformly to exact zero below the single shared threshold without altering functional level-matching fade-out behavior or allowing negative values in non-negative states.

**Acceptance Scenarios**:

1. **Given** decaying signals entering silence across equalizer filters, dynamics envelopes, and level-matching accumulators, **When** internal state magnitudes drop to or below the single shared subnormal threshold, **Then** all internal states flush uniformly to exact zero without leaking subnormal values to the output.
2. **Given** non-negative internal states (dynamics envelopes and signal-power accumulators), **When** uniform flushing runs on edge-case inputs, **Then** those states remain strictly non-negative or exact zero.
3. **Given** level matching transitioning from active to disabled, **When** its trim decays toward zero, **Then** its existing functional snap-to-zero fade threshold remains intact and distinct from the subnormal flushing threshold.

---

### User Story 4 - Documented Real-Time Boundary for State Normalization (Priority: P4)

As a contributor adding future preset or interface features to Omore Punch, I want the real-time boundary of preset state normalization to be explicitly documented both in the architecture guide and alongside the normalization entry point, so future UI features never accidentally trigger allocating state restoration on the audio thread during playback.

**Why this priority**: Today state normalization runs safely on the main thread, but documenting this constraint prevents introducing hidden audio-thread allocations if an in-editor preset browser is ever added.

**Independent Test**: Review the project architecture guide and the state normalization documentation note to confirm the allocation behavior, the safe host-thread usage, and the prohibition against UI-triggered live audio-thread state restoration are clearly stated.

**Acceptance Scenarios**:

1. **Given** a contributor reading the project architecture documentation or the state normalization entry point, **When** they evaluate how preset loading interacts with real-time audio safety, **Then** the documentation explicitly states that state normalization allocates memory and must never be invoked from a UI path that restores state on the audio thread during active playback.

---

### Edge Cases

- What happens when multiple parameter automation events occur at the exact same sample offset, at offset 0, or near the final sample of a buffer? All events must apply in chronological order with zero memory allocations and clean, bounded audio output.
- What happens when discrete mode controls (release profile, clipper mode, auto-makeup, level matching, bypass) are automated alongside continuous controls within the same audio block? Every transition must execute without allocation, panics, or non-finite samples.
- What happens when input trim or clipper ceiling receives a non-finite value or approaches its extreme valid bounds? Cached gains must guard against non-finite inputs, preserve minimum clipper safety bounds, and never latch onto an invalid cached value.
- What happens when a non-negative internal state (gain reduction envelope or power accumulator) encounters a tiny negative floating-point artifact? Uniform flushing must clamp or flush it to exact zero rather than preserving a negative value.
- What happens to audit items intentionally outside this feature (`P3` control-rate coefficient decimation and `P5` manual listening check for live preset switching)? Neither is altered here: automation remains sample-accurate, and any audible preset-switching click found during manual DAW listening follows the dedicated bug-assessment workflow.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Continuous verification MUST execute the workspace test suite with real-time audio-thread allocation guards active in addition to the optimized release test suite on both Linux and Windows.
- **FR-002**: The automated test suite MUST include a test that injects chronological parameter automation events at multiple non-zero sample offsets inside audio blocks through the real plugin audio wrapper, exercising continuous controls, mode toggles, parameter smoothing, and dynamic coefficient updates under active allocation guards.
- **FR-003**: The automated mid-buffer automation test MUST assert that all output samples remain finite, non-subnormal, and within the safety clamp ceiling, that compressor gain reduction engages under automated drive and threshold settings, and that final automated parameter values are reflected by the plugin.
- **FR-004**: Signal processing MUST cache the linear gain derived from input trim and the linear ceiling derived from clipper ceiling, recomputing each only when its corresponding control value changes beyond cache tolerance or after cache invalidation.
- **FR-005**: Cached input trim and clipper ceiling linear values MUST produce output numerically equivalent to direct conversion across all valid parameter ranges, preserve the minimum safe clipper ceiling floor, guard against non-finite control values, and stay consistent across resets and sample-rate changes.
- **FR-006**: The automated test suite MUST include numerical verification confirming that cached input trim and clipper ceiling values track dynamic mid-stream changes, resets, sample-rate changes, and non-finite edge inputs without stale state.
- **FR-007**: All internal audio processing state variables (equalizer filter states, compressor and auto-release envelopes, sidechain filter states, and level-matching accumulators and active trim) MUST flush non-finite and subnormal values using the single shared subnormal flushing threshold and helper rather than duplicated numeric literals.
- **FR-008**: Uniform subnormal flushing MUST preserve non-negative invariants on dynamics envelopes and power accumulators and MUST leave the existing functional snap-to-zero threshold for disabled level-matching decay unchanged.
- **FR-009**: Project architecture documentation and the state normalization entry point MUST explicitly document that state normalization performs heap allocations and MUST NOT be triggered via UI-initiated state restoration paths that execute on the audio thread during playback.
- **FR-010**: All changes MUST preserve full backward compatibility with existing DAW sessions, presets, parameter identifiers, and plugin metadata, keep the plugin source strictly pure ASCII, and leave the current development version identifier unchanged.

### Key Entities

- **Automated Real-Time Verification Pipeline**: The dual-mode (allocation-guarded debug + optimized release) cross-platform verification runs covering both steady-state processing and sample-accurate mid-buffer automation.
- **Cached Linear Gain State**: Stored pairs of last-evaluated decibel control value and derived linear factor for input trim and clipper ceiling, invalidated on initialization or invalid input.
- **Uniform Subnormal Flush Policy**: Single shared near-zero threshold and flushing behavior applied consistently across all audio-path state variables while respecting signed versus non-negative state invariants.
- **State Normalization Real-Time Boundary**: Documented architectural rule separating main-thread host preset loading from audio-thread real-time execution.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of automated verification runs on Linux and Windows execute and pass both the allocation-guarded test suite and the optimized release test suite with zero allocation violations and zero test failures.
- **SC-002**: The mid-buffer automation test exercises at least 15 distinct plugin parameters across multiple sample offsets per block and completes with 0 memory-allocation aborts, 0 non-finite samples, and 0 subnormal samples.
- **SC-003**: Audio output across stationary and dynamically varying input trim and clipper ceiling tests matches exact direct-conversion references within floating-point precision tolerance (less than 1e-6 linear difference) with 0 stale-cache regressions.
- **SC-004**: Zero duplicated hard-coded subnormal threshold literals remain anywhere in the audio processing states; 100% of subnormal flushes delegate to the single shared threshold and helper.
- **SC-005**: All pre-existing unit tests, pure-ASCII source verification, and cross-format plugin bundle generation continue to pass at 100% without altering any user-visible preset format or parameter identifier.

## Assumptions

- Scope covers exactly the four approved audit follow-ups (`P1`, `P6`, `P2`, `P4`) prior to cutting release `v0.4.0`.
- Audit item `P3` (control-rate coefficient decimation under continuous automation) is explicitly deferred because worst-case CPU load is already low (~1.2% of a core at 48 kHz) and decimation risks audible stepping artifacts.
- Audit item `P5` (checking whether live preset switching produces an audible click in Reaper) remains a manual listening verification step; if a click is later confirmed, it will follow the dedicated bug-assessment workflow.
- Standard Windows continuous-integration runners use the native platform toolchain that supports real-time allocation guards in debug test builds.
- The standalone audit report file (`AUDIT-TEMPS-REEL.md`) is an external input reference and is not modified as part of this feature unless explicitly requested.
