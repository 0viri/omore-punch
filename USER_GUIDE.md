# Guide Utilisateur — Omore Punch (Reaper Linux & Windows)

## 1. Installation des Plugins
Copie les bundles générés depuis `target/bundled/` vers ton dossier de plugins Reaper :
- **Sous Debian 13 (Linux) :**
  - CLAP : `~/.clap/Omore Punch.clap`
  - VST3 : `~/.vst3/Omore Punch.vst3`
- **Sous Windows 11 :**
  - CLAP : `C:\Program Files\Common Files\CLAP\Omore Punch.clap`
  - VST3 : `C:\Program Files\Common Files\VST3\Omore Punch.vst3`

## 2. Réglage Rapide pour un Bus Batterie Metal / Rock
1. Insère **Omore Punch** sur ta piste dossier/bus `DRUM BUS` dans Reaper.
2. Clique sur le bouton **`[Punch 3ms / 80ms]`** pour verrouiller l'attaque de `3.0 ms` (laisse passer le "crack" de la caisse claire et le clic de la grosse caisse), le relâchement de `80.0 ms` (fait respirer le bus entre chaque coup) et repasser **`Release Mode`** sur **`[Manual]`** ; ou sélectionne un des 3 profils adaptatifs **`Release Mode`** (double étage style SSL) selon le morceau :
   - **`[Auto Tight]`** (`50 / 600 ms`) : récupération nerveuse sur les coups isolés et tenue maîtrisée lors des passages rapides (double pédale / blast beats).
   - **`[Auto Punch]`** (`80 / 800 ms`) : équilibre polyvalent pour batterie rock/metal dynamique avec sustain de cymbales et overheads naturels.
   - **`[Auto Glue]`** (`100 / 1200 ms`) : relâchement lent progressif pour coller le bus batterie sur les grooves plus ouverts.
   *(En mode Auto, le potentiomètre **`Release`** s'atténue visuellement avec la mention **`AUTO (...)`** pour indiquer qu'il est outrepassé, tout en restant éditable afin de pré-régler un retour vers **`[Manual]`**.)*
3. Clique sur le bouton **`[Snare Safe 200Hz]`** (ou règle **`SC HPF`** jusqu'à `200 Hz`, inspiré de la technique de Cristian Kohle) pour filtrer le grave uniquement dans le détecteur du compresseur (passe-haut 1er ordre à `6 dB/oct`) : l'énergie sous-grave et le kick (`50–63 Hz`, atténués de `10,5` à `12,3 dB` dans le détecteur) ne font plus pomper le bus sur les passages de double pédale, et le corps de la caisse claire (`150–200 Hz`) est allégé de `3` à `4,5 dB` dans la détection, tout en conservant `100 %` des graves dans le signal audio.
4. Vérifie que **`[Auto Makeup: ON]`** est activé (et ajuste **`Input Trim`** si tu veux pousser davantage le signal dans le chemin traité).
5. Abaisse progressivement le **`Threshold`** jusqu'à lire une réduction de gain (`GR`) comprise entre **`-4.0 dB` et `-8.0 dB`** sur les impacts de caisse claire dans la grande jauge jaune descendante de la section **`4. GAIN REDUCTION & STEREO BUS METERING`**.
6. Façonne le bus dans la section **`3. DRUM BUS EQ`** (placée dans le chemin traité, après le compresseur et juste avant le clipper) :
   - **`Low Cut`** (`20.0 Hz` à `160.0 Hz`, bypass en butée gauche `<= 20.5 Hz`) : nettoie l'infra-grave inutile sous la grosse caisse sans perturber le détecteur du compresseur *(voir la note sur le mix parallèle en section 4)*.
   - **`500Hz Cut`** (`0.0 dB` à `-12.0 dB`) : creuse le bas-médium "carton / boîte" autour de `500 Hz` (ex. `-2.0 dB` à `-4.0 dB`) pour ouvrir le kit.
   - **`High Shelf`** (`-6.0 dB` à `+12.0 dB` à `10 kHz`) : ajoute de l'air sur les cymbales et de l'attaque de baguette (ou calme un haut brillant en négatif) ; les crêtes générées par un boost sont rattrapées proprement par le Clipper en aval.
7. Sélectionne **`[Soft Clip]`** (ou **`[Hard Clip]`**) et règle **`Clip Ceiling`** sur **`-0.5 dB`** ou **`-1.0 dB`** pour raboter musicalement les transitoires résiduelles du chemin traité.
   - Choisis le facteur **`Oversampling`** dans la même section **`2. OUTPUT CLIPPER & PARALLEL MIX`** :
     - **`[1x]`** *(défaut, `Latency: 0 spl`)* : latence strictement nulle, idéal en prise de son / tracking et rétrocompatible avec les projets existants.
     - **`[2x]`** (`Latency: 31 spl`, ~`0,65 ms` à `48 kHz`) ou **`[4x]`** (`Latency: 39 spl`, ~`0,81 ms` à `48 kHz`) : suréchantillonnage FIR à phase linéaire limité à l'étage clipper, réduisant fortement le repliement spectral (aliasing) sur les cymbales, charlestons et transitoires très poussées. Le chemin sec (`Mix Dry/Wet`, `Bypass` et `Gain Match`) est retardé exactement du même nombre entier d'échantillons (aucun déphasage en mix parallèle) et la latence est déclarée automatiquement à Reaper (PDC).
     - *Note sur le plafond :* en `2x` / `4x`, le filtrage anti-repliement après décimation peut laisser apparaître un léger dépassement naturel des crêtes d'échantillons au-dessus du plafond nominal (phénomène de Gibbs d'un écrêtage limité en bande), afin de ne pas réintroduire d'aliasing. Voir aussi la section 4 concernant le mix parallèle, `Gain Match` et les crêtes inter-échantillons (`dBTP`).
