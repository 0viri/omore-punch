# Changelog — Omore Punch

Toutes les modifications notables de ce projet sont documentées dans ce fichier.

## [Unreleased]

## [0.5.0] - 2026-12-05
### Ajouté
- **Suréchantillonnage FIR à phase linéaire du clipper de sortie (`010-clipper-oversampling`, D4) :**
  - Ajout du paramètre DAW rétrocompatible `oversampling` (`1x` Off par défaut, `2x`, `4x`) exposé en VST3/CLAP, sanitisé dans `sanitize_plugin_state()` (`18` paramètres au total, repli sûr vers `1x` pour les sessions et presets existants) et contrôlable en ASCII pur dans la section `2. OUTPUT CLIPPER & PARALLEL MIX` (`Oversampling:` `[1x]` `[2x]` `[4x]` et `Latency: 0/31/39 spl`, sans modifier la taille de fenêtre `900x650`).
  - Implémentation dans `StereoPunchDsp` (`src/lib.rs`) d'une cascade FIR demi-bande polyphase à phase linéaire en `f64` sans allocation (`HalfBand2xChannel`, `StereoClipperOversampler`, étages `M1 = 16` / `M2 = 8` fenêtrés Kaiser et registre d'alignement `2x`, latences entières exactes `0` / `31` / `39` échantillons) réduisant fortement le repliement spectral (`7 kHz @ +6 dB` à `48 kHz` : Hard Clip `−24,7 → −36,9 (2x) → −49,3 dB (4x)`, Soft Clip `−27,3 → −44,6 (2x) → −79,1 dB (4x)`), avec détection des crêtes inter-échantillons sur `[CLIP]`.
  - Alignement temporel exact du chemin sec par ligne à retard fixe `StereoDelayLine<64>` maintenue en continu pour `Mix Dry/Wet` (planéité `±0,2 dB` à `50 %`, bit-exact à `0 %`), `Gain Match` et `Bypass` global (avec préchauffage FIR de `L` échantillons au retour de bypass sans clic, préchauffage à chaud depuis l'historique pré-clipper `StereoDelayLine<128>` lors d'un changement de facteur en lecture sans trou de silence, et latence constante sur `Clipper Mode`), et déclaration PDC automatique aux hôtes VST3 (`get_latency_samples` / `kLatencyChanged`) et CLAP (`clap.latency`).

### Modifié
- **Durcissement et nettoyage des proxys FFI CLAP/VST3 :**
  - Documentation systématique des invariants `// SAFETY:` sur `mod clap` et `mod vst3`, activation de `#![warn(clippy::undocumented_unsafe_blocks)]` sur les deux modules (et de `#![warn(unsafe_op_in_unsafe_fn)]` sur `mod clap` et les implémentations `Factory` VST3), exécution de `cargo clippy --workspace --lib --bins -- -D warnings` en CI (`.github/workflows/build.yml`), et suppression des `unsafe impl Send`/`Sync` superflus sur `Vst3GainReductionProxy`.
  - Remplacement du repli silencieux `.unwrap_or_default()` sur la remise de télémétrie par thread-local (`LAST_CREATED_TELEMETRY`) par `take_created_telemetry_or_fallback()` (`nih_debug_assert_failure!` non-paniquant en DAW debug / paniquant en tests, et `nih_warn!` en release), avec documentation du contrat `nih-plug` dans `ARCHITECTURE.md` et tests unitaires dédiés.
  - Nettoyages FFI mineurs : mise à jour du commentaire d'en-tête sur `vst3_com::vtable!`, remplacement des identifiants d'extensions CLAP `b"...\0"` + `CStr::from_bytes_with_nul_unchecked` par des littéraux `c"..."` (proxy et tests), et remplacement de `std::mem::forget(wrapper)` par `let _ = Arc::into_raw(wrapper);` dans `clap_create_plugin()`.

