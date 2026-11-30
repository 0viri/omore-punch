# Bug Assessment: Sursaut de niveau en sortie de bypass dû à la remise à zéro de l'enveloppe GR (D5)

- **Slug**: unbypass-gr-restart-burst
- **Created**: 2026-11-29
- **Source**: pasted text (audit DSP `AUDIT-DSP-QUALITE-AUDIO.md` sur `main` @ `80b4a3c` / `7b3627c`, constat D5)
- **Verdict**: valid
- **Severity**: low

## Report (verbatim or summarized)

> ### D5 — Faible — Sortie du bypass : le compresseur repart sans réduction de gain
> - **Où :** `src/lib.rs:1141-1142` (ex `770-772`), qui appelle `reset_transient_processing_state()` (`src/lib.rs:576-592`, ex `439-449`) à chaque échantillon bypassé.
> - **Constat :** pendant le bypass, l'enveloppe est remise à zéro. Au retour, le chemin traité applique tout le makeup sans aucune réduction de gain, jusqu'à ce que l'attaque ait rattrapé. Il en résulte un sursaut de niveau d'autant plus long que l'attaque est lente.
> - **Mesure (sinus 60 Hz à −6 dBFS) :**
>   - Réglages du guide (attaque 3 ms) : +0,7 dB pendant quelques millisecondes, négligeable.
>   - Attaque 30 ms, seuil −40 dB, 20:1, Auto Makeup (+13,3 dB) : crête à −2,4 dBFS contre −22,7 dBFS en régime établi, soit +20 dB. L'excès reste supérieur à 3 dB pendant 90 ms.
> - **Référentiel :** `specs/008-bypass-button/spec.md`, SC-002 (transition sans discontinuité brusque, achevée en moins de 20 ms). La rampe de 10 ms est propre, mais l'excès de niveau dure 90 ms.
> - **Pistes :** laisser tourner le détecteur et l'enveloppe pendant le bypass, alimentés par l'entrée. Ou figer l'enveloppe au lieu de la remettre à zéro. Dans les deux cas, les vu-mètres peuvent continuer à afficher 0 dB de GR (FR-008).

## Symptom

Lorsque le Bypass global est établi (`cfg.bypass && self.bypass_wet <= 0.0`), `StereoPunchDsp::process_sample()` appelle `reset_transient_processing_state()` à chaque échantillon, remettant à `0.0` les enveloppes de réduction de gain (`env_gr_db`, `auto_slow_gr_db`) ainsi que les registres du filtre passe-haut de sidechain (`sc_prev_*`). Au retour en mode actif (`cfg.bypass = false`), alors que la rampe soft-bypass de `10 ms` ramène le signal traité à `100 %`, tout le gain de compensation (`Auto Makeup` + `Makeup`) est immédiatement appliqué avec `env_gr_db = 0.0` tant que la constante d'attaque n'a pas rechargé l'enveloppe. Avec une attaque de `30 ms` (`−40 dB`, `20:1`, `Auto Makeup ON`), cela provoque un sursaut de `+20 dB` au-dessus du régime établi (et `+3,6 dB` au-dessus même du signal sec), durant environ `90 ms` — au-delà des `20 ms` de stabilisation demandés par `specs/008-bypass-button/spec.md` (SC-002).

Comportement attendu : conformément à `specs/008-bypass-button/spec.md` (FR-003, FR-005, FR-008, FR-009, SC-001, SC-002), la sortie en bypass établi reste strictement bit-exacte (`dry_l`, `dry_r`), la GR affichée (UI et hôte VST3/CLAP) reste à `0.0 dB`, `clipped` reste `false` et `Gain Match` reste figé ; au retour du bypass, la transition se stabilise en `<= 20 ms` sans sursaut de niveau (crête après la rampe de `10 ms` dans `±1 dB` du régime établi, sans dépasser la crête du signal sec pendant la rampe).

## Reproduction

