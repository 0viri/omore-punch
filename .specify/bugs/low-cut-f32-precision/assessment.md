# Bug Assessment: Précision `f32` des biquads EQ : bruit grave et dérive de coupure du `Low Cut` à haute fréquence d'échantillonnage (D3)

- **Slug**: low-cut-f32-precision
- **Created**: 2026-11-29
- **Source**: pasted text (audit DSP `AUDIT-DSP-QUALITE-AUDIO.md` sur `main` @ `80b4a3c` / `75f7574`, constat D3)
- **Verdict**: valid
- **Severity**: medium

## Report (verbatim or summarized)

> ### D3 — Moyen — Précision f32 du `Low Cut` : bruit grave et coupure décalée à haute fréquence d'échantillonnage
> - **Où :** `src/lib.rs:161-282` (ex `140-205`) : coefficients, état et calcul DF2T en `f32` ; `src/lib.rs:739-758` (ex `611-630`) : `calc_low_cut_coeffs()` calcule `cos` et `sin` en `f32`.
> - **Constat :** les pôles du passe-haut sont très proches de `z = 1`, avec un rapport `fc/fs` qui descend jusqu'à `1e-4`. La quantité critique `1 + a1 + a2` vaut `4,7e-7` à `192 kHz` pour `21 Hz`, et sa valeur `f32` est fausse de `−11,6 %` (`−2,5 %` à `40 Hz`). Les erreurs d'arrondi de l'état sont injectées en amont des pôles et ressortent donc amplifiées dans le grave.
> - **Mesures (tonalité 1 kHz à −20 dBFS, SNR) :**
>   - `48 kHz` : `Low Cut` off `152,3 dB` → `21 Hz` **`72,8 dB`**, `40 Hz` `81,3 dB`, `160 Hz` `98,7 dB`, `500Hz Cut −12 dB` `109,2 dB`, `High Shelf +12 dB` `139,1 dB`.
>   - `96 kHz` : `Low Cut 21 Hz` **`64,2 dB`**, `40 Hz` `72,0 dB`, `500Hz Cut` `100,1 dB`.
>   - `192 kHz` : `Low Cut 21 Hz` **`54,6 dB`**, `40 Hz` `63,0 dB`, `160 Hz` `80,9 dB`, `500Hz Cut` `91,5 dB`, `High Shelf` `124,3 dB`.
> - **Dérive de coupure à `192 kHz` :** pour `Low Cut = 40 Hz`, le point à `−3 dB` tombe à `38,54 Hz` (`−3,65 %`), et l'atténuation à `20 Hz` n'est que de `−10,8 dB` au lieu de `−12,3 dB`.
> - **Preuve du mécanisme :** simulée en numpy à `192 kHz` et `21 Hz`, la même structure donne `52,3 dB` en `f32` et `228 dB` en `f64`.
> - **Référentiel :** `specs/003-drum-bus-eq/spec.md` (Edge Cases : les fréquences et pentes des filtres EQ doivent s'adapter précisément à la fréquence d'échantillonnage sans dérive de réglage, « without […] tuning drift »).

## Symptom

Les trois bandes de la section `3. DRUM BUS EQ` (`Low Cut`, `500Hz Cut`, `High Shelf`) calculent leurs coefficients RBJ et exécutent leur récurrence DF2T en simple précision (`f32`). Lorsque le rapport `fc/fs` est faible (notamment `Low Cut` entre `21` et `40 Hz`, surtout à `96` et `192 kHz`), l'arrondi `f32` introduit un bruit grave important (SNR dégradé jusqu'à `72,8 dB` à `48 kHz` et `54,6 dB` à `192 kHz` pour `21 Hz`, et `91,5 dB` sur le `500Hz Cut` à `192 kHz`) ainsi qu'une dérive mesurable de la fréquence de coupure (`−3,65 %` à `40 Hz / 192 kHz`, avec `+1,5 dB` d'erreur d'atténuation à `20 Hz`).