8. Ajuste **`Mix Dry/Wet`** entre **`40 %` et `70 %`** pour doser la compression parallèle directement dans le plugin sans créer de piste auxiliaire supplémentaire.
9. Active ponctuellement **`[Gain Match: ON]`** puis bascule **`[BYPASS: OFF/ON]`** dans le bandeau supérieur pour comparer ton réglage à niveau perçu équivalent (A/B) sans biais de volume.

## 3. Contrôles de Précision
Chaque paramètre continu (compresseur, clipper, mix et les 3 bandes de **`3. DRUM BUS EQ`**) est présenté sous forme de **potentiomètre rotatif style SSL** disposant :
- d'un réglage fluide par **glisser vertical** à la souris sur le bouton rond (maintenir **`Shift`** pour un réglage 4x plus fin),
- d'un **double-clic** sur le bouton rond ou d'un clic sur **`Reset`** pour rétablir immédiatement sa valeur par défaut,
- de petits boutons compacts **`-`** et **`+`** sous chaque potentiomètre pour incrémenter ou décrémenter par pas exacts sans saut de souris,
- d'un bouton global **`[Reset Peak]`** remettant à zéro le compteur **`Max GR`** ainsi que le témoin **`[CLIP]`**.

## 4. Notes Pratiques & Comportement DSP
Ces précisions aident à tirer le meilleur du moteur DSP d'Omore Punch et à éviter toute surprise en mixage :