1. Instancier `StereoPunchDsp::new(48000.0)` avec `attack_ms: 30.0`, `release_ms: 80.0`, `threshold_db: -40.0`, `ratio: 20.0`, `auto_makeup: true`, `makeup_db: 0.0`, `clipper_mode: ClipperMode::Bypass`, `mix_pct: 100.0`, `gain_match: false`.
2. Alimenter `process_sample()` avec un sinus `60 Hz` à `−6 dBFS` (`amp = 0.5`) pendant `0,5 s` en mode actif et mesurer la crête de régime établi (~`−22,7 dBFS`).
3. Activer `cfg.bypass = true` pendant `0,5 s` (le bypass s'établit et remet `env_gr_db` à `0.0`).
4. Désactiver `cfg.bypass = false` et observer la crête sur `[10 ms, 110 ms]` (juste après la rampe soft-bypass de `10 ms`) : la crête monte à ~`−2,4 dBFS` (`+20 dB` au-dessus du régime établi et au-dessus même de l'entrée sèche `−6 dBFS`), et l'excès reste `> +3 dB` pendant ~`90 ms`.

## Suspected Code Paths

- `src/lib.rs:576-592` — `StereoPunchDsp::reset_transient_processing_state()` : remet à `0.0` à la fois l'étage détecteur/enveloppe (`env_gr_db`, `auto_slow_gr_db`, `sc_prev_*`) et les étages audio en aval (EQ biquads, rampes `eq_low_cut`, `auto_makeup`, `clipper`).
- `src/lib.rs:1140-1150` — `StereoPunchDsp::process_sample()` : court-circuite tout le détecteur et appelle `reset_transient_processing_state()` dès que `cfg.bypass && self.bypass_wet <= 0.0`, effaçant `env_gr_db`, `auto_slow_gr_db` et `sc_prev_*` pendant toute la durée du bypass.
- `src/lib.rs:1152-1228` — `StereoPunchDsp::process_sample()` (étapes 1 à 4) : mise à jour des coefficients de balistique / sidechain HPF, `Input Trim`, `Sidechain HPF`, détecteur de crête stéréo lié et enveloppe `env_gr_db` / `auto_slow_gr_db` — entièrement feed-forward et sans effet sur `(dry_l, dry_r)`.
- `src/lib.rs:2060-2085` — `OmorePunch::process()` : publie `reported_gr = if block_active && !last_bypass { self.dsp.env_gr_db } else { 0.0 }` et ignore `block_max_gr`/`block_clipped` lorsque `bypass == true`, garantissant déjà `0.0 dB` de GR sur l'UI et les hôtes VST3/CLAP même si `self.dsp.env_gr_db` reste vivant en interne.

## Root Cause Hypothesis

Lors de l'implémentation du soft-bypass (`008-bypass-button`), `reset_transient_processing_state()` a été réutilisé tel quel dans la branche de bypass établi de `process_sample()` afin d'éviter de laisser des états périmés dans les filtres EQ ou le détecteur. Si cette remise à zéro convient aux filtres audio post-compresseur (et à `reset()` / `sync_bypass_state(true)`), effacer `env_gr_db` et `auto_slow_gr_db` pendant le flux audio en bypass prive le compresseur de sa réduction de gain au moment du retour actif, créant un sursaut d'autant plus long que `attack_ms` est lent (confiance : **high**).

## Proposed Remediation

**Preferred**: laisser tourner le détecteur feed-forward et l'enveloppe (`env_gr_db`, `auto_slow_gr_db`, `sc_prev_*`) en continu pendant le bypass établi, alimentés par le signal d'entrée déjà sanitisé `(dry_l, dry_r)` :

1. **Séparer la réinitialisation des étages audio en aval (`reset_bypassed_audio_stage_state()`) de la réinitialisation complète (`reset_transient_processing_state()`)** :
   - Extraire `reset_bypassed_audio_stage_state(&mut self)` qui remet à zéro uniquement les étages post-détecteur non exécutés en bypass établi (`eq_low_cut.reset()`, `eq_mid_cut.reset()`, `eq_high_shelf.reset()`, `eq_low_cut_wet = 0.0`, `eq_low_cut_primed = false`, `auto_makeup_phase = 0.0`, `auto_makeup_primed = false`, `clipper_phases = [1.0, 0.0, 0.0]`, `clipper_primed = false`).
   - `reset_transient_processing_state(&mut self)` (conservé pour `reset()` et `sync_bypass_state(true)`) réinitialise toujours le détecteur (`env_gr_db`, `auto_slow_gr_db`, `sc_prev_*`) puis appelle `reset_bypassed_audio_stage_state()`.
2. **Déplacer le retour anticipé du bypass établi juste après l'étape 4 (enveloppe) dans `StereoPunchDsp::process_sample()`** :
   - Exécuter systématiquement les étapes 1 à 4 (`update_ballistics`, `update_sidechain_hpf`, `resolve_input_gain`, sidechain HPF, détecteur de crête stéréo lié, calcul `target_gr_db`, mise à jour `auto_slow_gr_db` et `env_gr_db`) à partir de `(dry_l, dry_r)` déjà sanitisé/borné dans `[-4.0, 4.0]`.
   - Juste après l'étape 4 (avant `update_eq`, `comp_gain`/`powf`, EQ `f64`, clipper, mix parallèle et `Gain Match`), tester `if cfg.bypass && self.bypass_wet <= 0.0` :
     - appeler `self.reset_bypassed_audio_stage_state()` ;
     - retourner `SampleOutput { out_l: dry_l, out_r: dry_r, gr_db: 0.0, clipped: false, gain_match_db: self.gm_gain_db }`.
   - Propriétés garanties :
     - **Transparence bit-exacte en bypass** (SC-001, FR-003) et protection anti-`NaN`/`Inf`/`±4.0` intacte (FR-004).
     - **Metering 100 % conforme à FR-008 et FR-009** : `SampleOutput.gr_db == 0.0`, `clipped == false`, `OmorePunch::process()` publie `reported_gr = 0.0` vers l'UI, VST3 (`IGainReductionInfo`) et CLAP (`clap.gain-adjustment-metering/0`), et `Gain Match` reste strictement figé.
     - **Adaptation dynamique complète** : suit fidèlement les changements de niveau (passage fort → silence → retour actif sans trou de niveau, silence → passage fort → retour actif sans sursaut), les changements de réglages (`Threshold`, `Ratio`, `Attack`, `Release`, `Release Mode`, `SC HPF`, `Input Trim`) effectués pendant le bypass, ainsi qu'un démarrage déjà bypassé (`sync_bypass_state(true)`).
     - **Économie CPU maintenue en bypass** : `update_eq`, `powf` de `comp_gain`, les 3 biquads `f64`, le clipper (`tanh`) et le `Gain Match` restent court-circuités en bypass établi.

**Alternatives**:
- *Figer `env_gr_db` et `auto_slow_gr_db` pendant le bypass au lieu de les remettre à zéro* : corrige le cas d'un signal stationnaire, mais produit un défaut inverse (trou de niveau de −20 dB) si le signal baisse ou passe au silence pendant le bypass avant le retour actif, et ne corrige pas le cas d'un bypass activé sur du silence puis désactivé pendant un passage fort.

**Files likely to change**:
- `src/lib.rs` (`StereoPunchDsp::reset_bypassed_audio_stage_state`, `reset_transient_processing_state`, `process_sample`, et `mod tests`)
- `CHANGELOG.md` (entrée `Corrigé` sous `## [Unreleased]`)

**Tests to add or update**:
- **Ajouter** un test numérique dédié (ex. `test_unbypass_slow_attack_no_level_burst`) couvrant `44.1`, `48`, `96` et `192 kHz` :
  - **Reproduction D5 (`attack_ms = 30.0`, `threshold_db = -40.0`, `ratio = 20.0`, `auto_makeup = true`, sinus `60 Hz` à `−6 dBFS`)** :
    - Vérifier que pendant la rampe soft-bypass (`0..10 ms`), la sortie ne dépasse jamais la crête du signal sec (`<= dry_peak + 0.1 dB`, contre `+3,6 dB` au-dessus du sec avant correctif).
    - Vérifier que dès la fin de la rampe de `10 ms` (fenêtre `[10 ms, 110 ms]`), la crête ne dépasse pas de plus de `0.5 dB` celle du régime établi (seuil encore plus strict que le `1 dB` suggéré par l'audit, contre `+20 dB` avant correctif).
    - Vérifier que pendant tout le bypass, `out.gr_db == 0.0`, `!out.clipped`, et `out_l/out_r` restent bit-exacts à `(dry_l, dry_r)`.
  - **Scénarios dynamiques (validant le suivi live par rapport à un simple gel)** :
    - Passage fort → bypass → silence (`0.5 s`) → unbypass : `env_gr_db` est bien retombé sous `0.5 dB` pendant le silence en bypass (pas de trou de niveau).
    - Démarrage déjà bypassé (`sync_bypass_state(true)`) → signal fort (`0.5 s`) pendant le bypass → unbypass : aucune surtension après la rampe de `10 ms`.
    - Vérifier également en mode `ReleaseMode::AutoPunch` avec `sc_hpf_hz = 120.0` (suivi de `auto_slow_gr_db` et du filtre sidechain pendant le bypass).

## Risks & Considerations

- **Contraintes temps réel (`GEMINI.md` section 3)** : zéro allocation, zéro verrou, aucun appel trigonométrique en régime établi (`update_ballistics` et `update_sidechain_hpf` ne recalculent qu'en cas de changement de paramètre ou de `sample_rate`), entrée du détecteur déjà sanitisée/bornée par `sanitize_sample()`, états protégés par `flush_denormal()` et `flush_non_negative_denormal()`.
- **Cohérence du cache EQ en sortie de bypass** : en appelant `update_eq()` uniquement hors bypass établi tout en réinitialisant `eq_low_cut_primed = false` dans `reset_bypassed_audio_stage_state()`, tout changement d'EQ effectué pendant le bypass est appliqué proprement dès l'échantillon 0 de la sortie de bypass sans double crossfade.
- **Télémétrie et metering hôte (Spec 008 FR-008 / FR-009)** : les 4 tests existants (`test_bypass_transparency_and_safety_clamp`, `test_bypass_smooth_transition_no_clicks`, `test_bypass_parameter_daw_integration_and_compat`, `test_bypass_freezes_gain_match_and_clears_gr_and_clip`) doivent rester 100 % verts sans modification.
- **Contrainte 100 % ASCII (`GEMINI.md` règle 2.2)** : tout code et commentaire ajouté dans `src/lib.rs` restera en anglais ASCII strict.

## Open Questions

- Aucune ambiguïté bloquante : le suivi continu du détecteur feed-forward pendant le bypass résout à la fois le sursaut de retour de bypass (D5) et les transitions dynamiques (fort ↔ silence), sans impact sur la transparence bit-exacte ni sur le metering `0.0 dB` en bypass.
