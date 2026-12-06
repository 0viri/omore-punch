# Architecture Technique — Omore Punch

## 1. Vue d'Ensemble Monolithique
L'intégralité du code source d'`Omore Punch` réside dans `src/lib.rs` afin de simplifier l'audit temps réel, les tests unitaires et la maintenance assistée par IA.

Le fichier est structuré en blocs logiques isolés :
1. **`StereoPunchDsp` & `DspConfig` :** Moteur DSP pur, sans dépendance à l'interface ni au wrapper hôte.
2. **`MeterTelemetry` :** Structure de communication inter-threads non bloquante (thread audio -> UI & metering hôte DAW) basée sur `AtomicU32` (conversions `f32::to_bits` / `f32::from_bits`) et `AtomicBool` avec `Ordering::Relaxed`.
3. **`OmorePunchParams`, `sanitize_plugin_state`, `PeakMeterBallistics` & `OmorePunch` :** 18 paramètres DAW (dont `oversampling` : `1x` / `2x` / `4x`), rétrocompatibilité/sanitisation d'état (`Plugin::filter_state`), déclaration automatique de latence PDC (`0` / `31` / `39` échantillons via `set_latency_samples`), balistique de vu-mètres précalculée (`85 ms`) et implémentation des traits `Plugin`, `ClapPlugin` et `Vst3Plugin` de `nih-plug`.
4. **`draw_omore_punch_ui` :** Interface graphique `egui` (`900x650` px avec `ScrollArea` de secours) à 60 FPS, avec badge `[DEV <hash>]` sur les builds `-dev`, bouton `[BYPASS: OFF/ON]`, profils `Release Mode:`, sélecteur `Oversampling:` (`[1x]`, `[2x]`, `[4x]` + `Latency: X spl`), `[Gain Match: OFF/ON]` + `Trim`, et jauge de réduction de gain descendante (`0.0 dB` vers `-24.0 dB`).
5. **`mod clap` & `mod vst3` :** Proxys locaux C/COM autour des wrappers `nih-plug` exposant le metering de réduction de gain natif DAW (`clap.gain-adjustment-metering/0` et `PreSonus::IGainReductionInfo`), la resynchronisation explicite de l'hôte après chargement d'état (`clap_host_params::rescan` / `IComponentHandler::restart_component`) ainsi que la délégation native de la latence (`clap.latency` / `IAudioProcessor::get_latency_samples`).
6. **`mod tests` :** Suite de tests unitaires DSP, UI, sanitisation d'état et ABI VST3/CLAP (complétée par les tests de `xtask/src/main.rs` via `cargo test --workspace --release`).

## 2. Garanties Temps Réel (`process`)
- **Zéro allocation mémoire :** La fonctionnalité `assert_process_allocs` de `nih-plug` est activée pour garantir qu'aucune allocation sur le tas (`Vec`, `String`, `Box`, `format!`) n'a lieu dans le thread audio.
- **Zéro verrou bloquant :** Aucune primitive `Mutex` ou `RwLock` n'est utilisée dans le thread audio (`process()`, `StereoPunchDsp`, `PeakMeterBallistics`) ni dans les callbacks de lecture de télémétrie hôte.
- **Précalcul des coefficients :** Les coefficients balistiques (`attack_coeff`, `release_coeff`, auto-release dual-stage), le coefficient du filtre passe-haut de Sidechain (`sc_hpf_coeff`), les coefficients biquads `f64` de l'EQ 3 bandes (`eq_low_cut`, `eq_mid_cut`, `eq_high_shelf`), les constantes `Gain Match`, les rampes `Bypass` (`10 ms`), `Low Cut` (`15 ms`), `Auto Makeup` (`15 ms`) et `Clipper Mode` (`10 ms`), ainsi que la décroissance `PeakMeterBallistics` (`85 ms`) sont précalculés hors `process()` ou mis en cache et invalidés uniformément via `apply_sample_rate_change()`. Les coefficients des filtres FIR demi-bande du suréchantillonneur clipper (`OS_STAGE1_COEFFS`, `OS_STAGE2_COEFFS`) sont des constantes `const` `f64` avec tampons circulaires fixes en puissance de 2 (`HalfBand2xChannel`, `StereoClipperOversampler`, `StereoDelayLine<64>` pour le chemin sec et `StereoDelayLine<128>` pour le préchauffage FIR à chaud).
- **Protection Anti Auto-Mute Reaper :** `flush_denormal()` / `flush_denormal_f64()` (`1.0e-20`) et `sanitize_sample()` filtrent systématiquement les `NaN`, `Inf`, dépassements `> f32::MAX` et dénormaux à l'entrée, à la sortie et sur tous les états internes (biquads, HPF sidechain, suréchantillonneur FIR, ligne à retard sèche, enveloppes, Gain Match, vu-mètres), avec un clamp matériel strict dans `[-4.0, 4.0]` (~`+12 dBFS`).
- **Frontière Temps Réel de `Plugin::filter_state` (`sanitize_plugin_state`) :** la sanitisation d'état alloue sur le tas (`BTreeMap`, `String`) lors du chargement de presets ou de projets par l'hôte, qui s'exécute sur le thread principal. L'éditeur `egui` ne doit **jamais** appeler `GuiContext::set_state` pendant la lecture (par exemple pour un futur navigateur de presets intégré), car `nih-plug` exécute ce chemin sur le thread audio en fin de `process()` sous `permit_alloc` (masquant ces allocations même en build debug).

