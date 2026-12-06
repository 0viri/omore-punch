# Research: Suréchantillonnage à phase linéaire du clipper de sortie (`010-clipper-oversampling`)

**Date :** 2026-12-05  
**Branche :** `feat/010-clipper-oversampling`  
**Spécification :** [spec.md](./spec.md)

## 1. Architecture de filtrage : demi-bande FIR polyphase en cascade (`2x` et `4x`)

- **Decision :** Utiliser une cascade à deux étages de filtres FIR demi-bande symétriques fenêtrés Kaiser (longueur impaire $N = 4M - 1$), accumulés en `f64` avec repliement symétrique des coefficients :
  - **Étage 1 (`1x <-> 2x`, bande de transition serrée) :** $M_1 = 16$ ($N_1 = 63$ taps, 16 coefficients non nuls uniques), fenêtre de Kaiser $\beta_1 = 9{,}5$, gain DC normalisé exactement à $1{,}0$ ($\sum_{k=0}^{15} c_{1,k} = 0{,}25$, tap central $= 0{,}5$).
  - **Étage 2 (`2x <-> 4x`, bande de transition large) :** $M_2 = 8$ ($N_2 = 31$ taps, 8 coefficients non nuls uniques), fenêtre de Kaiser $\beta_2 = 10{,}0$, gain DC normalisé exactement à $1{,}0$ ($\sum_{k=0}^{7} c_{2,k} = 0{,}25$, tap central $= 0{,}5$).
  - **Alignement entier en `4x` :** ajout d'un retard d'un seul échantillon à la cadence `2x` (`align_prev_l` / `align_prev_r`) entre la décimation de l'étage 2 et la décimation de l'étage 1.
- **Rationale :**
  - Dans un filtre demi-bande impair de longueur $4M - 1$, tous les coefficients d'indice pair hors centre sont **strictement nuls**, ce qui divise par deux le nombre de multiplications et réduit la phase paire de l'upsampler à un simple retard pur sans multiplication.
  - Le retard de groupe d'un étage `2x` (interpolation + décimation) vaut $(2M_1 - 1) + (2M_1 - 1) = 4M_1 - 2$ échantillons à cadence `2x`, soit exactement **$L_{2x} = 2M_1 - 1 = 31$ échantillons entiers** à cadence hôte (`0,65 ms` à `48 kHz`).
  - Sans alignement, l'étage 2 ajouterait $2M_2 - 1 = 15$ échantillons à cadence `2x` (soit $7{,}5$ échantillons à cadence `1x`, demi-échantillon fractionnaire incompatible avec une ligne à retard sèche entière). L'ajout d'un retard d'un échantillon à cadence `2x` porte le retard interne à $2M_2 = 16$ échantillons à cadence `2x` ($= M_2 = 8$ échantillons à cadence `1x`), soit exactement **$L_{4x} = 2M_1 + M_2 - 1 = 39$ échantillons entiers** à cadence hôte (`0,81 ms` à `48 kHz`).
  - Les dimensions de tous les tampons circulaires sont des **puissances de 2 exactes** ($2M_1 = 32$, $M_1 = 16$, $2M_2 = 16$, $M_2 = 8$, et ligne à retard sèche de $64$ emplacements), permettant un indexage par masque binaire (`& (N - 1)`) sans division, sans modulo, sans décalage mémoire et sans aucune allocation sur le tas.
  - Le calcul interne en `f64` élimine tout bruit d'arrondi de convolution (cohérent avec le passage `f64` des biquads EQ livré en D3).
- **Alternatives considered :**
  - *Filtre FIR direct 4-phases (`4x` mono-étage) :* environ 2× plus de MACs qu'une cascade demi-bande car il ne bénéficie pas de la bande de transition très large de l'étage interne ni des zéros demi-bande.
  - *Filtres IIR demi-bande passe-tout (phase minimale) :* latence plus faible mais rotation de phase non linéaire dans l'aigu, provoquant un filtrage en peigne avec le chemin sec en mix parallèle (`Mix 50 %`).
  - *ADAA ordre 1 :* rejeté par l'utilisateur lors de l'arbitrage D4 (gain anti-repliement inférieur et retard de `0,5` échantillon incompatible avec un chemin sec bit-exact aligné en phase).
  - *Étage 1 plus long ($M_1 = 20$, $L_{2x} = 39$, $L_{4x} = 47$) :* n'améliore pas le `7 kHz` (`-49,3 / -79,2 dB` contre `-49,3 / -79,1 dB`), augmente la latence de 20 % et perd les tailles de tampons en puissance de 2 exacte (`40` et `20` au lieu de `32` et `16`).

