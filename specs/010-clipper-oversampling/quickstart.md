# Quickstart Validation Guide: Suréchantillonnage du clipper (`010-clipper-oversampling`)

**Date :** 2026-12-05  
**Branche :** `feat/010-clipper-oversampling`  
**Références :** [spec.md](./spec.md), [data-model.md](./data-model.md), [dsp-and-host-contract.md](./contracts/dsp-and-host-contract.md)

## Prérequis

- Chaîne Rust (édition 2021) avec `cargo` et `clippy` installés.
- Dépôt sur la branche `feat/010-clipper-oversampling`.

## 1. Contrôle ASCII pur (`GEMINI.md` 2.2)

```bash
LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs
```

**Attendu :** aucune sortie (code de retour `1` de `grep`).

## 2. Tests DSP, ABI et UI dédiés au suréchantillonnage

```bash
cargo test --workspace --release -- oversampling
cargo test --workspace --release -- test_ui_layout_column_widths_fit_window test_filter_state_ test_preset_json_portability_and_backward_compat
```

**Attendu :**
- Réduction du repliement spectral sur `7 kHz @ +6 dB` (`48 kHz`) conforme à SC-001 (`Hard Clip` : `2x <= −35 dB`, `4x <= −45 dB` ; `Soft Clip` : `2x <= −42 dB`, `4x <= −67 dB`).
- Symétrie impulsionnelle exacte et latence entière (`0`, `31`, `39`), transparence bit-exacte retardée à `Mix = 0 %` et en `Bypass` global, planéité `±0,2 dB` en `Mix = 50 %` (`20 Hz–18 kHz` @ `48 kHz+`, `20 Hz–16 kHz` @ `44,1 kHz`), constance de latence sur `ClipperMode`, transitions sans clic (y compris sortie de `Bypass` global en `2x`/`4x`), détection `[CLIP]` inter-échantillons et sanitisation `NaN`/`Inf`/dénormaux (`44,1` à `192 kHz`).
- Exposition VST3 (`get_latency_samples` + `set_state` / `get_state`) et CLAP (`clap.latency` + `clap.state`) vérifiées à `0`, `31` et `39` échantillons, et rétrocompatibilité des états anciens sans clé `"oversampling"` (`1x`).
- Mise en page `egui` dans `900x650` sans débordement.

## 3. Suite complète & lint strict (règles `GEMINI.md` 5 & 6)

```bash
cargo test --workspace
cargo test --workspace --release
cargo clippy --workspace --lib --bins -- -D warnings
```

**Attendu :** 100 % des tests verts en debug (`assert_process_allocs` actif) et en release (`omore-punch` + `xtask`), `0 warnings` sous `clippy`.

## 4. Génération des bundles release VST3 & CLAP

```bash
cargo run --package xtask --release -- bundle omore-punch --release
ls -la "target/bundled/" "target/bundled/Omore Punch.vst3/Contents/Resources/"
```

**Attendu :** production de `target/bundled/Omore Punch.clap` et `target/bundled/Omore Punch.vst3` (incluant `Contents/Resources/moduleinfo.json`).

## 5. Vérification manuelle dans Reaper (optionnel, post-installation)

1. Installer les bundles via `./build.sh` (Linux) ou `.\build.ps1` (Windows).
2. Charger `Omore Punch` (VST3 et CLAP) sur un bus batterie dans Reaper.
3. Vérifier dans la section `2. OUTPUT CLIPPER & PARALLEL MIX` que `Oversampling` démarre sur `[1x]` avec `Latency: 0 spl` (PDC Reaper = `0 spl`).
4. Basculer sur `[2x]` puis `[4x]` : vérifier que la PDC affichée dans Reaper passe à `31 spl` puis `39 spl`, que le mix parallèle à `50 %` reste parfaitement en phase, et que le basculement `Soft Clip / Hard Clip / Bypass` ne provoque ni clic ni saut de PDC.
5. Sauvegarder et rouvrir le projet : le mode d'oversampling et la latence correspondante sont restaurés à l'identique.
