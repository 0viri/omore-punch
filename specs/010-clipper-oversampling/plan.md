# Implementation Plan: Suréchantillonnage à phase linéaire du clipper de sortie

**Branch**: `feat/010-clipper-oversampling` | **Date**: 2026-12-05 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `specs/010-clipper-oversampling/spec.md`

## Summary

Réduire le repliement spectral de l'étage clipper (`Soft Clip` et `Hard Clip`, constat D4 de l'audit DSP) via un **suréchantillonnage FIR demi-bande polyphase à phase linéaire en cascade** (`1x` Off par défaut, `2x` = 1 étage `M1 = 16`, `4x` = 2 étages `M1 = 16 + M2 = 8` avec alignement d'un échantillon à cadence `2x`), donnant des latences entières exactes de `0`, `31` (`0,65 ms` @ `48 kHz`) et `39` échantillons (`0,81 ms` @ `48 kHz`), une symétrie impulsionnelle exacte (`0.000e+00`), un alignement bit-exact du chemin sec (`StereoDelayLine<64>`) pour le mix parallèle (`±0,0002 dB` à `50 %`), le `Bypass` global et le `Gain Match`, une déclaration automatique de latence VST3/CLAP via `nih-plug`, et un sélecteur ASCII `[1x] [2x] [4x]` + indicateur `Latency: X spl` intégré dans l'espace libre à droite des potentiomètres de la section `2. OUTPUT CLIPPER & PARALLEL MIX` (`0 px` de hauteur ajoutée).

## Technical Context

**Language/Version**: Rust (Edition 2021)  
**Primary Dependencies**: `nih-plug` (révision `de42101`, feature `assert_process_allocs` activée), `nih_plug_egui`, `xtask` (bundling VST3/CLAP)  
**Storage**: État de session / presets JSON sérialisés par `nih-plug` et normalisés par `sanitize_plugin_state()`  
**Testing**: `cargo test --workspace` (debug avec `assert_process_allocs`) et `cargo test --workspace --release` (`omore-punch` + `xtask`), `cargo clippy --workspace --lib --bins -- -D warnings`, contrôle ASCII `LC_ALL=C grep`, bundling `xtask`  
**Target Platform**: Reaper sur Linux (Debian 13 x86_64) et Windows 11 (x86_64), formats VST3 et CLAP  
**Project Type**: Plugin audio VST3/CLAP monolithique (`src/lib.rs`) + outil de bundling (`xtask/`)  
**Performance Goals**: ~66 MACs/trame stéréo en `2x` et ~134 MACs/trame stéréo en `4x` (~25–50 ns sur x86_64), `0` coût en `1x` et `0` coût FIR en bypass global établi ; rafraîchissement UI `60 FPS`  
**Constraints**: Thread audio temps réel strict (zéro allocation/désallocation, zéro verrou, coefficients `const` précalculés, tampons circulaires fixes puissance de 2 en pile/struct, flush dénormaux `<= 1e-20`, safety clamp `[-4.0, +4.0]`), `src/lib.rs` 100 % ASCII pur, fenêtre UI `900x650` sans débordement  
**Scale/Scope**: Ajout d'un paramètre enum (`oversampling`, 18 paramètres au total), 3 structures DSP internes (`HalfBand2xChannel`, `StereoClipperOversampler`, `StereoDelayLine`), intégration UI dans la section 2, tests unitaires DSP/ABI/UI, mise à jour de `USER_GUIDE.md`, `ARCHITECTURE.md` et `CHANGELOG.md`

## Constitution Check

*GATE: Checked before Phase 0 research and re-verified after Phase 1 design.*

| Principe | Contrôle Pré-Design | Contrôle Post-Design | Justification / Vérification |
|---|---|---|---|
| **I. Monolithic Single-File Architecture** | PASS | PASS | Tout le code plugin (`Oversampling`, `HalfBand2xChannel`, `StereoClipperOversampler`, `StereoDelayLine`, intégration `StereoPunchDsp`, `OmorePunchParams`, `OmorePunch`, UI `egui`, tests) rejoint son bloc logique dans `src/lib.rs`. `StereoPunchDsp` reste 100 % indépendant de l'UI et du wrapper hôte. |
| **II. Pure ASCII Source** | PASS | PASS | Tous les symboles, commentaires et chaînes UI ajoutés dans `src/lib.rs` (`Oversampling:`, `[1x]`, `[2x]`, `[4x]`, `Latency: X spl`) sont en anglais ASCII strict. Contrôlé par `LC_ALL=C grep -n '[^[:print:][:space:]]' src/lib.rs`. |
| **III. Real-Time Audio Thread Safety** | PASS | PASS | Tampons circulaires fixes (`[f64; 32]`, `[f64; 16]`, `[f64; 8]`, `[f32; 64]`), zéro `Vec`/`Box`/`String`, zéro verrou ; coefficients FIR `const` précalculés (`OS_STAGE1_COEFFS`, `OS_STAGE2_COEFFS`) ; `context.set_latency_samples()` dans `nih-plug` utilise uniquement un `AtomicU32::swap` lock-free. Relecture RT obligatoire prévue. |
| **IV. Signal Sanitization & Safety Clamp** | PASS | PASS | Toutes les entrées et états `f64` des étages demi-bande sont protégés contre `NaN`/`Inf`, dépassement `> f32::MAX as f64` et dénormaux (`<= 1e-20`), les sorties passent par `flush_denormal()` puis par le `sanitize_sample()` final (`[-4.0, +4.0]`), et `dry_delay` ne stocke que des échantillons déjà sanitisés. |
| **V. Mandatory DSP & Workspace Unit Tests** | PASS | PASS | Nouveaux tests numériques dédiés (repliement `7 kHz @ +6 dB` en `1x/2x/4x` Hard & Soft, symétrie impulsionnelle exacte `31`/`39`, bit-exact `Mix=0%` & `Bypass`, planéité `Mix=50%`, constance de latence sur `ClipperMode`, préchauffage unbypass sans clic, `[CLIP]` inter-échantillons, sanitisation `NaN`/`Inf`/dénormaux `44.1–192 kHz`, ABI VST3/CLAP `latency` & `state`, layout UI `900x650`). |
| **VI. Single-Source Versioning** | PASS | PASS | Aucune modification de version dans `Cargo.toml` (reste `0.4.1-dev` jusqu'à release) ; entrée `Ajouté` dans `CHANGELOG.md` sous `## [Unreleased]`. |
| **Platform, Format & GUI Constraints** | PASS | PASS | Proxys `mod vst3` (`get_latency_samples`) et `mod clap` (`CLAP_EXT_LATENCY`) délèguent déjà la latence ; `sanitize_plugin_state` normalise `"oversampling"` avec repli `"1x"` ; UI `900x650` sans débordement (`0 px` de hauteur ajoutée). |

**Verdict Gate :** **PASS** (aucune violation, aucune dérogation nécessaire).

## Project Structure

### Documentation (this feature)

```text
specs/010-clipper-oversampling/
├── plan.md                              # Ce fichier (/speckit-plan)
├── research.md                          # Phase 0 : dimensionnement FIR, simulations, PDC, UI
├── data-model.md                        # Phase 1 : structures DSP, paramètres, transitions d'état
├── quickstart.md                        # Phase 1 : commandes de validation end-to-end
├── contracts/
│   └── dsp-and-host-contract.md         # Phase 1 : contrats DAW/ABI/DSP/UI
├── checklists/
│   └── requirements.md                  # Checklist qualité de spec.md
└── tasks.md                             # Phase 2 (/speckit-tasks — non créé ici)
```

### Source Code (repository root)

```text
src/
└── lib.rs                               # Fichier monolithique unique du plugin :
                                         #   - Bloc 1 (DSP pur) : Oversampling, constantes FIR,
                                         #     HalfBand2xChannel, StereoClipperOversampler,
                                         #     StereoDelayLine, DspConfig, StereoPunchDsp
                                         #   - Bloc 3 (Plugin/State) : OmorePunchParams,
                                         #     ENUM_PARAM_SPECS, OmorePunch (initialize/process)
                                         #   - Bloc 4 (UI egui) : draw_omore_punch_ui (section 2)
                                         #   - Bloc 6 (Tests) : tests DSP, ABI VST3/CLAP, state & UI

ARCHITECTURE.md                          # Mise à jour bloc DSP/latence/paramètres
USER_GUIDE.md                            # Documentation du contrôle Oversampling (1x / 2x / 4x)
CHANGELOG.md                             # Entrée ### Ajouté sous ## [Unreleased]
```

**Structure Decision**: Respect strict de l'architecture monolithique imposée par la constitution (Principe I) : tout le code Rust du plugin vit dans `src/lib.rs`, organisé dans les blocs logiques existants sans créer de sous-modules. Les proxys `mod vst3` et `mod clap` n'ont pas besoin de modification de logique (seuls des tests ABI de latence sont ajoutés dans `mod tests`), et `xtask/` reste inchangé.

## Design Overview (Phase 1 Synthesis)

1. **DSP Pur (`StereoPunchDsp`)** — détaillé dans [research.md](./research.md) et [data-model.md](./data-model.md) :
   - Deux étages FIR demi-bande symétriques fenêtrés Kaiser en `f64` (`M1 = 16, beta = 9.5`, `M2 = 8, beta = 10.0`) avec tampons circulaires fixes en puissance de 2 (`32/16/16/8`) et 1 échantillon de décalage `2x` en mode `4x` → latences entières exactes `0 / 31 / 39` échantillons et erreur de symétrie `0.000e+00`.
   - `StereoDelayLine<64>` aligne `(dry_l, dry_r)` sur `0 / 31 / 39` échantillons pour `Mix Dry/Wet`, `Gain Match` (`in_sq`) et `Bypass` global ; en `1x`, court-circuit direct à coût nul.
   - `resolve_clipper_weights()` + `eval_clipper_weighted()` conservent le fondu simplexe 3 modes `CLIPPER_XFADE_MS = 10.0` (D2) évalué sur chaque sous-échantillon en `2x`/`4x`, gardant une latence constante sur `SoftClip / HardClip / Bypass` et détectant les crêtes inter-échantillons sur `[CLIP]`.
   - En bypass global établi, `clipper_os.reset()` s'exécute une seule fois (`bypass_settled = true`, zéro coût FIR en bypass) et arme `bypass_unbypass_prime_remaining = L` afin qu'au retour en mode actif le pipeline FIR soit rempli sur `L` échantillons (`<= 0,88 ms` à `44,1 kHz`) avant d'entamer la rampe soft-bypass de `10 ms` (zéro bosse de démarrage).
2. **Paramètre, État & Latence Hôte (`OmorePunchParams` / `OmorePunch`)** — détaillé dans [dsp-and-host-contract.md](./contracts/dsp-and-host-contract.md) :
   - `Oversampling` (`id = "oversampling"`, `"1x" / "2x" / "4x"`, défaut `"1x"`) ajouté à `OmorePunchParams` et `ENUM_PARAM_SPECS` (total `18` paramètres).
   - `OmorePunch::initialize()` et `OmorePunch::process()` synchronisent `context.set_latency_samples(latency)` via `reported_latency: u32`, propagé nativement en VST3 (`get_latency_samples` + `kLatencyChanged`) et CLAP (`clap.latency` + `clap_host_latency::changed`).
3. **UI `egui` (`draw_omore_punch_ui`, section 2)** :
   - Bloc vertical compact placé dans la moitié droite inutilisée (`~270 px`) de la rangée de potentiomètres de `2. OUTPUT CLIPPER & PARALLEL MIX` : `Oversampling:`, `[1x] [2x] [4x]` et `Latency: X spl` (`0 px` de hauteur ajoutée, 100 % ASCII, testé dans `900x650`).

## Complexity Tracking

*Aucune violation de la constitution — section non applicable.*