Comportement attendu : conformément à `specs/003-drum-bus-eq/spec.md`, le `Low Cut` (et les deux autres bandes EQ) doit conserver une coupure à `−3 dB` exacte à `±0,5 %` de la consigne de `44,1` à `192 kHz` sans dérive d'accord, et maintenir un rapport signal/bruit `>= 120 dB` sur une tonalité `1 kHz` à `−20 dBFS` avec `Low Cut = 21 Hz` jusqu'à `192 kHz`.

## Reproduction

1. Instancier `StereoPunchDsp::new(192000.0)` en configuration neutre hors EQ (`ratio: 1.0`, `auto_makeup: false`, `clipper_mode: ClipperMode::Bypass`, `mix_pct: 100.0`).
2. **Test SNR :** régler `eq_low_cut_hz = 21.0`, injecter un sinus cohérent de `1 kHz` à `−20 dBFS` (`amp = 0.1`), laisser stabiliser `0,5 s`, puis projeter `100` périodes exactes (`19200` échantillons) sur `cos`/`sin(1 kHz)` en `f64` pour calculer le rapport entre puissance du fondamental et puissance du résidu : en `f32`, le SNR tombe autour de `54–55 dB` (loin sous `120 dB`).
3. **Test de coupure :** régler `eq_low_cut_hz = 40.0` à `192 kHz`, évaluer la réponse en fréquence `|H(e^{j w})|` (ou mesurer le gain RMS sur un sinus à `40 Hz` et `20 Hz`) : le point à `−3 dB` dérive vers `38,54 Hz` (`−3,65 %`) et l'atténuation à `20 Hz` vaut ~`−10,8 dB` au lieu de `−12,30 dB`.

## Suspected Code Paths

- `src/lib.rs:160-181` — `struct BiquadCoeffs` : stocke `b0, b1, b2, a1, a2` en `f32`, ce qui quantifie `cos(w0)` et `1 + a1 + a2` sur 24 bits de mantisse seulement (`1 + a1 + a2 ≈ 4,7e-7` à `21 Hz / 192 kHz` perd presque toute sa précision).
- `src/lib.rs:184-282` — `struct StereoBiquad` (`z1_l`, `z2_l`, `z1_r`, `z2_r`, `flush_state_pair`, `process_channel`, `process_neutral_channel`) : exécute la récurrence DF2T en `f32`, réinjectant les erreurs d'arrondi d'état en amont de pôles très proches du cercle unité (`z = 1`), ce qui amplifie fortement le bruit sous `100 Hz`.
- `src/lib.rs:715-735` — `StereoPunchDsp::normalize_biquad_coeffs()` : normalise en `f32`.
- `src/lib.rs:739-758` — `StereoPunchDsp::calc_low_cut_coeffs()` : calcule `w0`, `w0.cos()`, `w0.sin()` et `alpha` en `f32`.
- `src/lib.rs:762-839` — `StereoPunchDsp::calc_mid_cut_coeffs()` et `calc_high_shelf_coeffs()` : mêmes calculs RBJ en `f32` (le `500Hz Cut` tombe déjà à `91,5 dB` de SNR à `192 kHz`).
- `src/lib.rs:9917-9960` — `test_sample_rate_change_updates_all_coeffs_and_guards_non_finite` : compare `coeffs.b0.to_bits()` et vérifie `is_finite()` dans un tableau de `f32` (les 3 vérifications `b0` devront passer en `f64`).
- `src/lib.rs:11048-11074` — `test_uniform_denormal_flush_across_all_dsp_states` : compare `z1/z2.to_bits()` à `0.0_f32.to_bits()` et injecte des valeurs de test `f32` dans `hpf_biquad` (à adapter en `f64`, en conservant le contrôle d'absence de dénormaux `f32` sur la sortie `(l, r)`).

## Root Cause Hypothesis

Dans une structure biquad Direct Form II Transposed en `f32`, lorsque la fréquence de coupure est très petite devant la fréquence d'échantillonnage (`fc/fs ~ 1e-4`), les pôles se concentrent près de `z = 1`, `cos(w0) ≈ 1 - w0^2/2` subit une annulation catastrophique sur les 24 bits de mantisse `f32` (d'où la dérive de `−3,65 %` à `40 Hz / 192 kHz`), et le gain de bruit d'arrondi des registres `z1`/`z2` croît en `(fs / fc)^2` dans le grave (d'où la chute du SNR jusqu'à `54,6 dB` à `21 Hz / 192 kHz`). Passer les coefficients et l'état interne des trois biquads en `f64` (53 bits de mantisse) élimine à la fois l'annulation sur `cos(w0)` et le bruit d'arrondi interne (confiance : **high**).