### Résultats de simulation numérique (prototype Python validé)

| Métrique | `1x` (Off) | `2x` (`M1=16, b=9.5`) | `4x` (`+ M2=8, b=10.0`) | Cible Spec (`spec.md`) |
|---|---:|---:|---:|---|
| Latence entière exacte (`L`) | `0` spl (`0,00 ms`) | `31` spl (`0,65 ms` @ 48k) | `39` spl (`0,81 ms` @ 48k) | `<= 96` spl (`<= 2 ms` @ 48k) |
| Erreur de symétrie impulsionnelle autour de `L` | `0` | `0,000e+00` | `0,000e+00` | Phase linéaire exacte |
| Réponse `Mix 50 %` (`20 Hz–18 kHz` @ 48 kHz) | `0,0000 dB` | `±0,0002 dB` | `±0,0002 dB` | `±0,2 dB` (SC-003) |
| Réponse `Mix 50 %` (`20 Hz–16 kHz` @ 44,1 kHz) | `0,0000 dB` | `±0,0002 dB` | `±0,0002 dB` | `±0,2 dB` (SC-003) |
| Bande coupée étage 1 (`>= 29 kHz` @ 48 kHz) | N/A | `−93,8 dB` | `−93,8 dB` | — |
| Bande coupée étage 2 (`>= 0,375 * f4x`) | N/A | N/A | `−97,1 dB` | — |
| Repliement `7 kHz` @ `+6 dB`, **Hard Clip** | `−24,7 dB` | `−36,9 dB` (`+12,2 dB`) | `−49,3 dB` (`+24,6 dB`) | `2x <= −35`, `4x <= −45 dB` (SC-001) |
| Repliement `7 kHz` @ `+6 dB`, **Soft Clip** | `−27,3 dB` | `−44,6 dB` (`+17,3 dB`) | `−79,1 dB` (`+51,8 dB`) | `2x <= −42`, `4x <= −67 dB` (SC-001) |
| Repliement `10 kHz` @ `+6 dB`, **Hard / Soft** | `−12,2 / −13,6 dB` | `−30,8 / −39,6 dB` | `−43,4 / −60,2 dB` | Forte atténuation |

### Coefficients constants exacts (`f64`, précalculés hors runtime)