### Corrigé
- **Suppression du sursaut de niveau en sortie de bypass sur attaque lente (`unbypass-gr-restart-burst`) :**
  - Maintien du détecteur feed-forward et des enveloppes (`env_gr_db`, `auto_slow_gr_db`, `sc_prev_*`) en suivi continu du signal d'entrée sanitisé pendant le bypass établi dans `StereoPunchDsp::process_sample()` (`src/lib.rs`), tout en ne réinitialisant qu'une seule fois à l'entrée du bypass établi (`bypass_settled`) les étages audio post-détecteur (`reset_bypassed_audio_stage_state()`). La transparence bit-exacte en bypass, la GR affichée à `0.0 dB` (UI et hôtes VST3/CLAP), l'absence de faux clip et le gel du `Gain Match` restent strictement préservés, tandis que le retour en mode actif avec attaque lente (`30 ms`, `−40 dB`, `20:1`, `Auto Makeup ON`) ne produit plus le sursaut de `+20 dB` sur `90 ms`.
- **Précision double (`f64`) des biquads EQ : élimination du bruit grave et de la dérive de coupure du `Low Cut` (`low-cut-f32-precision`) :**
  - Passage en double précision interne (`f64`) des coefficients (`BiquadCoeffs`), des registres d'état DF2T (`StereoBiquad`) et des calculs RBJ (`normalize_biquad_coeffs`, `calc_low_cut_coeffs`, `calc_mid_cut_coeffs`, `calc_high_shelf_coeffs`) dans `src/lib.rs`, avec seuil conjoint `DENORMAL_FLUSH_THRESHOLD_F64 = 1.0e-20`, flush uniforme de sortie via `flush_denormal(raw_y as f32)` et remise à zéro immédiate de l'état en cas de dépassement de la plage `f32::MAX` (évitant qu'un état `f64` corrompu ne laisse le filtre muet). Le rapport signal/bruit stéréo d'une tonalité `1 kHz` à `−20 dBFS` sous `Low Cut 21 Hz` remonte au-delà de `120 dB` (contre `72,8 dB` à `48 kHz` et `54,6 dB` à `192 kHz` en `f32`) et la coupure `−3 dB` reste exacte à `±0,5 %` jusqu'à `192 kHz`.
- **Suppression des clics au basculement d'`Auto Makeup` et de `Clipper Mode` (`unsmoothed-makeup-clipper-switch`) :**
  - Ajout d'une rampe d'activation `smoothstep` (`AUTO_MAKEUP_RAMP_MS = 15.0`, lisse `C1` aux bornes et continue `C0` en amplitude sur inversion mi-rampe) sur `Auto Makeup` dans `StereoPunchDsp` (`src/lib.rs`), précalculée sur changement de fréquence d'échantillonnage et alignée dès le premier échantillon après `reset()`, éliminant les sauts de gain instantanés (jusqu'à ±13,3 dB) tout en conservant une exactitude statique à `0,000 dB` une fois stabilisée.
  - Ajout d'un fondu enchaîné par simplexe 3 modes (`CLIPPER_XFADE_MS = 10.0`, `smoothstep` `C1` aux bornes et continu `C0` en amplitude sur inversion mi-rampe ou bascule rapide 3 modes) dans `StereoPunchDsp::process_clipper()` entre `SoftClip`, `HardClip` et `Bypass` : coût nul et bit-exact en régime établi, respect strict du plafond en `SoftClip <-> HardClip` (avec garde anti-arrondi 1 ULP), rampe douce depuis l'entrée non écrêtée vers le plafond sur `Bypass -> SoftClip/HardClip`, et témoin `clipped` fidèle à la présence effective d'une courbe d'écrêtage active pendant le fondu.