- **`Input Trim` agit uniquement sur le chemin traité (Drive) :** le signal sec (`Dry`) utilisé pour `Mix Dry/Wet`, `Bypass` et la référence `Gain Match` est prélevé **avant** `Input Trim`. À `Mix = 0 %`, `Input Trim` n'a donc aucun effet ; en mix parallèle intermédiaire (`1 %` à `99 %`), le monter pousse davantage le compresseur et le clipper tout en décalant l'équilibre entre branche sèche et branche traitée.
- **Pente du `SC HPF` (`6 dB/oct`) :** le filtre passe-haut interne du sidechain est un filtre RC du 1er ordre (`6 dB/oct`). À `200 Hz` (`[Snare Safe 200Hz]`), il réduit fortement la sensibilité au sous-grave et à la grosse caisse (`-12,3 dB` à `50 Hz`, `-10,5 dB` à `63 Hz`), mais atténue plus modérément la zone `150–200 Hz` (`-3` à `-4,5 dB`). Si le corps d'une caisse claire très grave déclenche encore trop la compression, monte `SC HPF` vers `220–250 Hz`.
- **Interaction de phase du `Low Cut` en mix parallèle :** la section **`3. DRUM BUS EQ`** se trouve dans le chemin traité. Lorsque `Low Cut` est actif (`> 20.5 Hz`) **et** que `Mix Dry/Wet` est intermédiaire (ex. `50 %`), la rotation de phase du passe-haut Butterworth `12 dB/oct` se combine avec le signal sec non filtré et peut creuser le grave autour de `0,55 × fc` (jusqu'à `-7,6 dB` sous le niveau d'entrée à `Mix = 50 %`, soit `-1,6 dB` sous le sec seul). Pour couper proprement l'infra-grave de tout le bus en mix parallèle, laisse `Low Cut` en bypass (`<= 20.5 Hz`) ou place un passe-haut en amont d'Omore Punch ; utilise plutôt `Low Cut` à `Mix = 100 %` ou pour alléger volontairement le bas de la branche parallèle.
- **Distorsion grave sur `Release` très court :** le compresseur utilise un détecteur crête rapide sans maintien (*hold*). Avec un relâchement manuel très court (`10–30 ms`) et un grave non filtré dans le sidechain, l'enveloppe ondule légèrement au rythme des basses fréquences, ajoutant une saturation harmonique impaire (jusqu'à `~7,6 %` THD à `40 Hz` à `10 ms`, contre `1,7 %` à `80 ms` et `0 %` avec `SC HPF` à `200 Hz`). C'est un comportement classique des compresseurs crête rapides : garde `Release >= 80 ms` (ou `Auto Punch` / `Auto Glue`) ou active `SC HPF` si tu veux un sous-grave parfaitement propre.
- **Portée réelle de `Clip Ceiling`, genou du `Soft Clip` et crêtes True Peak (`dBTP`) :**
  - `Clip Ceiling` borne exclusivement le **chemin traité**, avant `Mix Dry/Wet` et avant `Gain Match`. En mode `1x`, la limite est stricte échantillon par échantillon sur la branche traitée ; en `Soft Clip`, la saturation démarre progressivement `6 dB` sous le plafond (avec ~`-1,1 dB` d'atténuation au niveau nominal du plafond).
  - En mix parallèle (`Mix < 100 %`), avec `Gain Match` actif, ou sur des transitoires riches en aigus (crêtes inter-échantillons `dBTP` de `+1` à `+3 dB` en `1x`, ou léger dépassement naturel de Gibbs en `2x` / `4x`), la sortie finale peut dépasser `Clip Ceiling` voire `0 dBFS`. Omore Punch façonne les transitoires du bus batterie, mais **ne remplace pas un limiteur True Peak** sur le bus Master.
- **Usage recommandé de `Gain Match` :** `Gain Match` compare en continu la puissance RMS d'entrée et de sortie (fenêtre `400 ms`, lissage `150 ms`, gel sous `-60 dBFS`) et applique sa correction **après** le mix parallèle et le clipper. Il est pensé avant tout comme **outil de comparaison A/B rapide** sur une section homogène (ex. boucle de refrain). Sur un titre complet alternant passages faibles et passages forts, sa régulation continue tend à ré-élargir les écarts de macro-dynamique (stabilisation en `~2 s`, légère ondulation rythmique `~0,8 dB`) et peut pousser la sortie au-delà de `Clip Ceiling` / `0 dBFS`. Pour le mix final, une fois ton réglage validé en A/B, désactive `Gain Match` et cale le niveau au `Makeup` manuel (ou `Auto Makeup`), ou garde de la réserve sur le bus Master.
- **Réponse du `High Shelf` selon la fréquence d'échantillonnage :** le plateau haut à `10 kHz` repose sur un biquad RBJ (transformation bilinéaire). Sa pente est légèrement plus brillante près de Nyquist en `44,1 / 48 kHz` qu'en `96 / 192 kHz` (jusqu'à `+1,5 dB` d'écart vers `15 kHz` au boost maximal `+12 dB`, négligeable sur des corrections usuelles de `±2` à `±4 dB`).
