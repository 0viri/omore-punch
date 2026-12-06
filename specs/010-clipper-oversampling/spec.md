# Feature Specification: Suréchantillonnage à phase linéaire du clipper de sortie

**Feature Branch**: `feat/010-clipper-oversampling`

**Created**: 2026-12-05

**Status**: Draft

**Input**: User description: "Réduire le repliement spectral du clipper de sortie (constat D4 de l'audit DSP) via un suréchantillonnage à phase linéaire limité à l'étage clipper, avec un sélecteur exposé 1x (Off) / 2x / 4x (défaut 1x pour zéro latence et rétrocompatibilité totale) et un alignement de retard entier sur le chemin sec pour le mix parallèle et le bypass."

## Clarifications

### Session 2026-12-05

- Q: Quelle approche DSP retenir pour réduire le repliement spectral du clipper (D4) ? → A: Suréchantillonnage à phase linéaire limité à l'étage clipper, avec retard entier identique sur le chemin sec (alignement de phase garanti en mix parallèle et transparence bit-exacte retardée en bypass).
- Q: Le suréchantillonnage doit-il être fixe ou sélectionnable ? → A: Sélecteur exposé dans l'interface graphique et auprès du DAW avec trois choix : `1x` (Off), `2x` et `4x` (zéro latence en prise de son / tracking, `2x` ou `4x` en mixage).
- Q: Quelle valeur par défaut retenir ? → A: `1x` (Off) par défaut partout (0 échantillon de latence par défaut et rétrocompatibilité totale avec les projets et presets existants).

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Écrêtage propre sans repliement spectral audible en mixage (Priority: P1)

En tant qu'ingénieur du son ou producteur utilisant Omore Punch sur un bus batterie, je veux pouvoir activer un suréchantillonnage `2x` ou `4x` sur l'étage clipper afin d'écrêter fortement des cymbales, charlestons et transitoires riches en aigus sans entendre d'artefacts métalliques ou inharmoniques dus au repliement spectral (aliasing), tout en gardant un mode `1x` sans latence pour l'enregistrement et les sessions existantes.