## Proposed Remediation

**Preferred**: passer l'ensemble du moteur biquad EQ (`BiquadCoeffs`, `StereoBiquad`, `normalize_biquad_coeffs`, `calc_low_cut_coeffs`, `calc_mid_cut_coeffs`, `calc_high_shelf_coeffs`) en double précision interne **`f64`**, en conservant intacte l'interface `f32` de `StereoBiquad::process_sample(&mut self, in_l: f32, in_r: f32) -> (f32, f32)` :

1. **`BiquadCoeffs` et `StereoBiquad` en `f64` (`src/lib.rs:160-282`)** :
   - Passer `b0, b1, b2, a1, a2` et `z1_l, z2_l, z1_r, z2_r` en `f64`.
   - Définir `const DENORMAL_FLUSH_THRESHOLD_F64: f64 = DENORMAL_FLUSH_THRESHOLD as f64;` (`1.0e-20_f64`) et adapter `StereoBiquad::flush_state_pair(z1: f64, z2: f64) -> (f64, f64)` avec le même flush conjoint sous `1.0e-20_f64` (préservant l'absence de cycle limite à `96 kHz` de D1) et la garde individuelle `< f64::MIN_POSITIVE` contre tout dénormal `f64`.
   - Dans `process_channel()` et `process_neutral_channel()` : convertir l'entrée finie en `f64`, calculer `y` et la mise à jour DF2T en `f64`, puis reconvertir la sortie en `f32` avec garde explicite contre tout dénormal `f32` (`let out = y as f32; if out.is_finite() && out.abs() >= f32::MIN_POSITIVE { out } else { 0.0 }`), afin qu'une valeur `f64` normale très petite (ex. `1e-40_f64`) ne produise jamais un dénormal `f32` sur la sortie.
   - Conserver intact le chemin rapide bit-exact lorsque `self.coeffs.neutral && self.is_state_zero()` (retourne `(in_l, in_r)` sans aucune conversion).

2. **Calcul des coefficients RBJ en `f64` (`src/lib.rs:715-839`)** :
   - Passer `normalize_biquad_coeffs()` en `f64`.
   - Dans `calc_low_cut_coeffs()`, `calc_mid_cut_coeffs()` et `calc_high_shelf_coeffs()`, effectuer tous les calculs (`sr`, `fc`, `w0`, `cos`, `sin`, `alpha`, `10_f64.powf(...)`, `std::f64::consts::PI`, `FRAC_1_SQRT_2`, `SQRT_2`) en `f64`.
   - Coût temps réel : 3 biquads × 2 canaux en `f64` scalaire (quelques nanosecondes par échantillon, aucune allocation, aucun verrou, toujours aucun appel trigonométrique en régime établi).

**Alternatives**:
- *Topologie SVF / TPT (State Variable Filter) en `f32`* : meilleur conditionnement numérique en `f32`, mais remplace toute la structure DF2T, remet en cause l'extinction unitaire découplée `process_neutral_channel()` de D1 et complique inutilement le code alors que le passage en `f64` résout les 3 bandes uniformément en ~30 lignes avec une précision bien supérieure (~53 bits).
- *Ne passer que `eq_low_cut` en `f64`* : laisserait le `500Hz Cut` à `91,5 dB` de SNR à `192 kHz` et dupliquerait inutilement la structure `StereoBiquad`.

**Files likely to change**:
- `src/lib.rs` (`DENORMAL_FLUSH_THRESHOLD_F64`, `BiquadCoeffs`, `StereoBiquad`, `normalize_biquad_coeffs`, `calc_low_cut_coeffs`, `calc_mid_cut_coeffs`, `calc_high_shelf_coeffs`, et `mod tests`)
- `CHANGELOG.md` (entrée `Corrigé` sous `## [Unreleased]`)

**Tests to add or update**:
- **Mettre à jour** `test_sample_rate_change_updates_all_coeffs_and_guards_non_finite` (`src/lib.rs:9957`) : vérifier `is_finite()` en `f64` sur les coefficients des 3 biquads (`b0..a2`).
- **Mettre à jour** `test_uniform_denormal_flush_across_all_dsp_states` (`src/lib.rs:11048`) : adapter les assertions d'états `z1`/`z2` en `f64` (`0.0_f64.to_bits()`, dénormal `f64::MIN_POSITIVE * 0.25`, `f64::NAN`, `f64::INFINITY`) et vérifier en plus que le cast `f64 -> f32` ne produit jamais de dénormal `f32` (y compris lorsqu'un état vaut `1e-40_f64`).
- **Ajouter** un test numérique dédié (ex. `test_eq_f64_precision_snr_and_cutoff_at_high_sample_rates`) :
  - **SNR :** sur `48`, `96` et `192 kHz`, avec `Low Cut` à `21 Hz` et `40 Hz` (et `500Hz Cut -12 dB`, `High Shelf +12 dB`), injecter un sinus cohérent `1 kHz` à `−20 dBFS` (`amp = 0.1`), mesurer le SNR par projection `cos`/`sin` exacte en `f64` après `0,5 s` de stabilisation et exiger `SNR >= 120.0 dB` (attendu ~`145–152 dB`, contre `54,6 dB` avant correctif à `192 kHz / 21 Hz`).
  - **Fréquence de coupure à `−3 dB` et pente :** sur `48`, `96` et `192 kHz`, pour `Low Cut` à `21`, `40`, `80` et `160 Hz`, vérifier que le point à `−3 dB` (par évaluation exacte de `|H(e^{j w})|` sur les coefficients + vérification temporelle RMS à `40 Hz` et `20 Hz` à `192 kHz`) reste à `±0,5 %` de la valeur nominale et que l'atténuation à `20 Hz` pour `Low Cut = 40 Hz` à `192 kHz` vaut `−12,30 dB ± 0,1 dB`.