- **Suppression des clics au retour en position neutre des bandes d'EQ (`eq-band-bypass-click`) :**
  - Remplacement de la coupure binaire `bypass + reset()` de `StereoBiquad` (`src/lib.rs`) par une extinction naturelle à gain unitaire exact (`b0 = 1, b1 = a1, b2 = a2`, récurrence découplée `-a1 * z1 + z2`, `-a2 * z1`) pour `500Hz Cut` et `High Shelf` sous `|gain| < 1e-3 dB`, avec remise à zéro conjointe de la paire d'états `(z1, z2)` (`flush_state_pair`) afin d'éviter tout cycle limite à ~`2e-20` lorsque `|a1| > 1` (ex. `High Shelf` à `96 kHz`) tout en garantissant l'absence de dénormaux et la convergence bit-exacte vers `0.0`.
  - Ajout d'un fondu enchaîné linéaire sec/filtré de `15 ms` (`EQ_LOW_CUT_BYPASS_RAMP_MS`) autour du seuil de bypass `20.5 Hz` du `Low Cut`, avec maintien des derniers coefficients actifs pendant la descente, cohérence du cache lors d'un réengagement ou d'un changement de fréquence d'échantillonnage, et transparence bit-exacte une fois la rampe stabilisée.
- **Fuite des vtables COM sur le chemin d'erreur de `Factory::create_instance()` VST3 (`vst3-create-instance-leak`) :**
  - Transfert immédiat de `Vst3GainReductionProxy::allocate(...)` vers un pointeur brut via `Box::into_raw` puis appel systématique à `(*proxy_ptr).release()` dans `mod vst3::Factory::create_instance()` (`src/lib.rs`), garantissant la libération complète des 8 vtables `vst3-com`, du proxy et du wrapper interne lorsqu'un hôte demande un `IID` non supporté (sans laisser de `Box` dangling sur la pile).
- **Provenance du pointeur CLAP remis à l'hôte (`clap-pointer-provenance`) :**
  - Remplacement de `&(*Box::into_raw(boxed)).plugin` par `Box::into_raw(boxed) as *const clap_plugin` dans `mod clap::clap_create_plugin()` (`src/lib.rs`) afin de conserver la provenance complète sur toute l'allocation `ClapGainReductionBox` pour l'ensemble des callbacks et la libération via `Box::from_raw`, avec verrouillage à la compilation de l'invariant `offset_of!(ClapGainReductionBox, plugin) == 0`.

## [0.4.0] - 2026-11-28
### Ajouté
- **Licence officielle `GPL-3.0-or-later` :**
  - Ajout du fichier `LICENSE` (GNU General Public License v3.0) à la racine du dépôt, en-tête SPDX dans `src/lib.rs`, alignement de `xtask/Cargo.toml`, documentation dans `README.md` et inclusion automatique de `LICENSE` dans les archives `.zip` de release Windows et Linux.
- **Support complet des presets utilisateur Reaper (`008-reaper-presets`) :**
  - Implémentation de `Plugin::filter_state` (`sanitize_plugin_state`) pour garantir la rétrocompatibilité à 100 % des projets et presets antérieurs (remplissage des paramètres absents par leurs valeurs par défaut, bornage strict des flottants hors limites ou non finis, normalisation des enums et nettoyage des clés obsolètes/`editor-state`).
  - Resynchronisation explicite de Reaper après chaque chargement de preset ou d'état en **CLAP** (`clap_host_params::rescan(CLAP_PARAM_RESCAN_VALUES)`) et en **VST3** (`IComponentHandler::restart_component(RestartFlags::kParamValuesChanged)`), accompagnée de la remise à zéro automatique de `Max GR` et du témoin `CLIP` même lorsque le plugin est inactif.
