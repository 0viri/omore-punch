# Contracts: Suréchantillonnage du clipper (`010-clipper-oversampling`)

**Date :** 2026-12-05  
**Branche :** `feat/010-clipper-oversampling`  
**Spécification :** [spec.md](../spec.md)

## 1. Contrat de paramètre DAW & persistance d'état (`Plugin::filter_state`)

| Propriété | Valeur contractuelle |
|---|---|
| Parameter ID (JSON / `nih-plug`) | `"oversampling"` |
| Display Name (VST3 / CLAP) | `"Oversampling"` |
| Variants (ordre d'index) | `0 => "1x"` (`"1x (Off)"`), `1 => "2x"` (`"2x"`), `2 => "4x"` (`"4x"`) |
| Default | `"1x"` (`Oversampling::Off`) |
| Nombre total de paramètres exposés | `18` (ajout de `"oversampling"` aux `17` paramètres existants ; aucun ID existant modifié) |
| Legacy state sans `"oversampling"` | `sanitize_plugin_state()` insère `"oversampling": ParamValue::String("1x")` |
| Valeur invalide / index hors bornes | Repli déterministe vers `"1x"` |
| IDs de compatibilité DAW | VST3 Class ID et CLAP ID strictement inchangés |

## 2. Contrat de latence hôte (VST3 & CLAP)

| Mode `oversampling` | Latence VST3 (`IAudioProcessor::get_latency_samples`) | Latence CLAP (`clap.latency::get`) | Notification hôte au changement |
|---|---:|---:|---|
| `1x` (`Off`) | `0` | `0` | `RestartFlags::kLatencyChanged` (VST3) / `clap_host_latency::changed` (CLAP) via `set_latency_samples` |
| `2x` (`X2`) | `31` | `31` | Idem (uniquement si `new_latency != reported_latency`) |
| `4x` (`X4`) | `39` | `39` | Idem (uniquement si `new_latency != reported_latency`) |

**Invariants :**
- `initialize()` déclare toujours la latence correspondant au paramètre courant (`0`, `31` ou `39`), y compris après chargement d'une session ou d'un preset.
- Basculer `ClipperMode` (`SoftClip`, `HardClip`, `Bypass`) ou le `Bypass` global ne change **jamais** la latence déclarée pour un facteur `Oversampling` donné.

## 3. Contrat comportemental DSP (`StereoPunchDsp`)

- **Mode `1x` :**
  - `active_latency_samples() == 0`.
  - Sortie bit-identique au comportement antérieur sur tous les chemins (`SoftClip`, `HardClip`, `Bypass`, `Mix 0 % / 50 % / 100 %`, `Bypass` global, `Gain Match`).
  - Plafond strict échantillon par échantillon `<= ceiling_lin` en `SoftClip` et `HardClip` (hors `Mix < 100 %` et `Gain Match`).
- **Modes `2x` et `4x` :**
  - **Anti-repliement (`7 kHz`, `+6 dB` au-dessus de `0 dBFS`, `fs = 48 kHz`) :**
    - `2x` : aliasing total `<= −35 dB` (`HardClip`) et `<= −42 dB` (`SoftClip`).
    - `4x` : aliasing total `<= −45 dB` (`HardClip`) et `<= −67 dB` (`SoftClip`).
  - **Transparence retardée (`Mix = 0 %` et `Bypass` global établi) :**
    - `out[n] == sanitize_sample(in[n - L])` bit à bit pour tout `n >= L` (`L = 31` en `2x`, `L = 39` en `4x`).
  - **Alignement de phase en mix parallèle (`Mix = 50 %`, compresseur off, EQ neutre, signal `-12 dBFS` sous le genou du clipper) :**
    - Réponse en fréquence dans `±0,2 dB` de `20 Hz` à `18 kHz` (`fs >= 48 kHz`) et de `20 Hz` à `16 kHz` (`fs = 44,1 kHz`).
  - **Détection `[CLIP]` :** `SampleOutput.clipped == true` si au moins un sous-échantillon du domaine suréchantillonné dépasse `ceiling_lin` avec une courbe d'écrêtage active (`w0 > 0.0 || w1 > 0.0`), et `false` en `Bypass` global ou `ClipperMode::Bypass` établi.
  - **Sécurité temps réel & sanitisation :** zéro allocation, zéro verrou, zéro appel transcendant à l'exécution en régime établi, états FIR et ligne à retard protégés contre `NaN`/`Inf`/dénormaux (`<= 1e-20`), sortie bornée dans `[-4.0, +4.0]`.

## 4. Contrat UI (`egui`, 100 % ASCII, fenêtre `900x650`)

- **Emplacement :** Section `2. OUTPUT CLIPPER & PARALLEL MIX`, bloc vertical compact à droite des cellules `Clip Ceiling` et `Mix Dry/Wet` (hauteur ajoutée `0 px`).
- **Éléments (ASCII pur, police `monospace()`) :**
  - Libellé : `Oversampling:`
  - Boutons mutuellement exclusifs : `[1x]`, `[2x]`, `[4x]` (encadrés par `begin_set_parameter` / `set_parameter` / `end_set_parameter`, fond ambre `rgb(195, 125, 20)` sur le choix actif, gris `rgb(45, 48, 58)` sur les inactifs).
  - Indicateur de latence : `Latency: 0 spl` / `Latency: 31 spl` / `Latency: 39 spl`.
- **Contrainte géométrique :** Tous les widgets tiennent dans `UI_LEFT_COL_WIDTH = 510.0 px` et `UI_WINDOW_HEIGHT = 650 px` sans débordement (vérifié empiriquement par `test_ui_layout_column_widths_fit_window`).