## Risks & Considerations

- **Contraintes temps réel (`GEMINI.md` section 3)** : zéro allocation, zéro verrou, zéro appel trigonométrique par échantillon en régime établi (`calc_*_coeffs` reste caché derrière les seuils `> 1e-4`), états `f64` et sortie `f32` protégés contre `NaN`, `Inf` et dénormaux (en `f64` comme en `f32`).
- **Interaction avec D1 (`eq-band-bypass-click`)** : `process_neutral_channel()` et `flush_state_pair()` conservent exactement la même sémantique en `f64` (`DENORMAL_FLUSH_THRESHOLD_F64 = 1.0e-20`), donc `test_eq_return_to_neutral_no_clicks` (y compris le cas `High Shelf 96 kHz` sans cycle limite) et `test_eq_neutral_bypass_transparency` restent intégralement valides.
- **Compatibilité état DAW / paramètres / ABI** : aucun changement de paramètre, de sérialisation, d'UI ou de proxy VST3/CLAP.
- **Contrainte 100 % ASCII (`GEMINI.md` règle 2.2)** : tout code et commentaire ajouté dans `src/lib.rs` restera en anglais ASCII strict.

## Open Questions

- Aucune ambiguïté bloquante : le passage en `f64` des 3 biquads EQ corrige à la fois le bruit grave (`Low Cut` et `500Hz Cut`) et la dérive de coupure à `96`/`192 kHz` avec un diff minimal et sans changement d'architecture.
