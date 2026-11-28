# Quickstart Validation Guide: Real-Time Audit Hardening

**Feature**: `009-realtime-audit-hardening`
**Date**: 2026-11-28
**Spec**: [spec.md](./spec.md) | **Plan**: [plan.md](./plan.md)

## Prerequisites

- Rust stable toolchain installed (`cargo`, `rustc`)
- Linux x86_64 X11/GL dev libraries (or Windows 11 x86_64 MSVC toolchain)
- Checked out on branch `feat/009-realtime-audit-hardening`

## Validation Steps

### 1. Pure-ASCII Compliance Gate

```bash
if LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs; then
  echo "ERROR: Non-ASCII characters found"
  exit 1
fi
```

**Expected outcome**: Zero matches; exit code `0`.

### 2. Uniform Subnormal Threshold Audit (P6)

```bash
grep -n "1\.0e-20\|1e-20\|sanitize_biquad_state" src/lib.rs
```

**Expected outcome**: Only the single constant definition `const DENORMAL_FLUSH_THRESHOLD: f32 = 1.0e-20;` matches; zero duplicated literals and zero occurrences of `sanitize_biquad_state`.

### 3. Debug Workspace Tests with `assert_process_allocs` Active (P1, P2, P6)

```bash
cargo test --workspace
```

**Expected outcome**:
- All plugin unit tests (including `test_clap_sample_accurate_automation_rt_safe`, `test_cached_input_and_ceiling_gains_tracking_and_safety`, and `test_uniform_denormal_flush_across_all_dsp_states`) and all `xtask` unit tests pass.
- Zero `assert_no_alloc` aborts during steady-state and mid-buffer CLAP automation processing.

### 4. Optimized Release Workspace Tests

```bash
cargo test --workspace --release
```

**Expected outcome**: 100% of plugin and `xtask` unit tests pass in release mode.

### 5. Cross-Format Bundling (`VST3` + `CLAP`)

```bash
cargo run --package xtask --release -- bundle omore-punch --release
ls -la "target/bundled/Omore Punch.clap" "target/bundled/Omore Punch.vst3/Contents/Resources/moduleinfo.json"
```

**Expected outcome**: Both `Omore Punch.clap` and `Omore Punch.vst3` (including `Contents/Resources/moduleinfo.json`) are generated cleanly without warnings or errors.

### 6. Documentation & CI Workflow Verification (P1, P4)

- Verify `.github/workflows/build.yml` executes both `cargo test --workspace` (debug) and `cargo test --workspace --release` across `ubuntu-22.04` and `windows-latest`.
- Verify `ARCHITECTURE.md` Section 2 and the doc comments on `sanitize_plugin_state` / `Plugin::filter_state` in `src/lib.rs` explicitly document the non-real-time allocation boundary for UI-triggered state restoration.
- Verify `Cargo.toml` version remains `0.3.1-dev` and `CHANGELOG.md` documents notable changes under `## [Unreleased]`.