- **Bouton Bypass Global (`008-bypass-button`) :**
  - Ajout du paramètre DAW officiel `bypass` (`OFF` par défaut, via `BoolParam::make_bypass()`), exposé en **VST3** (`kIsBypass`) et **CLAP** (`CLAP_PARAM_IS_BYPASS`), automatisable, rétrocompatible et synchronisé de manière bidirectionnelle avec le bouton Bypass natif de Reaper.
  - Implémentation dans `StereoPunchDsp` d'un *soft bypass* sans clic par rampe linéaire précalculée de `10 ms` avec transparence bit-exacte en bypass établi sous protection `sanitize_sample()`, gel de la correction et des accumulateurs du `Gain Match` pendant le contournement, remise à `0.0 dB` de la réduction de gain instantanée (UI et hôte DAW), absence de faux déclenchement de clip, et conservation des valeurs mémorisées (`Max GR`, `Peak GR Hold`, `[CLIP: ACTIVE]`) pour la comparaison A/B.
  - Ajout du bouton `[BYPASS: OFF]` / `[BYPASS: ON]` en ASCII pur dans la barre d'en-tête (à gauche de `[CLIP: ...]`), atténuation visuelle (`opacity = 0.55`) des contrôles de traitement sans bloquer leur édition, ajustement de la fenêtre à `900x650` px pour préserver tous les libellés d'en-tête sur une ligne, et ajout des tests unitaires DSP, ABI et `egui` dédiés.
- **Metering natif de Gain Reduction DAW (`007-gain-reduction-metering`) :**
  - Exposition de la télémétrie native **VST3** (`PreSonus::IGainReductionInfo`) et **CLAP** (`clap.gain-adjustment-metering/0`) via des proxys locaux autour des wrappers `nih-plug` dans `src/lib.rs`, pour l'affichage en temps réel de la jauge jaune de réduction de gain dans les tranches de mixage Reaper (MCP/TCP) sous Linux et Windows.
  - Lecture lock-free de l'enveloppe brute du compresseur (`[-24.0, 0.0]` dB), isolée par instance et indépendante du make-up gain, de l'EQ, du clipper, du mix parallèle Dry/Wet, du Gain Match et de l'état d'ouverture de l'éditeur UI, avec remise à `0.0 dB` lors des événements de cycle de vie (`reset`, `initialize`, `set_processing(false)`, `set_active(false)`, `stop_processing`, `deactivate`).
- **Fonction Gain Match Automatique (`006-gain-match`) :**
  - Ajout du paramètre DAW rétrocompatible `gain_match` (`OFF` par défaut) et d'un étage de compensation stéréo lié en toute fin de chaîne (post-Compression, post-Drum Bus EQ, post-Output Clipper et post-Mix parallèle, juste avant le safety clamp).
  - Mesure feed-forward par double enveloppe RMS appariée (`400 ms`) entre l'entrée brute (avant `Input Trim`) et le signal post-traitement, avec lissage doux (`150 ms` actif, `35 ms` au retour sur `OFF`), bornage `[-24.0, +24.0]` dB et détecteur de présence (`50 ms` à `-60 dBFS`) figeant (`Hold`) la compensation sur les silences pour préserver les transitoires et éviter l'amplification du bruit de fond.
  - Ajout du bouton `[Gain Match: OFF]` / `[Gain Match: ON]` et de l'affichage en temps réel `Trim: +0.0 dB` dans la section `4. GAIN REDUCTION & STEREO BUS METERING` (avec ajustement de `UI_METER_HEIGHT` à `384.0` px) ainsi que des tests unitaires DSP et `egui` dédiés.
- **Métadonnées statiques des bundles VST3 & CLAP (`005-plugin-bundle-metadata`) :**
  - Génération automatique de `Contents/Resources/moduleinfo.json` dans le bundle VST3 lors du bundling `xtask` (exposant `Name = Omore Punch`, `Version` issue de `Cargo.toml`, `Vendor = Omore`, `CID`, et `Sub Categories = ["Fx", "Dynamics", "Distortion", "Stereo"]` pour les gestionnaires de plugins comme Plugoff).
  - Embarquement des ressources PE `VS_VERSION_INFO` dans les binaires Windows (`.vst3` et `.clap`) via `build.rs` et `winresource`, compatible avec les versions de développement suffixées `-dev`.
