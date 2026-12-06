# Audit DSP et qualité audio — Omore Punch

- **Date :** 2026-11-29
- **Révision auditée :** `main` @ `80b4a3c` (version `0.4.1-dev`). La branche `docs/archive-audit-unsafe-ffi` (`b12de99`) n'ajoute qu'un fichier Markdown : le code est identique.
- **Nature :** audit en lecture seule. Aucun fichier du dépôt n'a été modifié. Les mesures ont tourné dans un crate jetable hors dépôt qui appelle directement `StereoPunchDsp::process_sample()`, et l'analyse spectrale dans un script numpy.
- **Périmètre :** moteur `StereoPunchDsp` (`src/lib.rs:135-988`), paramètres et lissage (`src/lib.rs:1108-1280`), boucle `process()` (`src/lib.rs:1642-1745`), confrontés aux specs `001`, `003`, `004`, `006`, `008` et à `USER_GUIDE.md`.

> Ce rapport ne contient que des constats. D1, D2, D3 et D5 sont des défauts audibles ou mesurables dans du code livré : leur correction passe par `/speckit-bug-assess` (section 7 de `GEMINI.md`). D4, D6 et D7 demandent une décision de conception. Les autres points relèvent de la documentation.
>
> **Suivi (2026-12-05) :** tous les constats ont été traités sur `main` — **D1** (PR #33, `e0c78c7`), **D2** (PR #34, `75f7574`), **D3** (PR #35, `7b3627c`), **D5** (PR #36, `5867bdb`), **D4** (PR #37, `92f80d7`) et **D6 à D12** (PR #38, `c01592e`, documentés dans `USER_GUIDE.md`). Le corps du rapport ci-dessous est conservé intact tel qu'audité sur `80b4a3c`.

---

## 1. Verdict

**Le cœur du compresseur est exact.**

- La courbe statique est juste au centième de dB.
- Les constantes de temps sont conformes au nominal de 44,1 à 192 kHz.
- Les profils d'auto-release respectent la spec 004.
- Les filtres RBJ sont correctement implémentés.
- Le mix parallèle est bit-exact à 0 % et sans latence.
- Le comportement est identique d'une fréquence d'échantillonnage à l'autre.

Les défauts se concentrent sur les transitions et la précision numérique :

- **D1 (élevé)** : ramener une bande d'EQ en position neutre pendant la lecture provoque un clic. Il atteint −6 dBFS sur une boucle de batterie quand le `Low Cut` revient à 20 Hz, que ce soit par le bouton `Reset`, un double-clic ou une automation.
- **D2 (moyen)** : `Auto Makeup` et `Clipper Mode` ne sont pas lissés. Leur basculement produit des clics de −14 à −34 dBFS.
- **D3 (moyen)** : en f32, le `Low Cut` ajoute un bruit d'arrondi grave. Avec le filtre à 21 Hz et une tonalité à −20 dBFS, le rapport signal/bruit tombe à 73 dB à 48 kHz et à 55 dB à 192 kHz.
- **D4 (moyen, conception)** : le clipper n'est pas suréchantillonné. Pour un 7 kHz écrêté de 6 dB, le repliement atteint −25 dB du fondamental en hard clip et −27 dB en soft clip.

S'y ajoutent trois points faibles (D5 à D7) et cinq informations (D8 à D12).

---

## 2. Méthode

| Contrôle | Résultat |
|---|---|
| Lecture de la chaîne DSP, des paramètres, du lissage et de `process()` | Sections 3 et 4 |
| `cargo test --workspace --release` | 49 + 2 tests verts |
| Banc de mesure hors dépôt : crate Rust lié à `omore-punch` par chemin, avec le `Cargo.lock` du dépôt et un build `--offline`. Il envoie des signaux synthétiques déterministes dans `StereoPunchDsp::process_sample()`. | Section 5 |
| Analyse numpy : FFT cohérentes, DTFT exacte des réponses impulsionnelles, références RBJ en f64 et prototypes analogiques, simulations f32 / f64 et suréchantillonnage idéal | Section 5 |

Le lissage `Linear(5 ms)` de nih-plug est émulé par des rampes linéaires de 240 échantillons à 48 kHz. Les paramètres booléens ou enum basculent instantanément, comme dans `process()` (`src/lib.rs:1654-1656`). Chaque transition est mesurée sur 8 phases de bascule, et le rapport retient le pire cas.

**Non réalisé :**

- **Écoute dans Reaper et batteries réelles** : la boucle de test est synthétique. Elle combine une grosse caisse à pitch descendant, une caisse claire tonale et bruitée, et un charleston en bruit différencié.
- **Windows** : le code n'utilise pas `mul_add` et rustc ne contracte pas les opérations flottantes. Les résultats devraient donc être identiques, mais ce n'est pas vérifié.
- **Coût CPU** : couvert par `AUDIT-TEMPS-REEL.md`.

---

## 3. Constats de conformité

| Élément | Mesure |
|---|---|
| Courbe statique (entrée continue, seuil −20 dB, ratios 2, 4 et 20, Auto Makeup) | Erreur de 0,000 dB sur 21 niveaux × 4 réglages. Genou dur, pente exacte. L'Auto Makeup vaut exactement `−thr × (1 − 1/R) × 0,35`, soit +5,25 dB à −20 dB et 4:1. |
| Attaque et release (échelons, 15 dB de GR) | Le temps à 63 % égale la valeur nominale à un échantillon près, de 1 à 100 ms en attaque et de 10 à 500 ms en release, à 44,1, 48, 96 et 192 kHz. L'attaque de 0,1 ms est quantifiée à la période d'échantillonnage. |
| Auto-release (spec 004, SC-001) | Après une salve de 400 ms, la récupération à 90 % est 9,5 à 11,4 fois plus lente qu'après une salve de 15 ms. L'ordre Tight > Punch > Glue est respecté (tableau 5.3). Résultats identiques à 192 kHz à 0,5 % près. |
| Changement de `Release Mode` pendant 10 dB de GR | Aucun clic : le résidu ne dépasse le régime établi que de 0,8 dB. |
| Filtre de sidechain | Conforme à sa formule à 0,01 dB près. La coupure à −3 dB est décalée de +1,3 % pour 200 Hz à 48 kHz. |
| EQ 3 bandes à 44,1 et 48 kHz | Écart entre l'implémentation f32 et RBJ en f64 ≤ 0,1 dB de 20 Hz à 20 kHz. Le `500Hz Cut` donne exactement −3, −6 et −12 dB à 500 Hz. |
| Mix parallèle | Bit-exact à 0 %, plat à 50 % sans EQ (0,0000 dB), aucune latence entre les deux chemins. |
| Couplage stéréo et cohérence entre fréquences d'échantillonnage | Sur la boucle aux réglages du guide, de 44,1 à 192 kHz : GR max de 7,36 à 7,37 dB, GR moyenne de 1,99 à 2,00 dB, RMS de sortie identique à 0,07 dB près. |
| Soft bypass (spec 008) | La rampe de 10 ms est propre : résidu de −63 dBFS, saut ≤ 1,4 × la pente du signal. Le retour de bypass est traité en D5. |
| Paramètres lissés (`Input Trim`, `Clip Ceiling`, `Mix Dry/Wet`) | Aucune discontinuité : le saut reste ≤ 2 × la pente naturelle du signal. |
| Courbe du soft clip | Impaire : pas de composante continue, harmoniques impaires seulement. Continue jusqu'à la dérivée seconde au genou (C2). |

---

## 4. Points relevés

### D1 — Élevé — Clic quand une bande d'EQ revient en position neutre

**Où :**

- `src/lib.rs:194-198` : `StereoBiquad::process_sample()` appelle `reset()` puis renvoie l'entrée sèche dès que `coeffs.bypass` est vrai.
- Seuils de bypass : `src/lib.rs:612` pour le `Low Cut` (≤ 20,5 Hz), `635` et `658` pour les deux autres bandes (|gain| < 1e-3 dB).

**Constat :** quand la valeur lissée d'une bande atteint sa position neutre, le filtre passe d'un coup de sa sortie filtrée à l'entrée sèche, et son état est remis à zéro. Le passage inverse, de neutre vers actif, est propre.

**Mesure (sinus 60 Hz à −6 dBFS, 48 kHz, pire cas sur 8 phases de bascule) :**

| Transition | Pic du résidu > 4 kHz (régime établi entre parenthèses) | Saut max rapporté à la pente du signal |
|---|---|---|
| `Low Cut` 80 → 20 Hz | −10,2 dBFS (−75,3) | ×188 |
| `Low Cut` 40 → 20 Hz | −14,4 dBFS (−79,5) | ×115 |
| `500Hz Cut` −6 → 0 dB, tonalité 500 Hz | −35,4 dBFS (−100,7) | ×1,6 |
| `500Hz Cut` −6 → 0 dB, tonalité 60 Hz | −40,3 dBFS (−105,4) | ×6,2 |
| `High Shelf` +6 → 0 dB, tonalité 10 kHz | −75,3 dBFS (−102,1) | ×1,4 |
| `Low Cut` 20 → 40 Hz, `500Hz Cut` 0 → −6 dB, `High Shelf` 0 → +6 dB | aucun clic | ≤ ×1,4 |

Sur la boucle de batterie (crête à −0,1 dBFS), sur 16 instants de bascule, la discontinuité maximale vaut :

| Transition | Discontinuité max |
|---|---|
| `Low Cut` 160 → 20 Hz | 0,51 (−5,9 dBFS) |
| `Low Cut` 80 → 20 Hz | 0,45 (−7,0 dBFS) |
| `Low Cut` 40 → 20 Hz | 0,26 (−11,7 dBFS) |
| `500Hz Cut` −6 → 0 dB | 0,025 (−31,9 dBFS) |
| `High Shelf` +6 → 0 dB | 0,001 (−60 dBFS) |

Même un déplacement du `Low Cut` de 21 à 20 Hz donne un saut de 0,09.

**Cause :**

- **`Low Cut`** : un Butterworth à 20,5 Hz déphase encore une composante à 60 Hz d'environ 29° (|1 − H| ≈ 0,5). Passer instantanément à l'entrée sèche crée une marche d'environ la moitié de l'amplitude du grave.
- **`500Hz Cut`** : à la fin de la rampe de 5 ms, le dernier gain vaut −0,025 dB, mais l'état DF2T porte encore le transitoire créé par la variation rapide des coefficients. La sortie s'écarte alors de l'entrée de 0,0231, alors qu'un filtre stationnaire à −0,025 dB ne s'en écarterait quasiment pas. Une simulation numpy de la même structure redonne exactement 0,0231, et 0,0003 avec une rampe de 100 ms. Le `reset()` jette ce transitoire d'un coup.

**Déclencheurs :** bouton `Reset` et double-clic (valeurs par défaut 20 Hz et 0 dB), glisser jusqu'en butée, automation. Le changement de preset pendant la lecture est probablement concerné aussi, mais n'a pas été mesuré.

**Référentiel et tests :**

- La spec 003 impose une sortie sans clic aux changements de paramètres (FR-009 : « click-free on parameter changes »).
- `test_eq_neutral_bypass_transparency` (`src/lib.rs:4524`) **impose le comportement fautif** : il exige une sortie bit-exacte et des états nuls dès le premier échantillon neutre. La correction devra assouplir ce test en « bit-exact une fois le fondu terminé ».
- Le critère de clic de `test_bypass_smooth_transition_no_clicks` (saut < 0,05, `src/lib.rs:7136`) laisserait passer le clic du `500Hz Cut`, qui vaut 0,024.

**Pistes :**

- **`500Hz Cut` et `High Shelf`** : à 0 dB, les coefficients RBJ donnent exactement l'identité (b = a). Il suffit de ne plus forcer un bypass avec `reset()` : le filtre reste continu et son état s'éteint naturellement.
- **`Low Cut`** : il n'existe pas de jeu de coefficients neutre. Il faut un fondu enchaîné du signal filtré vers le signal sec sur 10 à 20 ms, comme le soft bypass global, avant de couper le filtre. Autre option : prolonger la course du filtre sous 20 Hz avant ce fondu.
- **Filtre de sidechain** (`src/lib.rs:802`) : même mécanisme de bypass, mais l'effet est plus doux. Le saut de GR se fait à la vitesse d'attaque, avec un résidu de −58 dBFS.

**Test suggéré :** sur un sinus de 60 Hz à −6 dBFS et sur 8 phases de bascule, appliquer une rampe de 240 échantillons au `Low Cut` (80 → 20 Hz) puis au `500Hz Cut` (−6 → 0 dB). Exiger un saut max ≤ 1,5 × la pente maximale du sinus, soit 0,0039 à 48 kHz.

**Workflow :** `/speckit-bug-assess`, slug suggéré `eq-band-bypass-click`.

### D2 — Moyen — Clics au basculement d'`Auto Makeup` et de `Clipper Mode`

**Où :**

- `src/lib.rs:1654-1656` : les booléens et les enums sont lus une fois par bloc.
- `src/lib.rs:860-866` : le makeup est appliqué tel quel dans `comp_gain`.
- `src/lib.rs:878-896` : le `match` du clipper.

**Constat :** ces deux réglages changent le gain ou la courbe de transfert d'un échantillon à l'autre. À l'inverse, `Release Mode` et `Gain Match` sont continus.

**Mesure (sinus 60 Hz, pire cas sur 8 phases) :**

| Transition | Effet | Pic du résidu > 4 kHz (régime établi entre parenthèses) | Saut max rapporté à la pente |
|---|---|---|---|
| `Auto Makeup` OFF → ON (−20 dB, 4:1) | gain +5,25 dB | −25,1 dBFS (−89,4) | ×34 |
| `Auto Makeup` ON → OFF (−40 dB, 20:1) | gain −13,3 dB | −33,8 dBFS (−98,3) | ×12 |
| `Clipper Mode` Soft → Bypass, signal 6 dB au-dessus du plafond | courbe | −13,6 dBFS (−77,7) | ×64 |
| `Clipper Mode` Bypass → Hard, même signal | courbe | −13,6 dBFS | ×64 |
| `Clipper Mode` Soft → Hard | courbe | +3,8 dB au-dessus du plancher propre au hard clip | ×1,7 |

**Pistes :**

- Lisser `total_makeup_db` par une rampe ou un passe-bas d'un pôle de 10 à 20 ms, avec un coefficient précalculé pour respecter la règle 3.3.
- Au changement de mode du clipper, calculer les deux courbes pendant 5 à 10 ms et faire un fondu entre elles.

**Test suggéré :** basculer chacun des deux réglages sur une crête de sinus et exiger un saut ≤ 1,5 × la pente naturelle du signal.

**Workflow :** `/speckit-bug-assess`, slug suggéré `unsmoothed-makeup-clipper-switch`.

### D3 — Moyen — Précision f32 du `Low Cut` : bruit grave et coupure décalée à haute fréquence d'échantillonnage

**Où :**

- `src/lib.rs:140-205` : coefficients, état et calcul DF2T en f32.
- `src/lib.rs:611-630` : `calc_low_cut_coeffs()` calcule `cos` et `sin` en f32.

**Constat :** les pôles du passe-haut sont très proches de z = 1, avec un rapport fc/fs qui descend jusqu'à 1e-4. La quantité critique 1 + a1 + a2 vaut 4,7e-7 à 192 kHz pour 21 Hz, et sa valeur f32 est fausse de −11,6 % (−2,5 % à 40 Hz). Les erreurs d'arrondi de l'état sont injectées en amont des pôles et ressortent donc amplifiées dans le grave.

**Mesure :** rapport signal/bruit d'une tonalité de 1 kHz à −20 dBFS. Le bruit se situe surtout sous 100 Hz et croît avec le niveau du signal.

| fs | `Low Cut` off | `Low Cut` 21 Hz | 40 Hz | 160 Hz | `500Hz Cut` −12 dB | `High Shelf` +12 dB |
|---|---|---|---|---|---|---|
| 48 kHz | 152,3 dB | 72,8 dB | 81,3 dB | 98,7 dB | 109,2 dB | 139,1 dB |
| 96 kHz | 152,3 dB | 64,2 dB | 72,0 dB | 90,0 dB | 100,1 dB | 132,2 dB |
| 192 kHz | 152,3 dB | 54,6 dB | 63,0 dB | 80,9 dB | 91,5 dB | 124,3 dB |

- **Répartition du bruit** (48 kHz, 21 Hz, en dB sous la tonalité) : −76 sous 10 Hz, −76 de 10 à 30 Hz, −83 de 30 à 100 Hz, −99 de 100 à 200 Hz, −107 de 200 Hz à 1 kHz, −124 au-delà.
- **Coupure à 192 kHz** : pour le réglage 40 Hz, le point à −3 dB tombe à 38,5 Hz (−3,6 %), et l'atténuation à 20 Hz n'est que de −10,8 dB au lieu de −12,3 dB.

**Preuve du mécanisme :** simulée en numpy à 192 kHz et 21 Hz, la même structure donne 52,3 dB en f32 et 228 dB en f64.

**Pistes :**

- Passer les coefficients et l'état des biquads en f64, en calculant aussi `w0.cos()` en f64. Le coût est négligeable : 3 biquads × 2 canaux.
- Ou adopter une topologie SVF/TPT, bien conditionnée quand fc/fs est faible.

**Test suggéré :** à 192 kHz, avec le `Low Cut` à 21 Hz, une tonalité de 1 kHz à −20 dBFS doit garder un rapport signal/bruit ≥ 120 dB, et la coupure à −3 dB doit rester à ±0,5 % de sa valeur nominale.

**Référentiel :** spec 003, qui demande que l'EQ s'adapte à la fréquence d'échantillonnage sans dérive de réglage (« adapt accurately to the active sample rate without […] tuning drift »).

**Workflow :** `/speckit-bug-assess`, slug suggéré `low-cut-f32-precision`.

### D4 — Moyen (conception) — Repliement spectral du clipper, faute de suréchantillonnage

**Où :** `src/lib.rs:731-753` (`soft_clip_channel()`) et `878-896`. Les deux courbes sont appliquées à la fréquence de l'hôte.

**Constat :** les harmoniques qui dépassent Nyquist se replient en composantes inharmoniques. Le hard clip, continu à l'ordre 0 seulement, est le plus touché. Le soft clip l'est aussi dès que le signal dépasse franchement le plafond.

**Mesure (48 kHz, plafond 0 dBFS, repliement total en dB sous le fondamental, hard / soft) :**

| Tonalité | 3 dB au-dessus du plafond | 6 dB au-dessus | 12 dB au-dessus |
|---|---|---|---|
| 1 kHz | −51 / −86 | −47 / −76 | −41 / −55 |
| 3 kHz | −37 / −49 | −31 / −40 | −27 / −29 |
| 5 kHz | −29 / −40 | −25 / −27 | −15 / −16 |
| 7 kHz | −29 / −40 | −25 / −27 | −15 / −16 |
| 10 kHz | −18 / −18 | −13 / −14 | −9 / −9 |

- **Composantes sous le fondamental**, les plus audibles : un 7 kHz soft-clippé 3 dB au-dessus du plafond produit une raie à 998 Hz, à −40 dB.
- **À 96 kHz**, le repliement baisse de 5 à 20 dB sans disparaître : un 7 kHz à +6 dB reste à −30 dB en hard clip.
- **Simulation des mêmes courbes avec un filtre anti-repliement idéal** : sans suréchantillonnage, la simulation redonne exactement la mesure du plugin, ce qui valide le modèle. Pour un 7 kHz à +6 dB :

  | Facteur | ×1 (plugin) | ×2 | ×4 | ×8 |
  |---|---|---|---|---|
  | Hard clip | −25 dB | −38 dB | −50 dB | −63 dB |
  | Soft clip | −27 dB | −45 dB | −79 dB | −99 dB |

- **Crêtes inter-échantillons après écrêtage** (plafond 0 dBFS, 6 dB au-dessus) : +0,2 dBTP à 1 kHz, +1,4 dBTP à 5 kHz, +2,9 dBTP à 10 kHz. À 12 dB au-dessus, on atteint +3,9 dBTP.

**Pistes (décision de conception) :**

- **Suréchantillonnage ×2 ou ×4 limité au clipper.** La latence doit être déclarée à l'hôte et le chemin sec retardé d'autant : il reste bit-exact, mais décalé.
- **Antirepliement par primitive (ADAA d'ordre 1)** pour le hard clip et la courbe tanh. C'est moins coûteux, mais il introduit un demi-échantillon de retard à compenser.
- **Statu quo assumé** comme un « grain » sans suréchantillonnage, et documenté comme tel.

**Workflow :** nouvelle feature via `/speckit-specify`.

### D5 — Faible — Sortie du bypass : le compresseur repart sans réduction de gain

**Où :** `src/lib.rs:770-772`, qui appelle `reset_transient_processing_state()` (`src/lib.rs:439-449`) à chaque échantillon bypassé.

**Constat :** pendant le bypass, l'enveloppe est remise à zéro. Au retour, le chemin traité applique tout le makeup sans aucune réduction de gain, jusqu'à ce que l'attaque ait rattrapé. Il en résulte un sursaut de niveau d'autant plus long que l'attaque est lente.

**Mesure (sinus 60 Hz à −6 dBFS) :**

- **Réglages du guide** (attaque 3 ms) : +0,7 dB pendant quelques millisecondes, négligeable.
- **Attaque 30 ms, seuil −40 dB, 20:1, Auto Makeup** (+13,3 dB) : crête à −2,4 dBFS contre −22,7 dBFS en régime établi, soit +20 dB. L'excès reste supérieur à 3 dB pendant 90 ms.

**Référentiel :** spec 008, SC-002 (transition sans discontinuité brusque, achevée en moins de 20 ms). La rampe de 10 ms est propre, mais l'excès de niveau dure 90 ms.

**Pistes :** laisser tourner le détecteur et l'enveloppe pendant le bypass, alimentés par l'entrée. Ou figer l'enveloppe au lieu de la remettre à zéro. Dans les deux cas, les vu-mètres peuvent continuer à afficher 0 dB de GR (FR-008).

**Test suggéré :** au retour de bypass avec une attaque de 30 ms, la crête des 100 premières millisecondes ne dépasse pas de plus de 1 dB celle du régime établi.

**Workflow :** `/speckit-bug-assess`, slug suggéré `unbypass-gr-restart-burst`.

### D6 — Faible (conception) — `Snare Safe 200Hz` : un filtre de sidechain du 1er ordre

**Où :** `src/lib.rs:567-584` et `802-822`. Le filtre est un RC du 1er ordre, à 6 dB/octave.

**Mesure (réglage 200 Hz, 48 kHz) :**

| Fréquence | 50 Hz | 63 Hz | 100 Hz | 160 Hz | 200 Hz | 1 kHz |
|---|---|---|---|---|---|---|
| Atténuation mesurée | −12,3 dB | −10,5 dB | −7,0 dB | −4,1 dB | −3,1 dB | −0,3 dB |
| Butterworth du 2e ordre (référence) | −24,1 dB | −20,1 dB | −12,3 dB | −5,4 dB | −3,0 dB | 0,0 dB |

**Constat :**

- **Grosse caisse** : l'effet est réel. Une tonalité de 60 Hz à −6 dBFS passe de 10 dB à 2 dB de GR.
- **Caisse claire** : son corps fondamental, entre 150 et 200 Hz, n'est atténué que de 3 à 4,5 dB. `USER_GUIDE.md:19` et la spec 001 promettent davantage que ce que ce filtre fournit.
- **Discrétisation** : la forme RC décale la coupure de +1,3 % à 48 kHz et de +1,5 % à 44,1 kHz, ce qui est négligeable.

**Pistes :** proposer une pente de 12 dB/octave (biquad passe-haut sur le détecteur), ou aligner la documentation sur la pente réelle.

**Workflow :** décision de spec (`/speckit-clarify` sur la spec 001, ou `/speckit-specify`), ou simple correction de la documentation.

### D7 — Faible (conception) — Le `Gain Match` régule en continu et rétablit la macro-dynamique

**Où :** `src/lib.rs:912-949` (RMS sur 400 ms, lissage de 150 ms), constantes en `src/lib.rs:23-29`.

**Mesure :** boucle de batterie à 120 BPM, enchaînant une section forte, une section à −20 dB, puis une nouvelle section forte. L'écart entre sections vaut 20,0 dB en entrée.

| Réglage | Trim en section forte : moyenne (crête à crête) | Trim en section faible | Écart forte/faible en sortie, Gain Match OFF → ON |
|---|---|---|---|
| −20 dB, 4:1, mix 50 % | +0,8 dB (0,8 dB) | −2,0 dB | 17,1 → 20,0 dB |
| −20 dB, 4:1, mix 100 % | −0,1 dB (1,2 dB) | −4,8 dB | 15,2 → 20,0 dB |
| −30 dB, 8:1, mix 100 % | +2,6 dB (1,8 dB) | −8,0 dB | 9,3 → 20,1 dB |

**Constat :**

- **Ondulation** : le trim varie de 0,7 à 0,9 dB crête à crête à chaque temps.
- **Retour d'une section faible** : les 300 premières millisecondes de la section forte sortent 3,5 à 5,5 dB trop bas.
- **Passage à une section faible** : il faut 1,8 à 2,4 s pour se stabiliser à 1 dB près.
- **Dépassement de 0 dBFS** : le Gain Match est appliqué après le plafond du clipper. Au réglage le plus dur, la sortie atteint +1,9 dBFS et +5,7 dBTP.
- **Écart à la spec 006** : la mesure continue demandée par FR-002 est respectée. FR-004, qui demande d'éviter tout pompage, ne l'est qu'approximativement : à l'échelle de la demi-seconde, le Gain Match défait la compression.

**Pistes :** intégration longue (plusieurs secondes), ou fenêtrée et gatée à la manière du LUFS. Ou un mode « apprendre puis figer ». Ou une présentation explicite du Gain Match comme outil de comparaison A/B.

**Workflow :** `/speckit-clarify` sur la spec 006, puis feature ou fix selon la décision.

### D8 — Info — Mix parallèle : le `Low Cut` du chemin traité creuse le grave du mélange

**Où :** `src/lib.rs:872-874`, où l'EQ est placé dans le chemin traité comme l'impose la spec 003 (FR-002), et `897-910`.

**Mesure (mix 50 %) :**

- **Creux** : avec le `Low Cut` actif, la réponse descend à −7,6 dB vers 0,55 × fc, soit 89 Hz pour un réglage à 160 Hz et 44 Hz pour 80 Hz.
- **Ampleur** : c'est 1,6 dB sous le niveau du sec seul (−6,0 dB), et jusqu'à 4,2 dB sous une somme en phase.
- **Sur une grosse caisse** : avec le `Low Cut` à 160 Hz, un fondamental entre 60 et 100 Hz sort entre −7,1 et −7,5 dB. Le chemin traité retranche du grave au sec, au lieu de simplement ne pas en ajouter.
- **Autres bandes** : par rapport à une somme en phase, l'écart n'est que de −0,9 dB vers 9,3 kHz pour le `High Shelf` à +12 dB, et de −0,4 dB pour le `500Hz Cut` à −12 dB.

**Piste :** l'expliquer dans `USER_GUIDE.md`.

### D9 — Info — Distorsion grave due à l'ondulation de la GR

**Où :** `src/lib.rs:824-856`. Le détecteur suit la crête instantanée, sans maintien.

**Mesure :** sinus à −6 dBFS, environ 10 dB de GR, attaque 3 ms.

- **À 40 Hz** : THD de 7,6 % avec un release de 10 ms (ondulation de 2,7 dB), 1,7 % à 80 ms (réglage Punch), 0,35 % à 500 ms, et 2,5 % en Auto Tight.
- **À 1 kHz** : THD ≤ 0,3 %.
- **Nature** : harmoniques impaires uniquement, H3 en tête (tableau 5.4).

**Constat :** c'est un caractère connu des compresseurs crête rapides, pas un défaut.

**Piste :** un maintien (« hold ») optionnel de 10 à 20 ms, ou une mention dans le guide pour les releases courts sur la grosse caisse.

### D10 — Info — `Clip Ceiling` ne borne pas la sortie

**Où :** `src/lib.rs:731-753`, `897-910` et `951-960` ; `USER_GUIDE.md:26`.

**Constat :**

- **Portée** : le plafond ne s'applique qu'au chemin traité, à l'échantillon près. En mix < 100 %, le signal sec ajouté peut le dépasser. Le Gain Match, appliqué après, aussi, jusqu'au-delà de 0 dBFS (voir D7).
- **Crêtes inter-échantillons** : elles dépassent le plafond de 1 à 3 dB sur le contenu aigu (voir D4). Aux réglages du guide, la boucle synthétique donne −1,34 dBFS en crête d'échantillon mais +1,35 dBTP. Le charleston synthétique, très riche près de Nyquist, accentue cet écart.
- **Genou du soft clip** : la saturation commence 6 dB sous le plafond. Au niveau du plafond, le soft clip atténue de 1,1 dB avec 4,6 % de THD. À 3 dB sous le plafond, le THD est déjà de 0,6 %.

**Piste :** nuancer l'étape 7 du guide, qui promet de régler le plafond « sans faire saturer le convertisseur ou le bus Master ».

### D11 — Info — `Input Trim` n'agit que sur le chemin traité

**Où :** `src/lib.rs:755-756`, où le signal sec est l'entrée avant trim, puis `797-799` et `897-910`.

**Constat :** à mix 0 %, `Input Trim` est sans effet. En mix intermédiaire, il déplace l'équilibre entre sec et traité. C'est un comportement de « drive », d'ailleurs le nom donné dans le commentaire du code, mais ni le libellé ni `USER_GUIDE.md` ne l'indiquent.

**Piste :** renommer le contrôle ou documenter ce comportement.

### D12 — Info — Le `High Shelf` change de forme selon la fréquence d'échantillonnage

**Où :** `src/lib.rs:657-681`. Le shelf RBJ à 10 kHz est compressé près de Nyquist par la transformation bilinéaire.

**Mesure (+12 dB, à 15 kHz) :** +11,3 dB à 44,1 kHz, +11,0 dB à 48 kHz, +10,0 dB à 96 kHz et +9,8 dB à 192 kHz, contre +9,7 dB pour le prototype analogique. Un mix réalisé à 44,1 kHz est donc 1,5 dB plus brillant vers 15 kHz que le même à 192 kHz.

**Piste :** un shelf « matched » de type Vicanek, ou une mention dans la documentation.

---

## 5. Mesures détaillées

### 5.1 EQ — Fréquence de coupure du `Low Cut`

Point à −3 dB, en Hz, obtenu par DTFT exacte de la réponse impulsionnelle f32 :

| fs | 21 Hz | 40 Hz | 80 Hz | 160 Hz |
|---|---|---|---|---|
| 48 kHz | 20,96 (−0,18 %) | 40,12 (+0,30 %) | 80,02 (+0,03 %) | 159,98 (−0,01 %) |
| 96 kHz | 20,95 (−0,24 %) | 39,58 (−1,05 %) | 80,24 (+0,30 %) | 160,04 (+0,03 %) |
| 192 kHz | 21,09 (+0,45 %) | 38,54 (−3,65 %) | 79,16 (−1,05 %) | 160,48 (+0,30 %) |

### 5.2 EQ — `High Shelf` +12 dB

Gain mesuré / gain du prototype analogique, en dB :

| fs | 5 kHz | 10 kHz | 15 kHz | 20 kHz |
|---|---|---|---|---|
| 44,1 kHz | +0,52 / +0,90 | +6,00 / +6,00 | +11,26 / +9,69 | +12,00 / +11,10 |
| 48 kHz | +0,57 / +0,90 | +6,00 / +6,00 | +11,02 / +9,69 | +11,97 / +11,10 |
| 96 kHz | +0,81 / +0,90 | +6,00 / +6,00 | +10,01 / +9,69 | +11,43 / +11,10 |
| 192 kHz | +0,88 / +0,90 | +6,00 / +6,00 | +9,77 / +9,69 | +11,19 / +11,10 |

### 5.3 Auto-release — Temps de récupération

Récupération à 90 %, en ms, après une salve donnant 15 dB de GR (attaque 3 ms, 48 kHz) :

| Mode | Salve de 15 ms | 100 ms | 400 ms | 1000 ms |
|---|---|---|---|---|
| Manual 80 ms | 184 | 184 | 184 | 184 |
| Auto Tight | 115 | 869 | 1312 | 1378 |
| Auto Punch | 184 | 1160 | 1750 | 1839 |
| Auto Glue | 230 | 1742 | 2628 | 2761 |

### 5.4 Distorsion grave

THD en % d'un sinus à −6 dBFS, seuil −20 dB, 4:1, attaque 3 ms (environ 10 dB de GR) :

| Fréquence | Release 10 ms | 80 ms | 500 ms | Auto Tight | Auto Punch | Auto Glue | 80 ms + SC HPF 200 Hz |
|---|---|---|---|---|---|---|---|
| 40 Hz | 7,56 | 1,73 | 0,35 | 2,52 | 1,73 | 1,44 | 0,00 (aucune GR) |
| 60 Hz | 5,23 | 1,16 | 0,23 | 1,70 | 1,16 | 0,97 | 0,26 (2 dB de GR) |
| 100 Hz | 3,20 | 0,70 | 0,14 | 1,02 | 0,70 | 0,58 | 0,35 |
| 200 Hz | 1,61 | 0,35 | 0,07 | 0,51 | 0,35 | 0,29 | 0,27 |
| 1 kHz | 0,32 | 0,07 | 0,01 | 0,10 | 0,07 | 0,06 | 0,07 |

À 40 Hz, l'ondulation crête à crête de la GR vaut 2,70 dB (release 10 ms), 0,49 dB (80 ms) et 0,09 dB (500 ms).

### 5.5 Soft clip — Niveau et THD

Tonalité de 1 kHz, plafond à 0 dBFS :

| Niveau d'entrée par rapport au plafond | −6 dB | −3 dB | −1 dB | 0 dB | +3 dB | +6 dB | +12 dB |
|---|---|---|---|---|---|---|---|
| Sortie (dBFS) | −6,00 | −3,14 | −1,65 | −1,10 | −0,22 | −0,02 | 0,00 |
| THD | nul | −44,3 dB | −31,2 dB | −26,8 dB | −18,3 dB | −13,6 dB | −9,4 dB |

### 5.6 Seuil et cohérence entre fréquences d'échantillonnage (boucle de batterie, réglages du guide)

GR max sur les frappes selon le seuil :

| Seuil | −12 dB | −16 dB | −20 dB | −24 dB | −30 dB |
|---|---|---|---|---|---|
| GR max | 2,2 dB | 4,7 dB | 7,4 dB | 10,2 dB | 14,5 dB |

Le seuil de −20 dB correspond à la plage de 4 à 8 dB recommandée par le guide. C'est celui des deux premières lignes du tableau de D7 et du tableau ci-dessous.

| fs | GR max | GR moyenne | RMS de sortie (mix 100 %) | Crête d'échantillon |
|---|---|---|---|---|
| 44,1 kHz | 7,362 dB | 1,992 dB | −15,02 dBFS | −1,43 dBFS |
| 48 kHz | 7,369 dB | 1,989 dB | −15,01 dBFS | −1,34 dBFS |
| 96 kHz | 7,373 dB | 2,000 dB | −14,95 dBFS | −1,19 dBFS |
| 192 kHz | 7,372 dB | 2,003 dB | −14,98 dBFS | −1,17 dBFS |

---

## 6. Reproduction

Le banc ne fait pas partie du dépôt. Pour le reconstruire :

1. **Crate** : un binaire hors dépôt avec `omore-punch = { path = "<dépôt>" }`, le `Cargo.lock` du dépôt et `cargo build --release --offline`. Il appelle `StereoPunchDsp::new(sr)` puis `process_sample(l, r, &cfg)` échantillon par échantillon, et lit `env_gr_db` et `gain_match_db`.
2. **Configuration neutre de référence** : seuil 0 dB, ratio 1:1 (ni GR ni makeup), `Clipper Mode` Bypass, mix 100 %, EQ neutre. On n'active ensuite que l'étage étudié.
3. **Signaux** :
   - impulsion d'amplitude 0,25 sur 2^17 échantillons, pour les réponses de l'EQ ;
   - signal continu, pour la courbe statique et les échelons de temps ;
   - pour le clipper, sinus cohérents sur un bin FFT impair d'un bloc de 2^16 échantillons, afin que repliement et harmoniques ne se superposent jamais ;
   - pour les transitions, sinus de 60 Hz sur 1,5 s (un nombre entier de périodes), avec bascule sur 8 phases ;
   - boucle de batterie synthétique déterministe à 120 BPM, pour le Gain Match, la cohérence entre fréquences d'échantillonnage et les sauts de l'EQ.
4. **Métriques** :
   - transitions : pic du résidu au-dessus de 4 kHz, filtré par FFT sur tout le signal, et saut maximal divisé par la pente maximale du sinus ;
   - clics de l'EQ sur la batterie : |sortie − entrée| à l'échantillon qui précède le passage en bypass ;
   - repliement : puissance hors bins harmoniques, rapportée à celle du fondamental ;
   - crêtes vraies : suréchantillonnage ×8 par ajout de zéros dans le spectre.
5. **Lissage** : `Linear(5 ms)` est émulé par `v(n0 + k) = a + (b − a) · (k + 1) / 240`, la valeur cible `b` étant atteinte au 240e échantillon.

---

## 7. Synthèse pour la correction

| ID | Sévérité | Type | Workflow suggéré | Statut (`main`) |
|---|---|---|---|---|
| D1 | Élevé | Clic quand une bande d'EQ revient en neutre | `/speckit-bug-assess` → `/speckit-bug-fix` (`eq-band-bypass-click`) | Résolu — PR #33 (`e0c78c7`, `eq-band-bypass-click`) |
| D2 | Moyen | Clics de `Auto Makeup` et `Clipper Mode` | `/speckit-bug-assess` (`unsmoothed-makeup-clipper-switch`), groupable avec D1 | Résolu — PR #34 (`75f7574`, `unsmoothed-makeup-clipper-switch`) |
| D3 | Moyen | Précision f32 du `Low Cut` (bruit, coupure à 192 kHz) | `/speckit-bug-assess` (`low-cut-f32-precision`) | Résolu — PR #35 (`7b3627c`, `low-cut-f32-precision`) |
| D4 | Moyen (conception) | Repliement du clipper | Feature `/speckit-specify` (suréchantillonnage ou ADAA, latence) | Résolu — PR #37 (`92f80d7`, `010-clipper-oversampling`, FIR `1x`/`2x`/`4x` + PDC) |
| D5 | Faible | Sursaut de niveau en sortie de bypass | `/speckit-bug-assess` (`unbypass-gr-restart-burst`) | Résolu — PR #36 (`5867bdb`, `unbypass-gr-restart-burst`) |
| D6 | Faible (conception) | Pente du filtre de sidechain | `/speckit-clarify` (spec 001) ou documentation | Documenté (comportement `6 dB/oct` conservé) — PR #38 (`c01592e`, `USER_GUIDE.md`) |
| D7 | Faible (conception) | Gain Match en régulation continue | `/speckit-clarify` (spec 006) | Documenté (usage A/B + post-clipper) — PR #38 (`c01592e`, `USER_GUIDE.md`) |
| D8 | Info | Interaction de phase en mix parallèle | Documentation | Documenté — PR #38 (`c01592e`, `USER_GUIDE.md`) |
| D9 | Info | Distorsion grave à release court | Documentation ou option « hold » | Documenté — PR #38 (`c01592e`, `USER_GUIDE.md`) |
| D10 | Info | Portée réelle de `Clip Ceiling` | Documentation | Documenté — PR #38 (`c01592e`, `USER_GUIDE.md`) |
| D11 | Info | `Input Trim` limité au chemin traité | Documentation ou renommage | Documenté — PR #38 (`c01592e`, `USER_GUIDE.md`) |
| D12 | Info | Forme du `High Shelf` selon la fréquence d'échantillonnage | Documentation ou shelf « matched » | Documenté — PR #38 (`c01592e`, `USER_GUIDE.md`) |

La section 5 de `GEMINI.md` impose un test numérique pour chaque correctif DSP. Les « tests suggérés » de la section 4 donnent des seuils directement transposables dans `mod tests`.
