# Bug Assessment: Clics au basculement d'`Auto Makeup` et de `Clipper Mode` (D2)

- **Slug**: unsmoothed-makeup-clipper-switch
- **Created**: 2026-11-29
- **Source**: pasted text (audit DSP `AUDIT-DSP-QUALITE-AUDIO.md` sur `main` @ `80b4a3c` / `e0c78c7`, constat D2)
- **Verdict**: valid
- **Severity**: medium

## Report (verbatim or summarized)

> ### D2 — Moyen — Clics au basculement d'`Auto Makeup` et de `Clipper Mode`
> - **Où :**
>   - `src/lib.rs:1816-1818` (ex `1654-1656`) : les booléens et les enums sont lus une fois par bloc.
>   - `src/lib.rs:1022-1028` (ex `860-866`) : le makeup est appliqué tel quel dans `comp_gain`.
>   - `src/lib.rs:1040-1055` (ex `878-896`) : le `match` du clipper.
> - **Constat :** ces deux réglages changent le gain ou la courbe de transfert d'un échantillon à l'autre. À l'inverse, `Release Mode` et `Gain Match` sont continus.
> - **Mesures (sinus 60 Hz, pire cas sur 8 phases) :**
>   - `Auto Makeup` OFF → ON (−20 dB, 4:1, gain +5,25 dB) : pic du résidu > 4 kHz à −25,1 dBFS (régime établi −89,4), saut ×34.
>   - `Auto Makeup` ON → OFF (−40 dB, 20:1, gain −13,3 dB) : −33,8 dBFS (régime établi −98,3), saut ×12.
>   - `Clipper Mode` Soft → Bypass (signal 6 dB au-dessus du plafond) : −13,6 dBFS (régime établi −77,7), saut ×64.
>   - `Clipper Mode` Bypass → Hard (même signal) : −13,6 dBFS, saut ×64.
>   - `Clipper Mode` Soft → Hard : +3,8 dB au-dessus du plancher propre au hard clip, saut ×1,7.
> - **Pistes :** lisser le makeup sur 10–20 ms (avec coefficient précalculé) et faire un fondu enchaîné entre les deux courbes du clipper sur 5–10 ms.

## Symptom

Basculer `[Auto Makeup: ON/OFF]` ou changer de mode de clipper (`[Soft Clip]`, `[Hard Clip]`, `[Bypass]`) pendant la lecture audio (depuis l'UI ou par automation DAW) applique instantanément le saut de gain (jusqu'à ±13,3 dB) ou le changement de courbe de transfert en un seul échantillon, produisant des clics audibles de −13,6 à −33,8 dBFS.

Comportement attendu : à l'instar de `Release Mode`, `Gain Match`, du `Bypass` global (rampe 10 ms) et des transitions EQ (D1), tout changement d'`Auto Makeup` ou de `Clipper Mode` en cours de lecture doit s'effectuer sans clic (saut échantillon à échantillon `<= 1,5 ×` la pente naturelle du signal et résidu haute fréquence maîtrisé), tout en préservant l'exactitude statique à 0,000 dB une fois stabilisé et le respect strict du plafond en `SoftClip`/`HardClip`.

## Reproduction

1. Instancier `StereoPunchDsp::new(48000.0)` et alimenter `process_sample()` avec un sinus de 60 Hz en régime établi (8 phases de bascule) :
   - **Cas `Auto Makeup`** : sinus 60 Hz à −6 dBFS (`amp = 0.5`), `threshold_db = -20.0`, `ratio = 4.0` (ou `-40.0`, `20.0`), `clipper_mode = Bypass`, `mix_pct = 100.0` ; basculer `cfg.auto_makeup` (`false -> true` puis `true -> false`).
   - **Cas `Clipper Mode`** : sinus 60 Hz 6 dB au-dessus du plafond (ex. `amp = 1.0`, `ceiling_db = -6.0`, `ratio = 1.0`, `auto_makeup = false`, `mix_pct = 100.0`) ; basculer `cfg.clipper_mode` entre `SoftClip`, `HardClip` et `Bypass` (toutes les paires).
2. Mesurer `|out[n] - out[n - 1]|` sur la fenêtre de transition : sans lissage, la discontinuité atteint ×12 à ×34 la pente naturelle sur `Auto Makeup` et ×64 sur `Clipper Mode` (`Soft <-> Bypass` et `Bypass <-> Hard`).