- **Profils d'Auto-Release Dual-Stage `Release Mode` (`004-compressor-auto-release`) :**
  - Ajout d'un sélecteur `ReleaseMode` à 4 états (`Manual` par défaut, `Auto Tight` `50/600 ms`, `Auto Punch` `80/800 ms`, `Auto Glue` `100/1200 ms`) exposé au DAW via le paramètre rétrocompatible `release_mode`.
  - Implémentation dans `StereoPunchDsp` d'une enveloppe de relâchement à deux étages style console SSL (intégrateur lent `auto_slow_gr_db` chargé en `180 ms` servant de plancher progressif à l'étage rapide), temps réel safe sans allocation ni appel `.exp()` par échantillon, avec protection anti-dénormaux/NaN et réinitialisation de l'intégrateur lors des changements de fréquence d'échantillonnage ou `reset()`.
  - Ajout de la rangée `Release Mode:` (`[Manual]`, `[Auto Tight]`, `[Auto Punch]`, `[Auto Glue]`) dans la section `1.`, atténuation visuelle et lecture `AUTO (<valeur>)` sur le potentiomètre `Release` lorsqu'un profil Auto est actif (tout en conservant l'édition manuelle pour pré-régler un retour en `Manual`), retour automatique en `Manual` lors du clic sur `[Punch 3ms / 80ms]`, ajustement de la fenêtre à `820x650` px (`UI_METER_HEIGHT = 416.0`) et ajout des tests unitaires DSP/UI dédiés.

### Modifié
- **Durcissement temps réel suite à l'audit DSP (`009-realtime-audit-hardening`) :**
  - Mise en cache dans `StereoPunchDsp` des deux conversions de paramètres statiques `Input Trim` et `Clip Ceiling` (`resolve_input_gain`, `resolve_ceiling_lin`), évitant deux appels `powf` par échantillon en régime établi avec résultat bit-identique et garde sur les valeurs non finies (les gains dynamiques `comp_gain` et `gm_lin` restant calculés à la volée).
  - Uniformisation complète du flush anti-dénormaux (`DENORMAL_FLUSH_THRESHOLD = 1.0e-20`) via `flush_denormal()` et `flush_non_negative_denormal()` sur tous les états internes (`StereoBiquad`, enveloppes de compression/auto-release et accumulateurs `Gain Match`), tout en conservant intact le seuil fonctionnel de retour à `0.0 dB` (`1.0e-5 dB`) du `Gain Match` désactivé.
  - Exécution en CI (`.github/workflows/build.yml`, Linux et Windows) de `cargo test --workspace` en mode debug (`assert_process_allocs` actif) en complément des tests release, accompagnée d'un test d'automation CLAP sample-accurate en cours de bloc sur les 17 paramètres exposés (`test_clap_sample_accurate_automation_rt_safe`).
  - Documentation de la frontière temps réel de `Plugin::filter_state` / `sanitize_plugin_state` (`ARCHITECTURE.md` et `src/lib.rs`) contre tout futur appel UI à `GuiContext::set_state` pendant la lecture.
- **Renommage des bundles en `Omore Punch` et alignement fabricant (`005-plugin-bundle-metadata`) :**
  - Passage de `OmorePunch::VENDOR` et `Cargo.toml` (`authors`) à `Omore` (aligné avec *Omore Sampler*), tout en conservant strictement inchangés `VST3_CLASS_ID`, `CLAP_ID` et tous les identifiants de paramètres pour une rétrocompatibilité totale des projets DAW existants.
  - Renommage des bundles générés en `Omore Punch.vst3` et `Omore Punch.clap` via `bundler.toml`, mise à jour des artefacts CI (`.github/workflows/build.yml`) et nettoyage automatique des anciens bundles `omore-punch.*` dans `build.sh` et `build.ps1`.

