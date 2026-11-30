# Bug Assessment: Clic audible au retour en position neutre d'une bande d'EQ (D1)

- **Slug**: eq-band-bypass-click
- **Created**: 2026-11-29
- **Source**: pasted text (audit DSP `AUDIT-DSP-QUALITE-AUDIO.md` sur `main` @ `80b4a3c` / `f7d3f6d`, constat D1)
- **Verdict**: valid
- **Severity**: high

## Report (verbatim or summarized)

> ### D1 — Élevé — Clic quand une bande d'EQ revient en position neutre
> - **Où :** `src/lib.rs:194-198` (`StereoBiquad::process_sample()` appelle `reset()` puis renvoie l'entrée sèche dès que `coeffs.bypass` est vrai), et seuils de bypass en `src/lib.rs:612` (`Low Cut <= 20.5 Hz`), `635` et `658` (`|gain| < 1e-3 dB`).
> - **Constat :** quand la valeur lissée d'une bande atteint sa position neutre, le filtre passe d'un coup de sa sortie filtrée à l'entrée sèche et son état est remis à zéro. Le passage inverse (neutre vers actif) est propre.
> - **Mesures (48 kHz, pire cas sur 8 phases, sinus 60 Hz à −6 dBFS) :**
>   - `Low Cut` 80 → 20 Hz : résidu > 4 kHz à −10,2 dBFS (régime établi −75,3), saut ×188 par rapport à la pente du signal.
>   - `Low Cut` 40 → 20 Hz : −14,4 dBFS, saut ×115.
>   - `500Hz Cut` −6 → 0 dB (500 Hz / 60 Hz) : −35,4 dBFS (×1,6) / −40,3 dBFS (×6,2).
>   - `High Shelf` +6 → 0 dB (10 kHz) : −75,3 dBFS (×1,4).
> - **Mesures sur boucle de batterie (crête −0,1 dBFS, 16 instants de bascule) :**
>   - `Low Cut` 160 → 20 Hz : discontinuité max 0,51 (−5,9 dBFS).
>   - `Low Cut` 80 → 20 Hz : 0,45 (−7,0 dBFS).
>   - `Low Cut` 40 → 20 Hz : 0,26 (−11,7 dBFS).
>   - `Low Cut` 21 → 20 Hz : saut de 0,09.
>   - `500Hz Cut` −6 → 0 dB : 0,025 (−31,9 dBFS).
>   - `High Shelf` +6 → 0 dB : 0,001 (−60 dBFS).
> - **Déclencheurs :** bouton `Reset`, double-clic sur un potentiomètre EQ, glisser jusqu'en butée neutre, automation DAW, changement de preset pendant la lecture.

## Symptom

Lorsqu'une bande de la section `3. DRUM BUS EQ` (`Low Cut`, `500Hz Cut` ou `High Shelf`) est ramenée en position neutre pendant la lecture audio, `StereoBiquad::process_sample()` coupe instantanément le filtrage, remet ses états `z1`/`z2` à zéro et commute sur l'entrée sèche en un seul échantillon. Sur le `Low Cut`, cette discontinuité atteint −5,9 dBFS (0,51) sur un bus batterie ; sur le `500Hz Cut`, elle atteint −31,9 dBFS (0,025).

Comportement attendu : conformément à `specs/003-drum-bus-eq/spec.md` (FR-009 : « Filter state and output MUST remain finite, click-free on parameter changes » et SC-001 : transparence en position neutre), le retour en position neutre de chaque bande d'EQ doit rester continu et sans clic, tout en retrouvant une transparence bit-exacte et des états nuls une fois la transition stabilisée.

## Reproduction

1. Instancier `StereoPunchDsp::new(48000.0)` en configuration neutre hors EQ (`ratio: 1.0`, `auto_makeup: false`, `clipper_mode: ClipperMode::Bypass`, `mix_pct: 100.0`).
2. Alimenter `process_sample()` avec un sinus de 60 Hz à −6 dBFS (`amp = 0.5`) ou une boucle de batterie, d'abord en régime établi avec `eq_low_cut_hz = 80.0` (ou `40.0`, `160.0`) ou `eq_mid_cut_db = -6.0`.
3. Faire ramper linéairement le paramètre vers sa position neutre (`20.0 Hz` ou `0.0 dB`) sur 240 échantillons (5 ms à 48 kHz, équivalent au `SmoothingStyle::Linear(5.0)` de `nih-plug`), ou basculer instantanément vers la position neutre (simulation d'un changement de preset).
4. Observer le saut échantillon à échantillon `|out[n] - out[n - 1]|` au franchissement du seuil de bypass (`lc_hz <= 20.5` ou `|mc_db| < 1e-3`) : sur un sinus 60 Hz à −6 dBFS, le saut dépasse largement la pente naturelle du signal (jusqu'à ×188 sur `Low Cut`, ×6,2 sur `500Hz Cut`).

## Suspected Code Paths

- `src/lib.rs:140-160` — `struct BiquadCoeffs` et `Default` : utilise un booléen `bypass: true` binaire sans notion de transition douce ni de décroissance naturelle à gain unitaire.
- `src/lib.rs:164-204` — `StereoBiquad::process_sample()` (lignes 194-198) : dès que `self.coeffs.bypass` devient `true`, appelle immédiatement `self.reset()` (remise à zéro brutale de `z1_l`, `z2_l`, `z1_r`, `z2_r`) et renvoie `(in_l, in_r)`.
- `src/lib.rs:611-630` — `StereoPunchDsp::calc_low_cut_coeffs()` : retourne `BiquadCoeffs::default()` (`bypass: true`) dès que `low_cut_hz <= 20.5`, alors qu'un Butterworth du 2e ordre à 20,5 Hz déphase encore le 60 Hz d'environ 29° (`|1 - H| ≈ 0,5`).
- `src/lib.rs:634-653` — `StereoPunchDsp::calc_mid_cut_coeffs()` : retourne `BiquadCoeffs::default()` (`bypass: true`) dès que `mid_cut_db.abs() < 1.0e-3`, détruisant d'un coup l'état transitoire accumulé dans la structure DF2T pendant la rampe de 5 ms.
- `src/lib.rs:657-680` — `StereoPunchDsp::calc_high_shelf_coeffs()` : même coupure brutale sous `high_shelf_db.abs() < 1.0e-3`.
- `src/lib.rs:684-726` — `StereoPunchDsp::update_eq()` : écrase immédiatement `self.eq_*.coeffs` lors du passage au seuil de neutralité, sans conserver les derniers coefficients actifs du `Low Cut` pendant un fondu de sortie.
- `src/lib.rs:871-874` — `StereoPunchDsp::process_sample()` : applique directement `eq_low_cut`, `eq_mid_cut` et `eq_high_shelf` sans fondu sec/traité pour le `Low Cut`.
- `src/lib.rs:1211-1246` et `1681-1683` — Les trois paramètres EQ utilisent `SmoothingStyle::Linear(5.0)` échantillon par échantillon : le lissage du paramètre fonctionne bien jusqu'au seuil, mais ne protège pas contre la commutation binaire `bypass` qui survient au bout de la rampe.
- `src/lib.rs:4524-4569` — `test_eq_neutral_bypass_transparency` : verrouille le comportement fautif en exigeant `out == in` (bit-exact) et `z1/z2 == 0.0` dès le tout premier échantillon de retour au neutre (lignes 4563-4568).

## Root Cause Hypothesis

Le défaut résulte de deux causes liées au bypass instantané dans `StereoBiquad::process_sample()` (`if self.coeffs.bypass { self.reset(); return (in_l, in_r); }`), combinées à la physique différente des deux familles de filtres (confiance : **high**) :

1. **`Low Cut` (passe-haut Butterworth 2e ordre, 20–160 Hz)** : il n'existe pas de jeu de coefficients passe-haut continu avec l'identité `H(z) = 1` à `20,5 Hz`. À 60 Hz, un passe-haut à 20,5 Hz induit encore ~29° de déphasage (`|1 - H| ≈ 0,5`), auquel s'ajoute le transitoire de la rampe de 5 ms. Passer instantanément de la sortie filtrée à l'entrée sèche crée une marche proportionnelle à l'amplitude du grave (jusqu'à −5,9 dBFS sur batterie).
2. **`500Hz Cut` (peaking) et `High Shelf` (shelf 10 kHz)** : à 0 dB (`A = 1`), les formules RBJ donnent exactement une fonction de transfert unitaire (`b0 = 1, b1 = a1, b2 = a2`), mais pendant une rampe rapide de 5 ms (ex. −6 → 0 dB), les registres DF2T `z1`/`z2` portent encore un transitoire non nul (~0,023 sur le `500Hz Cut`). Remplacer brusquement les coefficients par `bypass: true` + `reset()` tronque instantanément ce transitoire au lieu de le laisser s'éteindre selon les pôles amortis du filtre.

## Proposed Remediation

**Preferred**: traiter chaque famille selon sa nature exacte, sans aucune allocation, verrou ni appel trigonométrique supplémentaire par échantillon (`GEMINI.md` section 3) :

1. **`500Hz Cut` et `High Shelf` — extinction naturelle exacte à gain unitaire (`neutral: true`)** :
   - Remplacer la coupure binaire `bypass` de `BiquadCoeffs` par un indicateur `neutral: bool` (vrai par défaut).
   - Dans `calc_mid_cut_coeffs()` (lorsque `mid_cut_db.abs() < 1.0e-3`) et `calc_high_shelf_coeffs()` (lorsque `high_shelf_db.abs() < 1.0e-3`), calculer les coefficients RBJ exacts à `A = 1.0` (`b0 = 1.0`, `b1 = a1`, `b2 = a2`, avec les pôles amortis `(a1, a2)` réels de 500 Hz Q=1 ou 10 kHz S=1) et `neutral = true`.
   - Dans `StereoBiquad::process_sample()` :
     - Chemin rapide bit-exact : si `self.coeffs.neutral` et `z1_l == 0.0 && z2_l == 0.0 && z1_r == 0.0 && z2_r == 0.0`, renvoyer `(in_l, in_r)` immédiatement (coût nul et transparence bit-exacte dès le démarrage ou après extinction).
     - Si `self.coeffs.neutral` mais que l'état est non nul (retour depuis un réglage actif), utiliser la récurrence DF2T algébriquement simplifiée pour `b0 = 1, b1 = a1, b2 = a2` :
       - `y = clean_x + z1`
       - `next_z1 = flush_denormal(-a1 * z1 + z2)`
       - `next_z2 = flush_denormal(-a2 * z1)`
     - Cette simplification découple totalement l'extinction de l'état `(z1, z2)` du signal d'entrée `x` : aucun bruit d'arrondi flottant lié à `x` n'est réinjecté, la continuité avec l'échantillon précédent est parfaite, et `(z1, z2)` décroît exponentiellement jusqu'à `0.0` exact (sous `DENORMAL_FLUSH_THRESHOLD = 1e-20`) en ~29 ms pour le `500Hz Cut` (`tau ≈ 0,64 ms`) et ~1 ms pour le `High Shelf`, retrouvant ensuite le chemin rapide bit-exact.

2. **`Low Cut` — fondu enchaîné linéaire sec/filtré (`EQ_LOW_CUT_BYPASS_RAMP_MS = 15.0`)** :
   - Ajouter à `StereoPunchDsp` une rampe linéaire de crossfade dédiée (même patron temps réel que le soft-bypass global `bypass_wet` / `bypass_step`) :
     - `eq_low_cut_wet: f32` (dans `[0.0, 1.0]`),
     - `eq_low_cut_target_wet: f32` (`1.0` si `lc_hz > 20.5`, `0.0` sinon),
     - `eq_low_cut_ramp_step: f32` (`1.0 / (EQ_LOW_CUT_BYPASS_RAMP_MS * 0.001 * sr).max(1.0)`, précalculé à l'init et dans `apply_sample_rate_change()`),
     - `eq_low_cut_primed: bool` (`false` à `new()` / `reset()` / `reset_transient_processing_state()`, passe à `true` au 1er `process_sample()` pour que `eq_low_cut_wet` s'aligne instantanément sur `target_wet` au tout premier échantillon sans altérer les réponses impulsionnelles ou démarrages de session),
     - `last_active_low_cut_hz: f32` (pour pouvoir recalculer les coefficients maintenus si le sample rate change pendant un fondu de sortie).
   - Dans `update_eq()` :
     - Lorsque `lc_hz > 20.5` : mettre `eq_low_cut_target_wet = 1.0`, mémoriser `last_active_low_cut_hz = lc_hz`, et mettre à jour `eq_low_cut.coeffs` si `lc_hz` a varié.
     - Lorsque `lc_hz <= 20.5` : mettre `eq_low_cut_target_wet = 0.0`, **ne pas écraser** `eq_low_cut.coeffs` tant que `eq_low_cut_wet > 0.0` (maintien du dernier passe-haut actif pendant tout le fondu de sortie). Si le sample rate a changé en plein fondu (`cached_eq_low_cut_hz < 0.0`), recalculer `eq_low_cut.coeffs` à la nouvelle fréquence avec `last_active_low_cut_hz`.
   - Dans `process_sample()` :
     - Avancer linéairement `eq_low_cut_wet` vers `eq_low_cut_target_wet` par pas de `eq_low_cut_ramp_step` (avec garde `is_finite()`).
     - Si `eq_low_cut_target_wet <= 0.0 && eq_low_cut_wet <= 0.0` : appeler `eq_low_cut.reset()`, poser `eq_low_cut.coeffs = BiquadCoeffs::default()` et `cached_eq_low_cut_hz = 20.0`, et renvoyer `(comp_l, comp_r)` bit-exact.
     - Si `eq_low_cut_wet >= 1.0` : renvoyer directement `eq_low_cut.process_sample(comp_l, comp_r)`.
     - Sinon (`0.0 < wet < 1.0`) : filtrer `(comp_l, comp_r)` → `(hp_l, hp_r)` et mélanger `(comp_l * (1.0 - wet) + hp_l * wet, comp_r * (1.0 - wet) + hp_r * wet)`.
   - Avantages supplémentaires : rend également sans clic les inversions en milieu de fondu et les sauts brusques `20 -> 160 Hz` / `160 -> 20 Hz` (changement de preset en lecture), tout en gardant un surcoût nul en régime établi (`wet == 0.0` ou `wet == 1.0`).

**Alternatives**:
- *Prolonger la course du `Low Cut` sous 20 Hz avant fondu* : risqué tant que les biquads sont en `f32` (constat D3 : sous 20 Hz le conditionnement f32 se dégrade encore davantage) et n'élimine pas le besoin d'un fondu final.
- *Crossfade générique sur les 3 bandes au lieu de l'extinction unitaire sur `500Hz Cut` et `High Shelf`* : plus de champs d'état et un fondu inutile là où la physique RBJ offre déjà une transition exactement continue à gain unitaire.
- *Étendre le correctif au `sc_hpf_hz` (sidechain, ligne 802)* : hors périmètre de D1 — l'effet sur le sidechain est déjà amorti par la constante d'attaque du détecteur (−58 dBFS) et la topologie du sidechain relève de la décision de conception D6.

**Files likely to change**:
- `src/lib.rs` (`EQ_LOW_CUT_BYPASS_RAMP_MS`, `BiquadCoeffs`, `StereoBiquad`, `StereoPunchDsp` champs / init / `apply_sample_rate_change` / `reset` / `calc_*_coeffs` / `update_eq` / `process_sample`, et `mod tests`)
- `CHANGELOG.md` (entrée `Corrigé` sous `## [Unreleased]`)

**Tests to add or update**:
- **Mettre à jour** `test_eq_neutral_bypass_transparency` (`src/lib.rs:4524`) : conserver la vérification bit-exacte dès l'échantillon 0 au démarrage neutre ; après passage par un réglage actif puis retour à `20.5 Hz / 0 dB / 0 dB`, faire tourner le DSP le temps du fondu et de l'extinction (~50 ms à 48 kHz) puis vérifier la transparence bit-exacte (`to_bits()`) et l'annulation exacte des états `z1`/`z2` des 3 bandes.
- **Mettre à jour** le test de changement de sample rate (`src/lib.rs:8840`) : vérifier en plus que `dsp.eq_low_cut_ramp_step.to_bits() == reference.eq_low_cut_ramp_step.to_bits()` et qu'il reste fini sous `NaN`/`Inf`.
- **Ajouter** un test numérique dédié (ex. `test_eq_return_to_neutral_no_clicks`) :
  - Sur un sinus de 60 Hz à −6 dBFS (`amp = 0.5`), sur 8 phases de bascule et plusieurs fréquences d'échantillonnage (`44.1`, `48`, `96`, `192 kHz`), appliquer une rampe de 5 ms sur :
    - `Low Cut` `80 -> 20 Hz`, `160 -> 20 Hz`, `40 -> 20 Hz`, `21 -> 20 Hz`, et le sens inverse `20 -> 160 Hz` (y compris saut instantané type preset),
    - `500Hz Cut` `-6 -> 0 dB` (à 60 Hz et 500 Hz),
    - `High Shelf` `+12 -> 0 dB` (à 10 kHz),
    - ainsi qu'une inversion en milieu de fondu `Low Cut` (`80 -> 20 -> 80 Hz`).
  - Exiger un saut maximal échantillon à échantillon `<= 1.5 * max_natural_slope` (`1.5 * amp * 2 * pi * freq / sr`), ainsi que l'absence de `NaN`/`Inf`/dénormaux et le retour final à la transparence bit-exacte.

## Risks & Considerations

- **Contraintes temps réel (`GEMINI.md` section 3)** : zéro allocation, zéro verrou, zéro appel trigonométrique par échantillon en régime établi (`eq_low_cut_ramp_step` précalculé, `cos`/`sin` uniquement sur changement de paramètre ou de sample rate), tous les états gardés contre `NaN`/`Inf` et dénormaux via `flush_denormal()`.
- **Compatibilité avec D3 (`low-cut-f32-precision`)** : le passage ultérieur des biquads en `f64` dans D3 sera totalement orthogonal à la rampe `eq_low_cut_wet` et au drapeau `neutral`.
- **Réponse impulsionnelle et démarrage de session** : l'indicateur `eq_low_cut_primed` garantit qu'une instance neuve (ou après `reset()`) démarrée avec `eq_low_cut_hz > 20.5` applique immédiatement le filtre à `wet = 1.0` sans rampe parasite au démarrage.
- **Contrainte 100 % ASCII (`GEMINI.md` règle 2.2)** : tout code et commentaire ajouté dans `src/lib.rs` devra rester en anglais ASCII strict.
- **Compatibilité état DAW / paramètres** : aucun changement d'ID de paramètre, de plage ou de format d'état sauvegardé.

## Open Questions

- Aucune ambiguïté bloquante : le seuil `EQ_LOW_CUT_BYPASS_RAMP_MS = 15.0` (au milieu de la plage 10–20 ms recommandée par l'audit) limite l'excédent de pente à < 10 % sur un sinus 60 Hz à −6 dBFS tout en restant imperceptible en latence de réactivité UI.