## 3. Chaîne de Traitement Audio (Ordre des Opérations)
```text
Entrée Stéréo (L/R)
   |
   +---> [Sanitize & Denormal Flush [-4.0, 4.0]] --> [Delay Line DRY (0/31/39 spl)]
            |                                                      |
            v                                                      |
   [1. Input Trim (-12..+12 dB)]                                   |
            |                                                      |
            +---> [1b. Sidechain HPF 1er Ordre (20..250 Hz)]       |
            |              |   (Chemin détection uniquement)       |
            |              v                                       |
            |     [2. Détecteur Crête Stéréo max(|L|, |R|)]        |
            |              |                                       |
            |              v                                       |
            |     [3. Calcul Cible GR (Threshold / Ratio)]         |
            |              |                                       |
            |              v                                       |
            |     [4. Enveloppe Attack / Release]                  |
            |              |   (Manual ou Auto-Release Dual-Stage :|
            |              |    Auto Tight / Auto Punch / Auto Glue)|
            |              v                                       |
            |     [5. Auto-Makeup (35%, rampe 15 ms) + Makeup]     |
            |              |                                       |
            +<-------------+ (Gain appliqué au signal plein spectre)
            |                                                      |
            v                                                      |
   [5b. Drum Bus EQ f64 (Low Cut / 500Hz Cut / High Shelf)]        |
            |                                                      |
            v                                                      |
   [6. Clipper Final + Suréchantillonnage FIR 1x/2x/4x (0/31/39)]  |
            |                                                      |
            v                                                      v
       Signal WET (L/R) ------------------------------> [7. Mix Parallèle Dry/Wet]
                                                                   |
                                                                   v
                                              [8. Gain Match RMS 400ms (Hold -60 dBFS)]
                                                                   |
                                                                   v
                                              [9. Soft-Bypass (prime L + rampe 10 ms)]
                                                                   |
                                                                   v
                                              [Sanitize & Safety Clamp [-4.0, 4.0]]
                                                                   |
                                                                   v
                                                          Sortie Stéréo (L/R)
```

## 4. Contrats FFI & Maintenance des Proxys (`mod clap` / `mod vst3`)
- **Invariants `unsafe` documentés et vérifiés en CI :** `mod clap` et `mod vst3` activent `#![warn(clippy::undocumented_unsafe_blocks)]`, et `#![warn(unsafe_op_in_unsafe_fn)]` est activé sur `mod clap` ainsi que sur les implémentations `Factory` (`IPluginFactory`, `IPluginFactory2`, `IPluginFactory3`) de `mod vst3` (les délégations COM d'une ligne de `Vst3GainReductionProxy` partagent l'invariant documenté sur `self.inner`). La CI (`.github/workflows/build.yml`) applique ces règles via `cargo clippy --workspace --lib --bins -- -D warnings`.
- **Remise de télémétrie par thread-local (`LAST_CREATED_TELEMETRY`) :** les proxys CLAP et VST3 supposent que `nih-plug` appelle `OmorePunch::default()` exactement une fois, de façon synchrone, sur le thread appelant lors de `ClapWrapper::new` et `Vst3Wrapper::new`. À chaque mise à jour de `nih-plug`, vérifier que ce contrat reste intact : `take_created_telemetry_or_fallback()` émet `nih_debug_assert_failure!` (non-paniquant dans un DAW en build debug, paniquant en tests unitaires) et `nih_warn!` en release en cas de repli inattendu, et les tests d'ABI (`test_clap_gain_adjustment_metering_abi_and_closed_ui`, `test_vst3_gain_reduction_info_abi_and_closed_ui`) valident la parité du GR hôte.