### Corrigé
- **Balistique des vu-mètres indépendante de la taille de buffer et remise à zéro complète de la télémétrie (`meter-decay-buffer-size-and-reset`) :**
  - Remplacement du facteur de décroissance fixe par bloc (`* 0.88`) dans `OmorePunch::process()` par une balistique par échantillon (`PeakMeterBallistics`, `METER_PEAK_RELEASE_MS = 85.0`, coefficient précalculé hors de `process()`, flush anti-dénormaux) : la redescente est identique quelle que soit la taille du buffer audio et la fréquence d'échantillonnage, et chaque bloc publie le vrai maximum atteint, si bien qu'une transitoire n'est jamais sous-affichée, même en début de grand buffer.
  - Ajout de `MeterTelemetry::clear_live_meters()` (arrêt de traitement CLAP/VST3) et `MeterTelemetry::clear_lifecycle_telemetry()` (`initialize`, `reset`, `deactivate`, `terminate`, `set_active(0)`, `clap_state_load`, `vst3::set_state`) pour remettre à `0.0` les crêtes `In/Out L/R` et l'affichage `Trim` du `Gain Match`, tout en conservant l'indépendance du bouton `[Reset Peak]` (`reset_peaks()`).
- **Cohérence des coefficients DSP sur changement de `sample_rate` et gardes non finis (`sr-change-gain-match-bypass-coeffs`) :**
  - Centralisation de l'invalidation des caches et du recalcul des coefficients `Gain Match` (`gm_*_coeff`) et `Bypass` (`bypass_step`) avec remise à `0.0` de l'intégrateur `auto_slow_gr_db` dans `StereoPunchDsp::apply_sample_rate_change()`, appelée uniformément depuis `set_sample_rate()`, `update_ballistics()`, `update_sidechain_hpf()` et `update_eq()`.
  - Ajout de gardes `.is_finite()` sur `sample_rate`, `sc_hpf_hz`, `attack_ms` et `release_ms` afin qu'aucune valeur `NaN` ou `Inf` ne puisse corrompre les coefficients internes.
- **Flush anti-dénormaux dans `sanitize_sample()` et le filtre HPF de sidechain (`sanitize-sample-denormal-flush`) :**
  - Application uniforme du seuil anti-dénormaux (`1.0e-20`) dans `sanitize_sample()` et sur les mémoires d'entrée `sc_prev_in_l/r` du filtre passe-haut de sidechain via `flush_denormal()`, éliminant tout flottant subnormal en entrée, en sortie (y compris en bypass) et dans les états internes du détecteur tout en préservant la transparence bit-exacte des signaux normaux.

### Supprimé
- **Retrait du paramètre DAW `gr_meter_db` (`007-gain-reduction-metering`) :**
  - Suppression complète du paramètre exposé `gr_meter_db` (`Gain Reduction (dB)`) de `OmorePunchParams` et de sa synchronisation depuis l'interface `egui`, évitant toute entrée superflue dans les listes de paramètres et pistes d'automation DAW maintenant que les extensions de metering GR natives VST3/CLAP sont en place.

## [0.3.0] - 2026-11-14
### Ajouté
- **Section EQ 3 bandes pour Bus Batterie `3. DRUM BUS EQ` (`003-drum-bus-eq`) :**
  - Ajout d'un égaliseur stéréo apparié en série (biquads Direct Form II Transposed précalculés et mis en cache, placés post-compresseur et immédiatement pré-clipper) limité à trois contrôles : **`Low Cut`** (passe-haut Butterworth 12 dB/oct de `20.0 Hz` à `160.0 Hz`, bypass strict `<= 20.5 Hz`), **`500Hz Cut`** (peaking atténuateur à `500 Hz`, $Q = 1.0$, `0.0 dB` à `-12.0 dB`) et **`High Shelf`** (plateau haut à `10 kHz`, $S = 1.0$, `-6.0 dB` à `+12.0 dB`).
  - Exposition des trois paramètres DAW automatables et rétrocompatibles (`eq_low_cut_hz`, `eq_mid_cut_db`, `eq_high_shelf_db`) initialisés à leurs valeurs neutres transparentes.
  - Intégration dans la colonne de gauche de l'interface `egui` avec 3 potentiomètres rotatifs bleus SSL (`SslKnobColor::Filter`), renumérotation du metering à droite en `4. GAIN REDUCTION & STEREO BUS METERING`, ajustement de la fenêtre à `820x620` px (`UI_METER_HEIGHT = 390.0`) et ajout des tests unitaires DSP + géométrie UI.

