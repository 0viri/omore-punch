# Data Model & Internal State: Real-Time Audit Hardening

**Feature**: `009-realtime-audit-hardening`
**Date**: 2026-11-28
**Spec**: [spec.md](./spec.md)

No persistent DAW parameters, preset schema fields, or atomic telemetry fields are added or altered by this feature. All state additions are internal to `StereoPunchDsp` and test fixtures in `src/lib.rs`.

## 1. `StereoPunchDsp` Gain Cache Fields

| Field | Type | Default / Init | Invariant / Validation Rule |
|---|---|---|---|
| `cached_input_db` | `f32` | `0.0` (finite) | Always finite; stores last evaluated finite `cfg.input_db` (non-finite inputs map to `0.0`). |
| `cached_input_gain` | `f32` | `1.0` (`db_to_lin(0.0)`) | Always finite and positive; recomputed via `db_to_lin(db)` only when `db != cached_input_db` (with fallback `1.0` if `powf` overflows). |
| `cached_ceiling_db` | `f32` | `0.0` (finite) | Always finite; stores last evaluated finite `cfg.ceiling_db` (non-finite inputs map to `0.0`). |
| `cached_ceiling_lin` | `f32` | `1.0` (`db_to_lin(0.0).max(1.0e-4)`) | Always finite and `>= 1.0e-4`; recomputed via `db_to_lin(db).max(1.0e-4)` only when `db != cached_ceiling_db` (with fallback `1.0` if `powf` overflows). |

### State Transitions

- **Stationary sample** (`input_db.is_finite() && input_db == cached_input_db`): cache hit; zero transcendental calls.
- **Parameter change** (`db != cached_input_db`): cache miss; update `cached_*_db` and recompute linear factor immediately.
- **Non-finite input** (`!input_db.is_finite()`): map `db = 0.0`; updates cache cleanly to neutral `1.0` without latching `NaN`/`Inf`; subsequent finite inputs immediately re-trigger update.
- **Reset / Sample-rate change**: `input_gain` and `ceiling_lin` are sample-rate independent and always validated against `cfg` on each sample, so cached values remain coherent across `reset()` and `set_sample_rate()`.

## 2. Uniform Subnormal Flushing Helpers

| Helper | Input Domain | Output Rule | Applied States |
|---|---|---|---|
| `flush_denormal(x: f32) -> f32` | Signed `f32` | Returns `x` if `x.is_finite() && x.abs() > DENORMAL_FLUSH_THRESHOLD`, else `0.0` (`+0.0`). | `sanitize_sample`, `StereoBiquad` (`z1_l`, `z2_l`, `z1_r`, `z2_r`), sidechain HPF (`sc_prev_in_*`, `sc_prev_out_*`), active `gm_gain_db` (followed by `.clamp(GAIN_MATCH_MIN_DB, GAIN_MATCH_MAX_DB)`), `PeakMeterBallistics`. |
| `flush_non_negative_denormal(x: f32) -> f32` | Non-negative `f32` | If `x > 0.0`, delegates to `flush_denormal(x)`; else returns `0.0` (`+0.0`). | `auto_slow_gr_db`, `env_gr_db`, `gm_presence_ms`, `gm_in_ms`, `gm_post_ms`. |

### Preserved Functional Cutoff (Distinct from Subnormal Flush)

- When `cfg.gain_match == false`, `gm_gain_db` decays multiplicatively via `gm_off_slew_coeff` and snaps to `0.0` when `!self.gm_gain_db.is_finite() || self.gm_gain_db.abs() < 1.0e-5`. This functional dB snap threshold is intentionally kept distinct from `DENORMAL_FLUSH_THRESHOLD` (`1.0e-20`).

## 3. CLAP Automation Test Fixtures (`mod tests` only)

| Struct | Purpose | Constraints |
|---|---|---|
| `TestClapEventHeader` (`#[repr(C)]`) | Binary-compatible mirror of `clap_event_header` (`size`, `time`, `space_id`, `type_`, `flags`). | Test-only; stack/slice allocated before `process()`. |
| `TestClapEventParamValue` (`#[repr(C)]`) | Binary-compatible mirror of `clap_event_param_value` (`header`, `param_id`, `cookie`, `note_id`, `port_index`, `channel`, `key`, `value`). | Sorted by non-decreasing `header.time` within each block. |
| `TestClapParamEventSlice` | Zero-allocation view (`ptr`, `len`) passed through `TestClapInputEvents.ctx` to `size()` / `get()` callbacks. | Must perform zero allocations inside CLAP `process()` callbacks (`assert_no_alloc`). |