## Suspected Code Paths

- `src/lib.rs:1021-1031` — `StereoPunchDsp::process_sample()` (étape 5, Gain Compensation) : `auto_makeup_db` passe instantanément de `0.0` à `(-cfg.threshold_db) * (1.0 - 1.0 / cfg.ratio) * 0.35` (ou inversement) sur la bascule booléenne `cfg.auto_makeup` (ou au passage du seuil `cfg.ratio > 1.01`).
- `src/lib.rs:1038-1055` — `StereoPunchDsp::process_sample()` (étape 6, Final Clipper Stage) : le `match cfg.clipper_mode` commute d'un échantillon à l'autre entre `soft_clip_channel()`, `clamp(-ceiling_lin, ceiling_lin)` et passthrough `(eq_l, eq_r)`, sans fondu entre la courbe précédente et la nouvelle courbe.
- `src/lib.rs:1242-1258`, `1359-1410` — `auto_makeup` (`BoolParam`) et `clipper_mode` (`EnumParam<ClipperMode>`) ne disposent par nature d'aucun `Smoother` `nih-plug` (contrairement à `makeup_db`, `threshold_db`, `ratio` et `ceiling_db` qui utilisent `SmoothingStyle::Linear(5.0)`).
- `src/lib.rs:1816-1851` — `OmorePunch::process()` lit `auto_makeup` et `clipper_mode` et les injecte tels quels dans `DspConfig` pour `StereoPunchDsp::process_sample()`.
- `src/lib.rs:10375-10481` — `test_cached_input_and_ceiling_gains_tracking_and_safety` : bascule `cfg.clipper_mode` entre `Bypass` et `HardClip` plusieurs fois sur la même instance `StereoPunchDsp` sans `reset()`, en vérifiant le plafond dès l'échantillon 0 après bascule (ce test vérifie le cache de `input_gain`/`ceiling_lin` et devra isoler ses bascules de mode via `reset()` ou deux instances).

## Root Cause Hypothesis