### Modifié
- **Badge `[DEV <hash>]` / `[DEV <hash>-dirty]` dans l'en-tête pour les versions de développement (`002-dev-version-tag`) :**
  - Capture à la compilation via `build.rs` du hash court (7 caractères) du commit Git et de l'état `-dirty` éventuel (`OMORE_GIT_TAG`).
  - Affichage d'un badge bleu-acier contrasté `[DEV <hash>]` ou `[DEV <hash>-dirty]` (repli sur `[DEV]` hors dépôt Git) à côté du numéro de version de base dans l'en-tête `egui`, tout en conservant un affichage épuré sans badge ni hash en release et la version complète exposée au DAW.
- **Interface `egui` Style SSL avec Potentiomètres Rotatifs en Grille (`002-ssl-rotary-knobs-ui`) :**
  - Remplacement des 9 curseurs horizontaux (`draw_param_row`) par des potentiomètres rotatifs vectoriels (`draw_ssl_knob_cell`) sur couronne graduée à 270° (11 graduations) et capuchons colorés style console SSL intégrés au thème sombre `Omore`.
  - Disposition en grille compacte dans la fenêtre `820x480` px (`4` + `3` boutons en section `1.`, `2` boutons en section `2.`) sans chevauchement avec le metering à droite ni modification des identifiants DAW ou du moteur DSP.
  - Contrôle à la souris par glisser vertical (réglage fin 4x sous `Shift`, double-clic reset) et conservation des petits boutons compacts `-`, `+` et `Reset` sous chaque potentiomètre.
- **Bouton Rapide `[Snare Safe 200Hz]` dans l'interface `egui` (`001-snare-safe-200hz`) :**
  - Remplacement du bouton rapide `[Kick Safe 90Hz]` par `[Snare Safe 200Hz]` réglant `SC HPF` sur `200.0 Hz` en un clic (technique Cristian Kohle) afin que ni le sous-grave de la grosse caisse ni le corps de la caisse claire ne fassent pomper le bus batterie.