- `OS_STAGE1_COEFFS: [f64; 16]` (`M1 = 16`, Kaiser `beta = 9.5`, $\sum c_k = 0.25$) et `OS_STAGE2_COEFFS: [f64; 8]` (`M2 = 8`, Kaiser `beta = 10.0`, $\sum c_k = 0.25$) stockés en constantes `const` dans `src/lib.rs` (192 octets en `.rodata`, zéro calcul transcendant à l'initialisation comme dans `process()`).

## 2. Intégration du clipper, des fondus de mode (`D2`) et du plafond

- **Decision :**
  - Conserver le calcul de rampe simplexe 3 modes (`CLIPPER_XFADE_MS = 10.0`) une fois par échantillon hôte pour produire les poids normalisés `(w0, w1, w2)` de la trame courante.
  - En `1x` (`Oversampling::Off`), exécuter le chemin existant sans aucun suréchantillonnage ni ligne à retard (bit-exact avec le code actuel, plafond strict `<= ceiling_lin`).
  - En `2x` et `4x`, faire systématiquement passer `(eq_l, eq_r)` dans le suréchantillonneur — **y compris lorsque `ClipperMode::Bypass` est actif** (où la non-linéarité devient l'identité `w2 == 1.0`) — et évaluer la courbe pondérée `(w0, w1, w2)` sur chacun des 2 ou 4 sous-échantillons, en agrégeant `clipped = c0 || c1 [|| c2 || c3]`.
  - Ne **pas** appliquer de clamp dur supplémentaire au plafond `ceiling_lin` après la décimation en `2x`/`4x` (la sortie finale passe uniquement par `sanitize_sample()` qui protège contre `NaN`/`Inf`/dénormaux et borne à `[-4.0, +4.0]`).
- **Rationale :**
  - Maintenir le suréchantillonneur en ligne pendant `ClipperMode::Bypass` (quand `Oversampling != 1x`) garantit une latence rigoureusement constante (`31` ou `39` échantillons) lors des comparaisons A/B entre `Soft Clip`, `Hard Clip` et `Bypass` (FR-007) ET garde les registres FIR préchauffés pour des fondus `CLIPPER_XFADE_MS` 100 % sans clic (aucun transitoire de filtre à froid).
  - Un second écrêtage dur après décimation à cadence `1x` re-écrêterait les crêtes de Gibbs naturelles d'une onde carrée limitée en bande (`4/π ≈ +2,1 dB` sur un sinus haute fréquence écrêté en dur) et réinjecterait immédiatement le repliement à `1x`.
  - L'agrégation `OR` sur les sous-échantillons détecte aussi les crêtes inter-échantillons qui dépassent `ceiling_lin` dans le domaine suréchantillonné (US1 AS3, FR-009).
- **Alternatives considered :**
  - *Bypasser le FIR quand `ClipperMode::Bypass` et basculer sur une ligne à retard dédiée :* obligerait quand même à maintenir le FIR alimenté en arrière-plan pour éviter un transitoire de 39 échantillons au retour vers `Soft Clip`/`Hard Clip`, sans gain CPU.

## 3. Alignement du chemin sec, `Gain Match` et `Bypass` global sans clic

- **Decision :**
  - Ajouter une ligne à retard stéréo `StereoDelayLine<64>` (`[f32; 64]` par canal, masque `& 63`, zéro allocation) dans `StereoPunchDsp`, alimentée à **chaque échantillon** (y compris en bypass global établi) par `(dry_l, dry_r)` déjà sanitisé, avec court-circuit direct `(dry_l, dry_r)` quand `delay == 0` (`1x`).
  - Utiliser `(delayed_dry_l, delayed_dry_r)` pour :
    1. le mix parallèle (`Mix Dry/Wet`), assurant une sortie bit-exacte retardée à `Mix = 0 %` et une somme en phase à `±0,0002 dB` à `Mix = 50 %` ;
    2. la référence d'entrée `in_sq` du `Gain Match`, supprimant tout biais temporel entre entrée et sortie sur les transitoires ;
    3. le `Bypass` global (rampe soft-bypass `10 ms` et bypass établi bit-exact retardé de `L` échantillons).
  - **Préchauffage sans clic au retour du `Bypass` global en `2x` / `4x` :** lors de l'entrée en bypass global établi (`!self.bypass_settled`), réinitialiser `clipper_os.reset()` (économie CPU complète des filtres FIR en bypass établi) et armer un compteur `bypass_unbypass_prime_remaining = L` (`0` en `1x`, `31` en `2x`, `39` en `4x`). Lorsque `cfg.bypass` repasse à `false`, pendant les `L` premiers échantillons (`<= 0,88 ms` à `44,1 kHz`), la chaîne traitée (EQ + `clipper_os`) tourne pour remplir intégralement le pipeline FIR tandis que `bypass_wet` reste à `0.0` (sortie = `delayed_dry` bit-exacte) ; dès l'échantillon `L`, la rampe linéaire `10 ms` démarre avec `clipper_os` déjà aligné en régime établi (durée totale `<= 10,9 ms`, conforme à Spec 008 SC-002 `<= 20 ms`, sans bosse de démarrage de ~8 % qui se produirait si la rampe commençait pendant les `L` zéros initiaux du FIR).
- **Rationale :**
  - Sans ce préchauffage de `L` échantillons, un filtre FIR réinitialisé en bypass produirait `L` zéros au démarrage puis sortirait brutalement alors que `bypass_wet` aurait déjà atteint `39 / 441 ≈ 8,8 %` à `44,1 kHz`, créant un léger saut perceptible. Avec ce mécanisme, le bypass établi garde un coût FIR nul, le retour actif reste parfaitement continu et le mode `1x` (`L = 0`) reste 100 % inchangé bit à bit.
- **Alternatives considered :**
  - *Laisser tourner les FIR en continu pendant le bypass établi :* consommerait ~66–134 MACs/trame inutilement en bypass pour un gain nul par rapport aux `0,8 ms` de préchauffage.

## 4. Déclaration de latence hôte (VST3 et CLAP via `nih-plug`)

- **Decision :**
  - Appeler `context.set_latency_samples(latency)` dans `OmorePunch::initialize()` (à partir de `self.params.oversampling.value().latency_samples()`) et dans `OmorePunch::process()` uniquement lorsqu'un changement est détecté par rapport à `self.reported_latency: u32`.
  - Conserver les proxys locaux `mod vst3` et `mod clap` inchangés.
- **Rationale :**
  - Vérification directe du code source `nih-plug` (`de42101`) :
    - Dans `WrapperInitContext` et `WrapperProcessContext` (VST3 et CLAP), `set_latency_samples` effectue uniquement un `AtomicU32::swap` lock-free et ne planifie `Task::TriggerRestart(RestartFlags::kLatencyChanged)` (VST3) ou `Task::LatencyChanged` (CLAP) sur le thread principal que lorsque l'ancienne latence diffère — **100 % RT-safe, zéro allocation, zéro verrou**.
    - `Vst3GainReductionProxy::get_latency_samples()` (`src/lib.rs:3965`) délègue déjà à `(*self.inner).get_latency_samples()`.
    - `mod clap::clap_get_extension()` (`src/lib.rs:3531`) délègue déjà `CLAP_EXT_LATENCY` (`clap.latency`) au wrapper `nih-plug`.
    - En VST3 (`set_state_inner`) comme en CLAP (`load_state`), le chargement d'un état alors que le plugin est déjà initialisé rappelle `Plugin::initialize()`, ce qui resynchronise automatiquement la latence hôte dès le chargement d'un preset ou projet ; le contrôle dans `process()` couvre en plus tout changement en lecture (clic UI ou automation DAW).
- **Alternatives considered :**
  - *Intercepter `clap.latency` ou `kLatencyChanged` dans les proxys locaux :* inutile, la délégation existante transmet déjà l'extension et le redémarrage de latence de façon transparente.

## 5. Paramètre DAW, sanitisation d'état et intégration UI (`900x650`)

- **Decision :**
  - Ajouter `pub enum Oversampling { Off ("1x"), X2 ("2x"), X4 ("4x") }` avec `#[derive(Enum, Default)]` et `#[id = "oversampling"] pub oversampling: EnumParam<Oversampling>` (défaut `Oversampling::Off`, nom DAW `"Oversampling"`, libellés `"1x (Off)"`, `"2x"`, `"4x"`).
  - Enregistrer `EnumParamSpec { id: "oversampling", default_id: "1x", variant_ids: &["1x", "2x", "4x"] }` dans `ENUM_PARAM_SPECS` pour la sanitisation automatique et la rétrocompatibilité des sessions/presets antérieurs.
  - Placer le sélecteur UI dans l'espace horizontal disponible à droite des deux potentiomètres `Clip Ceiling` et `Mix Dry/Wet` dans la section `2. OUTPUT CLIPPER & PARALLEL MIX` (`~270 px` libres sur `498 px` utiles × `94 px` de hauteur) : libellé `Oversampling:`, rangée de boutons ASCII `[1x] [2x] [4x]` (style ambre actif identique à `Clipper Mode:` et `Release Mode:`), et affichage compact `Latency: 0 spl` / `31 spl` / `39 spl` (100 % ASCII).
- **Rationale :**
  - `test_ui_layout_column_widths_fit_window` montre que la colonne gauche occupe actuellement `580 px` sur `602 px` disponibles (`22 px` de marge verticale) : ajouter une ligne verticale supplémentaire dans la section 2 ferait déborder la hauteur (`580 + 26 = 606 > 602 px`). Utiliser la moitié droite vide de la rangée de potentiomètres de la section 2 ajoute **`0 px` de hauteur**, équilibre visuellement la section 2 et reste largement dans les `498 px` de largeur (`110 + 8 + 110 + 14 + ~220 = 462 px`).
- **Alternatives considered :**
  - *Ajouter le sélecteur sur la ligne `Clipper Mode:` :* trop étroit horizontalement (`~355 + 210 = 565 > 498 px`).
  - *Agrandir la fenêtre au-delà de `900x650` :* contreviendrait à la constitution (section GUI) et à `SC-005`.