**Why this priority**: Le repliement spectral du clipper (jusqu'à −25 dB du fondamental à 7 kHz poussé de +6 dB en `Hard Clip` et −27 dB en `Soft Clip`) est le principal compromis de qualité audio identifié dans l'audit DSP (D4). Offrir `1x` / `2x` / `4x` résout ce problème à la demande sans pénaliser le tracking à latence nulle.

**Independent Test**: Peut être testé de façon autonome en envoyant une tonalité aiguë (par exemple 7 kHz à 48 kHz) poussée au-dessus du plafond dans les modes `Soft Clip` et `Hard Clip`, en mesurant le niveau total des composantes inharmoniques repliées en `1x`, `2x` et `4x`, et en vérifiant une réduction nette et progressive du repliement.

**Acceptance Scenarios**:

1. **Given** une nouvelle instance du plugin chargée avec les réglages par défaut, **When** un signal traverse le plugin, **Then** le suréchantillonnage du clipper est à `1x` (Off), la latence déclarée est de `0` échantillon et le signal de sortie est identique bit à bit au comportement antérieur du plugin.
2. **Given** le clipper est réglé sur `Soft Clip` ou `Hard Clip` et reçoit un signal riche en aigus dépassant nettement le plafond (`+6 dB`), **When** l'utilisateur passe le suréchantillonnage de `1x` à `2x` puis `4x`, **Then** le niveau des composantes inharmoniques repliées diminue nettement à `2x` et encore davantage à `4x` tout en préservant le caractère d'écrêtage de chaque courbe.
3. **Given** le clipper suréchantillonné (`2x` ou `4x`) écrête un signal dépassant le plafond configuré (y compris sur une crête inter-échantillon révélée par le suréchantillonnage), **When** l'écrêtage se produit, **Then** l'indicateur visuel de clipping (`[CLIP: ACTIVE]`) s'active normalement comme en mode `1x`.

---

### User Story 2 - Alignement de phase en mix parallèle, transparence en bypass et PDC du DAW (Priority: P1)

En tant qu'utilisateur mixant un bus batterie en compression parallèle (`Mix Dry/Wet` entre 1 % et 99 %) et faisant des comparaisons A/B rapides (`Bypass` global ou `Clipper Mode`), je veux que le chemin sec reste parfaitement aligné en temps et en phase avec le chemin traité lorsque le suréchantillonnage `2x` ou `4x` est actif, et que le DAW compense automatiquement le délai induit.

**Why this priority**: Omore Punch est conçu avant tout comme un compresseur parallèle de bus batterie. Sans compensation entière exacte du chemin sec et sans déclaration de latence au DAW, le mix parallèle produirait un filtrage en peigne dans l'aigu et le bus batterie serait décalé par rapport au reste du mix.

**Independent Test**: Peut être testé indépendamment en vérifiant la latence déclarée au DAW pour `1x`, `2x` et `4x`, en vérifiant la transparence bit-exacte retardée à `Mix = 0 %` et en `Bypass` établi, ainsi que la planéité de la réponse en fréquence à `Mix = 50 %` sans compression ni EQ sur un signal sous le seuil du clipper.

**Acceptance Scenarios**:

1. **Given** le suréchantillonnage est réglé sur `2x` ou `4x`, **When** le plugin fonctionne avec le `Mix Dry/Wet` à `50 %`, la compression inactive, l'EQ neutre et un signal sous le seuil de saturation du clipper, **Then** les chemins sec et traité s'additionnent en phase sans filtrage en peigne dans la bande utile.
2. **Given** le suréchantillonnage est réglé sur `2x` ou `4x`, **When** le `Mix Dry/Wet` est à `0 %` ou que le `Bypass` global est établi, **Then** la sortie est bit-identique au signal d'entrée sanitisé retardé exactement de la latence entière déclarée au DAW.
3. **Given** le suréchantillonnage est réglé sur `2x` ou `4x`, **When** l'utilisateur bascule `Clipper Mode` entre `Soft Clip`, `Hard Clip` et `Bypass` (mode clipper), **Then** la latence déclarée au DAW reste constante (aucun décrochage de compensation de délai) et la transition reste lissée sans clic.
4. **Given** le plugin passe de `1x` à `2x`, de `2x` à `4x` ou inversement, **When** le facteur change, **Then** la nouvelle latence exacte (en échantillons) est immédiatement communiquée au DAW hôte afin que la compensation automatique de délai (PDC) reste juste.

---

### User Story 3 - Contrôle intuitif dans l'interface, persistance DAW et rétrocompatibilité (Priority: P2)

En tant qu'utilisateur travaillant sur plusieurs sessions DAW (nouvelles et anciennes), je veux accéder directement au sélecteur de suréchantillonnage dans la section clipper de l'interface, voir immédiatement le facteur actif, et retrouver mes réglages sauvegardés sans casser mes projets antérieurs.

**Why this priority**: Le contrôle doit s'intégrer naturellement au flux de travail existant sans encombrer l'interface ni perturber les sessions déjà mixées avec des versions précédentes d'Omore Punch.

**Independent Test**: Peut être testé en ouvrant l'interface graphique pour vérifier la présence et la lisibilité du sélecteur `1x / 2x / 4x` dans la fenêtre standard sans débordement, en sauvegardant/rechargeant une session avec `2x` ou `4x` sélectionné, et en chargeant un état ou preset ancien ne contenant pas ce paramètre.

**Acceptance Scenarios**:

1. **Given** l'interface du plugin est ouverte à sa taille standard (`900x650`), **When** l'utilisateur consulte la section clipper (`2. OUTPUT CLIPPER & PARALLEL MIX`), **Then** un sélecteur en ASCII pur propose les choix `[1x]`, `[2x]` et `[4x]` clairement identifiés, avec mise en évidence du choix actif, sans débordement de mise en page.
2. **Given** l'utilisateur choisit `2x` ou `4x` dans l'interface ou depuis le DAW, **When** la session ou un preset est sauvegardé puis rechargé, **Then** le facteur de suréchantillonnage sélectionné est restauré à l'identique ainsi que la latence correspondante.
3. **Given** une session ou un preset créé avec une version antérieure d'Omore Punch (ne contenant pas le paramètre d'oversampling), **When** il est chargé dans cette version, **Then** le suréchantillonnage se positionne automatiquement à `1x` (Off) avec `0` échantillon de latence, sans altérer le rendu audio existant.