### Corrigé
- **Troncature verticale du bas de l'UI (`ui-bottom-clipping`) :**
  - Suppression de la persistance de taille fixe (`#[persist = "editor-state"]`) sur `OmorePunchParams` (état d'éditeur déplacé sur `OmorePunch`) afin qu'une session ou un preset sauvegardé avant `003-drum-bus-eq` (`820x560` ou `820x480`) ne force plus une hauteur obsolète coupant la section `3. DRUM BUS EQ` et le bas des vu-mètres `In L/R` / `Out L/R`.
  - Ajout d'un `ScrollArea::vertical()` de secours dans le `CentralPanel` si l'hôte impose une hauteur inférieure à `620` px, sans barre de défilement à la taille nominale `820x620`.
- **Warning de compilation VST3 (`vst3-export-macro-warning`) :**
  - Suppression du warning `semicolon_in_expressions_from_non_local_macros` émis par `rustc` lors de l'expansion de `nih_export_vst3!(OmorePunch)` (`vst3_com::vtable!`).
- **Mise en page UI `egui` (`ui-columns-overlap`) :**
  - Suppression du chevauchement entre la colonne de gauche (sections `1.` et `2.`) et la colonne de droite (`3. GAIN REDUCTION & STEREO BUS METERING`) qui tronquait les boutons `Reset`.
  - Remplacement du partage rigide 50/50 (`ui.columns(2, ...)`) par deux colonnes asymétriques (`480 px` à gauche, `310 px` à droite) adaptées au contenu.
  - Synchronisation de `ui.spacing_mut().slider_width` avec la largeur allouée au slider (`140 px`) dans `draw_param_row` pour éliminer les vides parasites entre `-`, le rail du slider et `+`, et ajustement de la hauteur de fenêtre (`820x480`) et des vu-mètres (`255 px`).

## [0.2.0] - 2026-10-16
### Ajouté
- **Filtre Passe-Haut de Sidechain Interne (`SC HPF`, `20.0 Hz` à `250.0 Hz`) :**
  - Filtre passe-haut stéréo du 1er ordre (`6 dB/oct`, sans résonance de phase) inséré exclusivement dans le chemin de détection avant le détecteur de crête stéréo lié.
  - Empêche l'énergie sub-grave de la grosse caisse (`40 Hz - 80 Hz`) d'écraser le compresseur et de faire pomper les cymbales, tout en préservant 100 % des graves sur le chemin audio principal.
  - Bypass intégral automatique lorsque `SC HPF <= 20.5 Hz` et précalcul mis en cache du coefficient `sc_hpf_coeff`.
- **Bouton Rapide `[Kick Safe 90Hz]` dans l'interface `egui` :**
  - Permet de régler instantanément `SC HPF` sur `90.0 Hz` en un clic à côté de `[Punch 3ms / 80ms]`.
- **Test Unitaire DSP (`test_sidechain_hpf_kick_immunity`) :**
  - Vérifie sur une onde sinusoïdale grave à `50 Hz` que le filtre Sidechain réduit fortement la réduction de gain indésirable et préserve l'amplitude sub-grave en sortie.

## [0.1.0] - 2026-10-16
### Ajouté
- Moteur DSP stéréo lié complet (`StereoPunchDsp`) reprenant la signature dynamique d'`Omore Sampler` :
  - `Input Trim` (`-12.0 dB` à `+12.0 dB`).
  - Détecteur de crête stéréo lié (`max(|L|, |R|)`).
  - Compresseur Feed-Forward en dB (`Threshold` de `-40.0 dB` à `0.0 dB`, `Ratio` de `1.0:1` à `20.0:1`).
  - Balistique `Attack` (`0.1 ms` à `100.0 ms`, défaut `3.0 ms`) et `Release` (`10.0 ms` à `500.0 ms`, défaut `80.0 ms`) avec précalcul des coefficients exponentiels et bouton rapide `[Punch 3ms / 80ms]`.
  - Compensation de gain `Auto Makeup` (35 %) débrayable + `Makeup Gain` manuel (`-12.0 dB` à `+24.0 dB`).
  - Étage Clipper final à 3 modes (`Soft Clip` cubique/tanh $C^1$, `Hard Clip`, `Bypass Clipper`) et `Clip Ceiling` (`-6.0 dB` à `0.0 dB`).
  - Mix parallèle interne `Mix Dry/Wet` (`0 %` à `100 %`).
  - Sanitisation complète anti-`NaN`/`Inf` et Safety Clamp `[-4.0, 4.0]`.
- Interface graphique `egui` sombre 100 % ASCII avec :
  - Versioning dynamique via `env!("CARGO_PKG_VERSION")`.
  - Grande jauge verticale de Gain Reduction (barre jaune descendante de `0.0 dB` vers `-24.0 dB` style Reaper) + indicateurs numériques `GR` et `Max GR`.
  - Vu-mètres stéréo `In L/R` et `Out L/R` avec témoin d'écrêtage `[CLIP]`.
- Suite de tests unitaires automatisés (`cargo test`) et pipeline CI GitHub Actions multi-OS (Linux x86_64 & Windows x86_64).