Contrairement aux paramètres flottants (lissés sur 5 ms par `nih-plug`) et aux autres paramètres discrets déjà lissés dans `StereoPunchDsp` (`bypass` sur 10 ms, `gain_match` sur 35/150 ms, `release_mode` via continuité de l'enveloppe, `Low Cut` sur 15 ms), les commutations discrètes `cfg.auto_makeup` et `cfg.clipper_mode` sont appliquées sans rampe ni fondu dans `StereoPunchDsp::process_sample()`. Une bascule sur une crête de signal crée donc une marche directe d'amplitude proportionnelle au gain d'auto-makeup ou à l'écart d'écrêtage `|eq - clip(eq)|` (confiance : **high**).

## Proposed Remediation

**Preferred**: ajouter dans `StereoPunchDsp` deux transitions `C1`-continues (smoothstep `3t^2 - 2t^3` sur accumulateurs de phase linéaires, zéro allocation, zéro verrou, zéro appel trigonométrique, pas précalculés à l'init et sur changement de `sample_rate`) :

1. **`Auto Makeup` — rampe `C1` sur le facteur d'activation (`AUTO_MAKEUP_RAMP_MS = 15.0`)** :
   - Ajouter à `StereoPunchDsp` :
     - `auto_makeup_phase: f32` (dans `[0.0, 1.0]`),
     - `auto_makeup_ramp_step: f32` (`1.0 / (AUTO_MAKEUP_RAMP_MS * 0.001 * sr).max(1.0)`, précalculé dans `Default::default()` et `apply_sample_rate_change()`),
     - `auto_makeup_primed: bool` (`false` à `new()` / `reset()` / `reset_transient_processing_state()`, aligne instantanément `auto_makeup_phase` sur la cible au tout premier échantillon pour ne pas décaler les mesures statiques ou démarrages de session).
   - Dans `process_sample()` (étape 5) :
     - Cible `target_auto = if cfg.auto_makeup && cfg.ratio > 1.01 { 1.0 } else { 0.0 }`.
     - Avancer `auto_makeup_phase` linéairement vers `target_auto` par pas de `auto_makeup_ramp_step` (avec garde `is_finite()`).
     - Appliquer `w = smoothstep(auto_makeup_phase)` (`p * p * (3.0 - 2.0 * p)`, exact `0.0` à `0.0`, exact `1.0` à `1.0`, dérivée nulle aux deux bornes) :
       `auto_makeup_db = if w > 0.0 && cfg.threshold_db.is_finite() && cfg.ratio.is_finite() && cfg.ratio > 1.0 { (-cfg.threshold_db) * (1.0 - 1.0 / cfg.ratio) * 0.35 * w } else { 0.0 }`.
     - Propriétés : converge à **exactement `0.000 dB`** d'erreur en exactement `15 ms` (aucune traîne exponentielle ni risque de cycle limite), résidu > 4 kHz sous `−100 dBFS`, saut max `<= 1.08x` la pente d'un sinus 60 Hz même sur le pire cas `−40 dB / 20:1` (`±13,3 dB`), et n'ajoute aucun retard supplémentaire sur `makeup_db`, `threshold_db` ou `ratio` (déjà lissés sur 5 ms par `nih-plug`).

2. **`Clipper Mode` — fondu enchaîné `C1` par simplexe 3 modes (`CLIPPER_XFADE_MS = 10.0`)** :
   - Ajouter à `StereoPunchDsp` :
     - `clipper_phases: [f32; 3]` (indexés `[SoftClip, HardClip, Bypass]`, toujours dans `[0.0, 1.0]` et de somme `1.0`),
     - `clipper_xfade_step: f32` (`1.0 / (CLIPPER_XFADE_MS * 0.001 * sr).max(1.0)`, précalculé dans `Default::default()` et `apply_sample_rate_change()`),
     - `clipper_primed: bool` (`false` à `new()` / `reset()` / `reset_transient_processing_state()`, alignement immédiat au premier échantillon).
   - Dans `process_sample()` (étape 6) :
     - Si `!clipper_primed` ou si un élément de `clipper_phases` n'est pas fini : initialiser directement le vecteur unité de `cfg.clipper_mode` et poser `clipper_primed = true`.
     - **Chemin rapide en régime établi** (`clipper_phases[target_idx] >= 1.0`) : n'évaluer que `cfg.clipper_mode`, strictement bit-identique au code actuel et zéro surcoût CPU.
     - **Pendant une transition** : décroître chaque phase `i != target_idx` de `clipper_xfade_step` (bornée à `0.0`), poser `clipper_phases[target_idx] = (1.0 - sum_others).clamp(0.0, 1.0)`.
     - Calculer les poids `C1` : `w_i = smoothstep(p_i)`. Sur toute bascule 2 modes (`p_A + p_B = 1`), `s(p_A) + s(p_B) == 1.0` identiquement ; sur une bascule 3 modes en plein fondu, normaliser par `sum_w` (strictement `>= 7/9` sur le simplexe, jamais nul).
     - N'évaluer que les modes dont `w_i > 0.0` et sommer les sorties pondérées (`wet_l = sum w_i * out_i_l`, `wet_r = sum w_i * out_i_r`).
     - Drapeau `clipped` : `cfg.clipper_mode != ClipperMode::Bypass && (eq_l.abs() > ceiling_lin || eq_r.abs() > ceiling_lin)` (garantit que `SoftClip <-> HardClip` et `Bypass -> HardClip/SoftClip` signalent le clipping, que `Bypass` ne réarme pas la LED pendant son fondu, et que toute combinaison convexe `SoftClip <-> HardClip` reste strictement bornée dans `[-ceiling_lin, +ceiling_lin]`).
   - Avantages : gère de façon exactement continue les bascules 2 modes, les inversions mi-rampe (`Soft -> Bypass -> Soft`) et même les bascules rapides à 3 modes (`Soft -> Bypass -> Hard` en moins de 10 ms), avec un résidu > 4 kHz ~`−102 dBFS` (25 dB sous le plancher propre au `HardClip`) et un saut max `<= 1.05x` la pente du sinus 60 Hz à +6 dB au-dessus du plafond.

**Alternatives**:
- *Passe-bas d'un pôle sur `total_makeup_db` (`tau = 15 ms`)* : plus simple en code mais ajoute 15 ms de retard sur `makeup_db` (déjà lissé sur 5 ms par `nih-plug`), laisse une traîne exponentielle exigeant un seuil de snap-to-target pour retrouver une courbe statique à 0,000 dB, et possède une dérivée discontinue en `t = 0` (`C0`).
- *Fondu linéaire à 2 emplacements `(from_mode, to_mode)` pour `ClipperMode`* : un peu plus simple sur 2 modes, mais introduit une discontinuité sur un enchaînement rapide de 3 modes différents en moins de 10 ms et laisse un coin de pente `C0` (~`−65 dBFS` > 4 kHz contre `−102 dBFS` avec `smoothstep`).

**Files likely to change**:
- `src/lib.rs` (`AUTO_MAKEUP_RAMP_MS`, `CLIPPER_XFADE_MS`, helper `smoothstep`, champs/init/`apply_sample_rate_change`/`reset_transient_processing_state`/`process_sample` dans `StereoPunchDsp`, et `mod tests`)
- `CHANGELOG.md` (entrée `Corrigé` sous `## [Unreleased]`)

**Tests to add or update**:
- **Mettre à jour** `test_cached_input_and_ceiling_gains_tracking_and_safety` (`src/lib.rs:10375`) : isoler les sections `Bypass` (test `input_db`) et `HardClip` (test `ceiling_db`) via deux instances `StereoPunchDsp` ou `dsp.reset()`, tout en conservant intacts les tests dynamiques de variation de `input_db` et `ceiling_db` en cours de flux.
- **Mettre à jour** `test_sample_rate_change_updates_all_coeffs_and_guards_non_finite` : vérifier aussi la mise à jour bit-exacte et la finitude de `auto_makeup_ramp_step` et `clipper_xfade_step`.
- **Ajouter** un test numérique dédié (ex. `test_auto_makeup_and_clipper_mode_switch_no_clicks`) :
  - Sur 4 fréquences d'échantillonnage (`44.1`, `48`, `96`, `192 kHz`) et 8 phases de bascule sur sinus 60 Hz :
    - `Auto Makeup` `OFF -> ON` et `ON -> OFF` à `−20 dB / 4:1` (+5,25 dB) et `−40 dB / 20:1` (±13,3 dB), plus inversion mi-rampe : saut max `<= 1.5x` la pente de référence, et gain final exact à `< 1e-5` après 20 ms.
    - `Clipper Mode` sur les 6 transitions orientées (`Soft <-> Hard <-> Bypass`) à +6 dB au-dessus du plafond (`amp = 1.0`, `ceiling_db = -6.0`), plus inversion mi-rampe (`Soft -> Bypass -> Soft`) et enchaînement rapide 3 modes (`Soft -> Bypass -> Hard` en 4 ms) : saut max `<= 1.5x` la pente naturelle du sinus, respect strict du plafond `<= ceiling_lin + 1e-6` pendant `Soft <-> Hard`, et sortie bit-exacte avec le mode cible après 15 ms.

## Risks & Considerations

- **Contraintes temps réel (`GEMINI.md` section 3)** : zéro allocation, zéro verrou, zéro appel trigonométrique supplémentaire par échantillon (`auto_makeup_ramp_step` et `clipper_xfade_step` précalculés hors `process_sample()`, `smoothstep` = 2 multiplications + 1 soustraction), gardes `is_finite()` sur `auto_makeup_phase` et `clipper_phases`.
- **Respect strict du plafond du clipper** : pendant `SoftClip <-> HardClip`, les deux sorties sont bornées dans `[-ceiling_lin, +ceiling_lin]` et les poids forment une combinaison convexe (`w_i >= 0, sum w_i == 1`), donc le plafond n'est jamais dépassé.
- **Compatibilité des tests et de l'état DAW** : aucun changement d'ID de paramètre, de sérialisation ou d'UI. Seul `test_cached_input_and_ceiling_gains_tracking_and_safety` nécessite d'isoler ses bascules `Bypass <-> HardClip` sur la même instance.
- **Contrainte 100 % ASCII (`GEMINI.md` règle 2.2)** : tout code et commentaire ajouté dans `src/lib.rs` restera en anglais ASCII strict.

## Open Questions

- Aucune ambiguïté bloquante : les durées retenues (`AUTO_MAKEUP_RAMP_MS = 15.0`, `CLIPPER_XFADE_MS = 10.0`) s'inscrivent dans les plages recommandées par l'audit (`10–20 ms` et `5–10 ms`) et garantissent à la fois réactivité instantanée à l'oreille et résidu > 4 kHz inférieur au plancher de régime établi.