---

### Edge Cases

- **Changement de facteur (`1x <-> 2x <-> 4x`) en cours de lecture :** Le changement de facteur réinitialise les mémoires FIR du suréchantillonneur, conserve l'historique continu de la ligne à retard du chemin sec (`dry_delay`) et préchauffe instantanément les nouveaux registres FIR depuis l'historique pré-clipper en mode actif (évitant tout trou de silence de 31 à 39 échantillons en mode actif comme en `Bypass` global), réarme le préchauffage de sortie de bypass si la bascule intervient pendant cette fenêtre, met à jour la latence déclarée auprès du DAW hôte, et ne produit jamais de valeur non finie, de blocage ni de dépassement de la plage de sécurité.
- **Changement de fréquence d'échantillonnage du DAW (`44,1`, `48`, `88,2`, `96`, `192 kHz`) ou appel à une réinitialisation de transport :** Les mémoires du suréchantillonneur et de la ligne à retard sont vidées proprement (zéro résidu d'un segment précédent) et la latence déclarée reste cohérente avec le facteur actif.
- **Signaux anormaux (valeurs non finies, très faibles/dénormales ou crêtes extrêmes) en `2x` et `4x` :** Tous les états internes du suréchantillonneur et de la ligne à retard restent protégés contre les valeurs anormales et dénormales, et la sortie finale reste strictement bornée dans la plage de sécurité (`[-4.0, +4.0]`).
- **Dépassement naturel de reconstruction après décimation en `2x` / `4x` :** Lorsqu'un signal fortement écrêté en mode `2x` ou `4x` est filtré passe-bas avant décimation pour éliminer le repliement, la forme d'onde limitée en bande peut présenter un léger dépassement naturel des crêtes d'échantillons au-dessus du plafond nominal (phénomène de Gibbs inhérent à l'écrêtage limité en bande). Un second écrêtage dur après décimation n'est **pas** appliqué car il réintroduirait du repliement spectral ; en `1x` (défaut), le plafond strict échantillon par échantillon reste inchangé.
- **Interaction avec `Gain Match` en `2x` / `4x` :** La comparaison RMS entrée/sortie du `Gain Match` compare le signal sec aligné (retardé de la latence `L`) avec le signal de sortie afin de ne pas introduire de biais temporel entre la référence d'entrée et le signal traité.
- **Interaction avec le `Bypass` global actif :** Changer le facteur de suréchantillonnage pendant que le `Bypass` global est actif met à jour la latence déclarée et le retard du chemin sec de manière cohérente tout en maintenant la transparence bit-exacte retardée et une réduction de gain affichée à `0.0 dB`.
- **États corrompus ou inconnus au chargement DAW :** Toute valeur invalide ou hors plage fournie par un hôte pour le paramètre de suréchantillonnage est ramenée proprement à la valeur sûre par défaut (`1x`).

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Le plugin DOIT exposer un sélecteur de **suréchantillonnage du clipper** à trois positions discrètes : `1x` (Off), `2x` et `4x`.
- **FR-002**: La valeur par défaut du sélecteur de suréchantillonnage DOIT être `1x` (Off), garantissant `0` échantillon de latence et un comportement strictement identique aux versions antérieures pour les nouvelles instances comme pour les projets et presets existants.
- **FR-003**: Le suréchantillonnage (`2x` et `4x`) DOIT s'appliquer exclusivement à l'étage clipper de sortie (après la compression et l'égalisation, avant le mix parallèle et le `Gain Match`), afin de limiter le surcoût de calcul et de ne pas modifier le comportement du détecteur, des enveloppes ou de l'EQ.
- **FR-004**: En mode `2x` et `4x`, le suréchantillonnage DOIT être à phase linéaire et présenter une latence globale fixe, entière (en nombre d'échantillons à la fréquence d'échantillonnage de l'hôte) et dépendante uniquement du facteur choisi (`0` en `1x`, `L_2x > 0` en `2x`, `L_4x > 0` en `4x`).
- **FR-005**: Le chemin sec (`dry`), utilisé à la fois par le mix parallèle (`Mix Dry/Wet`), le `Bypass` global et la mesure d'entrée du `Gain Match`, DOIT être retardé exactement du même nombre entier d'échantillons que la latence du suréchantillonneur (`0` en `1x`, `L_2x` en `2x`, `L_4x` en `4x`).
- **FR-006**: Le plugin DOIT déclarer exactement cette latence courante (`0`, `L_2x` ou `L_4x`) au DAW hôte à l'initialisation et la mettre à jour dès que le facteur de suréchantillonnage change.
- **FR-007**: Lorsque le suréchantillonnage est réglé sur `2x` ou `4x`, la latence déclarée et le retard appliqué au chemin traité DOIVENT rester constants quelle que soit la position de `Clipper Mode` (`Soft Clip`, `Hard Clip` ou `Bypass`), y compris pendant les transitions lissées entre modes du clipper.
- **FR-008**: En mode `1x`, le clipper DOIT continuer à respecter strictement le plafond échantillon par échantillon (`<= Clip Ceiling`) en `Soft Clip` et `Hard Clip`, sans aucune latence ni étape de filtrage supplémentaire.
- **FR-009**: En mode `2x` et `4x`, les courbes `Soft Clip` et `Hard Clip` DOIVENT être évaluées dans le domaine suréchantillonné avec le plafond configuré (`Clip Ceiling`), et l'indicateur visuel de clipping (`[CLIP: ACTIVE]`) DOIT se déclencher dès qu'un échantillon suréchantillonné dépasse ce plafond lorsque l'écrêtage est actif (y compris pendant les transitions impliquant `Soft Clip` ou `Hard Clip`).
- **FR-010**: Le traitement suréchantillonné et la ligne à retard du chemin sec DOIVENT fonctionner en temps réel sans coupure ni décrochage audio, avec protection uniforme contre les valeurs non finies et les dénormaux, et avec une sortie finale toujours bornée dans la plage de sécurité (`[-4.0, +4.0]`).
- **FR-011**: Le paramètre de suréchantillonnage DOIT être exposé auprès du DAW hôte (persistant dans l'état de session et les presets) et sanitisé au chargement d'état (repli vers `1x` si absent ou invalide).
- **FR-012**: L'interface graphique DOIT afficher le sélecteur de suréchantillonnage dans la section `2. OUTPUT CLIPPER & PARALLEL MIX` en ASCII pur (libellé explicite, boutons `[1x]`, `[2x]`, `[4x]` avec indication claire du mode actif et affichage compact de la latence en échantillons), sans provoquer de débordement dans la fenêtre `900x650`.
- **FR-013**: Sur réinitialisation du moteur audio (redémarrage de transport ou changement de fréquence d'échantillonnage), toutes les mémoires internes du suréchantillonneur, de l'historique pré-clipper et de la ligne à retard sèche DOIVENT être remises à zéro proprement afin d'éliminer tout résidu audio ; sur changement de facteur de suréchantillonnage en cours de lecture, les mémoires FIR du suréchantillonneur sont réinitialisées et préchauffées depuis le flux courant (tandis que la ligne à retard sèche reste continue), sans trou de silence ni fuite d'état d'un segment précédent.

### Key Entities

- **Facteur de suréchantillonnage (`Oversampling`)** : Réglage discret à trois états (`1x`, `2x`, `4x`), par défaut `1x`, persistant dans les sessions et presets du DAW, déterminant le taux interne de l'étage clipper et la latence entière associée (`0`, `L_2x`, `L_4x`).
- **Chemin clipper suréchantillonné** : Étape de suréchantillonnage à phase linéaire (interpolation → écrêtage stéréo `Soft Clip` / `Hard Clip` / fondu de mode → décimation) opérant sur la paire stéréo en sortie d'EQ.
- **Ligne à retard d'alignement** : Mémoire tampon fixe à retard entier exact (`L` échantillons) synchronisant le chemin sec (`Mix Dry/Wet`, `Bypass` global, référence `Gain Match`) sur la latence du suréchantillonneur.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001 (Réduction mesurable du repliement spectral)** : Sur une tonalité sinusoïdale de `7 kHz` à `48 kHz` poussée `+6 dB` au-dessus d'un plafond à `0 dBFS` (compression inactive, EQ neutre, mix `100 %`), le niveau total des composantes inharmoniques repliées rapporté au fondamental atteint :
  - en `2x` : `<= −35 dB` en `Hard Clip` (gain `>= 10 dB` par rapport à `1x`) et `<= −42 dB` en `Soft Clip` (gain `>= 15 dB` par rapport à `1x`) ;
  - en `4x` : `<= −45 dB` en `Hard Clip` (gain `>= 20 dB` par rapport à `1x`) et `<= −67 dB` en `Soft Clip` (gain `>= 40 dB` par rapport à `1x`).
- **SC-002 (Latence nulle et identité bit à bit en `1x`)** : En mode `1x` (défaut), la latence déclarée est de `0` échantillon et la sortie audio est bit-identique au comportement antérieur sur les modes `Soft Clip`, `Hard Clip`, `Bypass` clipper, `Mix = 0 %`, `Mix = 50 %` et `Bypass` global.
- **SC-003 (Latence bornée, alignement de phase et transparence retardée en `2x` et `4x`)** : En `2x` et `4x`, la latence déclarée est un entier positif borné (`<= 2 ms` à `48 kHz`, soit `<= 96` échantillons) ; à `Mix = 0 %` et en `Bypass` global établi, la sortie est identique bit à bit à l'entrée sanitisée retardée exactement de cette latence (écart nul, `< −120 dBFS`) ; à `Mix = 50 %` avec compression inactive, EQ neutre et signal sous le seuil du clipper (`−12 dBFS`), la réponse en fréquence reste plate à `±0,2 dB` de `20 Hz` à `18 kHz` (à `48 kHz` et au-delà, et jusqu'à `16 kHz` à `44,1 kHz`).
- **SC-004 (Constance de latence, transitions propres et rétrocompatibilité)** : En `2x` et `4x`, basculer `Clipper Mode` entre `Soft Clip`, `Hard Clip` et `Bypass` conserve une latence strictement constante et des transitions lissées sans clic ; 100 % des états et presets existants sans clé d'oversampling se chargent proprement à `1x`.
- **SC-005 (Ergonomie UI et robustesse multi-fréquences)** : L'utilisateur peut basculer entre `1x`, `2x` et `4x` en un clic dans la section `2. OUTPUT CLIPPER & PARALLEL MIX` sans aucun débordement de la fenêtre `900x650`, et le moteur suréchantillonné reste numériquement stable (aucune valeur non finie, aucune dénormale résiduelle, sortie bornée dans `[-4.0, +4.0]`) sur l'ensemble des fréquences d'échantillonnage de `44,1` à `192 kHz`.

## Assumptions

- **Compromis latence / qualité en `2x` et `4x` :** La latence reste suffisamment faible (`<= 2 ms` à `48 kHz`) pour rester confortable en mixage dans Reaper grâce à la PDC automatique, tandis que `1x` demeure disponible à latence strictement nulle pour la prise de son et les sessions existantes.
- **Utilisation typique du changement de facteur :** Le facteur de suréchantillonnage est un choix de qualité de session (comme sur la majorité des clippers/limiteurs de bus), et non un paramètre destiné à être modulé rapidement en temps réel en automation : lors d'un changement de facteur en lecture, la priorité est la sécurité temps réel, la mise à jour exacte de la latence hôte et la réinitialisation propre des tampons plutôt qu'un fondu entre deux latences différentes (qui créerait un effet d'écho/peigne).
- **Couverture `Mix = 100 %` vs `< 100 %` et crêtes inter-échantillons :** Comme déjà documenté pour le clipper, le plafond s'applique au chemin traité avant le mix parallèle et avant le `Gain Match` ; en `2x` et `4x`, les filtres de décimation limitent le repliement au prix d'un léger dépassement naturel de reconstruction (Gibbs) sur les formes d'ondes très carrées, sans remettre en cause la protection globale de sécurité (`[-4.0, +4.0]`).
- **Portée de la fonctionnalité :** Les autres points de l'audit DSP (pente du filtre de sidechain D6, dynamique du `Gain Match` D7, documentation générale D8–D12) restent hors périmètre de cette spécification, même si la documentation utilisateur (`USER_GUIDE.md`) sera mise à jour pour présenter le nouveau contrôle `Oversampling` et son usage.
