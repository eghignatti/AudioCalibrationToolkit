# Riferimenti

Fonti usate per ACT, con cosa significano per il programma. Raccolte con
ricerche online; dove il testo completo non era accessibile è indicato. RoomCurve
resta la base del porting, queste fonti servono a capire, verificare e
decidere le migliorie.

## Misura: sweep e deconvoluzione
- **A. Farina**, "Simultaneous measurement of impulse response and distortion with a
  swept-sine technique", AES 108ª Convention, preprint 5093, febbraio 2000.
  [AES e-library](https://aes2.org/publications/elibrary-page/?id=10211) (solo soci).
  Origine dello sweep esponenziale usato da RoomCurve e da ACT (`sweep::make_sweep`). Con lo
  sweep esponenziale le armoniche di distorsione cadono *prima* della risposta lineare: in
  futuro ACT può misurare anche la distorsione con la stessa misura.
- **S. Müller, P. Massarani**, "Transfer-Function Measurement with Sweeps", JAES 49(6),
  443–471, giugno 2001. [AES](https://aes2.org/publications/elibrary-page/?id=10189).
  Sweep meglio delle sequenze MLS per immunità a distorsione e variazioni nel tempo;
  pre-enfasi e sweep con spettro qualsiasi; deconvoluzione per divisione degli spettri con
  regolarizzazione, come `sweep::deconvolve`.
- CCRMA (Stanford), REALSIMPLE: [teoria](https://ccrma.stanford.edu/realsimple/imp_meas/Sine_Sweep_Measurement_Theory.html)
  e [procedura](https://ccrma.stanford.edu/realsimple/imp_meas/Sine_Sweep_Measurement_Procedure.html)
  della misura con sweep (introduzione libera).

## Misura a due canali (stile Smaart, per il live)
- **H. Herlufsen**, Brüel & Kjær Technical Review, analisi FFT a due canali (parte I):
  funzione di trasferimento da ingresso e uscita del sistema, coerenza come controllo di
  validità. [B&K](https://www.bksv.com/media/doc/bv0013.pdf).
- Brüel & Kjær, nota applicativa su un concerto (Grateful Dead): misura con la musica come
  segnale, media finché la coerenza è alta. [B&K](https://www.bksv.com/media/doc/BO0167.pdf).
- **B. McCarthy**, articolo su SVC: funzione di trasferimento come divisione (livello) e
  sottrazione (tempo, fase). [SVC Online](https://www.svconline.com/?p=47874).
- ProSoundWeb, "Analyze That: What FFT Measurement Actually Means": in Smaart la soglia di
  coerenza nasconde i dati inaffidabili per non usarli nell'EQ.
  [ProSoundWeb](https://www.prosoundweb.com/analyze-that-what-fft-measurement-actually-means/4/).
- Rational Acoustics (Smaart): curve obiettivo di spettro (in dB SPL) e di funzione di
  trasferimento (relative, file `.crv` con `Type: TF`, dalla 9.4), curve create da una
  traccia (dalla 9.5).
  [Curves vs traces](https://support.rationalacoustics.com/support/solutions/articles/150000189281-target-curves-vs-target-traces-),
  [file delle curve](https://support.rationalacoustics.com/support/solutions/articles/150000165955-how-to-create-and-import-target-curve-files).
- **B. McCarthy**, *Sound Systems: Design and Optimization*, 3ª ed., 2016: varianza
  spettrale minima, allineamento di sistemi; testo non consultato, solo l'indice.

## Correzione della stanza
- **S. Cecchi, A. Carini, S. Spors**, "Room Response Equalization—A Review", Applied
  Sciences 8(1):16, 2018, doi:10.3390/app8010016, accesso libero.
  [MDPI](https://www.mdpi.com/2076-3417/8/1/16).
  Correzione esatta possibile solo in un punto; la zona corretta è una frazione della
  lunghezza d'onda; i metodi a più punti allargano la zona. Giustifica le scelte di ACT:
  media su più punti, smussamento, finestra variabile (FDW), limiti alla correzione in alto.
- **S. Olive, T. Welti, E. McMullin**, "Listener Preferences for In-Room Loudspeaker and
  Headphone Target Responses", AES 135ª Convention, paper 8994, ottobre 2013.
  [AES](https://aes2.org/publications/elibrary-page/?id=17042) (solo soci).
  Partendo da casse corrette a una curva *piatta* in stanza, gli ascoltatori in media
  preferivano circa 2 dB in più di bassi e di alti, con forti differenze individuali. Per
  ACT: la curva di partenza è piatta (ascolto da mix/mastering), le altre restano a scelta.

## Curve obiettivo e riferimenti di ascolto
- **SMPTE ST 202:2010** / ISO 2969:2015, curva X per il cinema: piatta fino a 2 kHz, poi
  −3 dB/ottava nelle sale grandi.
  [SMPTE](https://pub.smpte.org/pub/st202/st0202-2010.pdf),
  [NFSA](https://www.nfsa.gov.au/preservation/preservation-glossary/x-curve).
  La variante −1,5 dB/ottava per sale piccole (presente in RoomCurve) non è verificata sul
  testo della norma.
- **EBU Tech 3276** e **ITU-R BS.2419**: tolleranze della risposta in sala d'ascolto per
  canale, rispetto alla media 200 Hz–4 kHz (BS.2419: 50 Hz–16 kHz).
  [EBU](https://tech-qual.ebu.ch/publications/tech3276),
  [ITU](https://www.itu.int/dms_pub/itu-r/opb/rep/R-REP-BS.2419-2018-PDF-E.pdf).
  Valori esatti della tolleranza da leggere nel documento (fig. 2 di Tech 3276).
- Live: nessuno standard. Pratica descritta su ProSoundWeb
  ([1](https://www.prosoundweb.com/tuning-optimizing-large-scale-concert-sound-systems/2/),
  [2](https://www.prosoundweb.com/tuning-optimizing-large-scale-concert-sound-systems/3/)):
  ±6 dB attorno all'obiettivo, scaffale bassi +4/+6 dB sotto ~125 Hz per la musica rock,
  calo dolce sopra ~8 kHz. [HouseCurve](https://housecurve.com/docs/tuning/target_curve):
  −1 dB/ottava è una pendenza comune per le curve "di casa".
- **Sonarworks SoundID Reference**: obiettivo piatto per il mix, modificabile; tre modi di
  filtro: latenza zero (fase non lineare), misto, fase lineare (20–50 ms di latenza e
  pre-ringing). [Sonarworks](https://support.sonarworks.com/hc/en-us/articles/360019220840).
  Per ACT: i biquad di oggi corrispondono al modo "latenza zero"; FIR a fase lineare o mista
  sono gli sviluppi previsti più avanti.

## Filtri
- **R. Bristow-Johnson**, "Audio EQ Cookbook": formule classiche (bilineari) di campana,
  scaffali, passa-alto/basso, notch. Sono quelle di `filters::Biquad::design` (tranne la
  campana, vedi sotto).
- **M. Vicanek**, "Matched Second Order Digital Filters", 2016.
  [PDF](https://www.vicanek.de/articles/BiquadFits.pdf). Poli dall'invarianza all'impulso,
  zeri scelti per far coincidere il modulo con il filtro analogico (anche a Nyquist): niente
  restringimento della campana verso Nyquist. È il metodo della campana "matched" di RoomCurve
  (`filters::matched_peak`). Nota del 2024 sugli scaffali con lo stesso principio
  ([PDF](https://www.vicanek.de/articles/2poleShelvingFits.pdf)): possibile miglioria per gli
  scaffali, che oggi sono bilineari e si deformano vicino a Nyquist.
- **S. J. Orfanidis**, "Digital Parametric Equalizer Design With Prescribed Nyquist-Frequency
  Gain", JAES 1997: soluzione precedente allo stesso problema (citata da Vicanek).
- **V. Välimäki, J. D. Reiss**, "All About Audio Equalization: Solutions and Frontiers",
  Applied Sciences 6(5):129, 2016, doi:10.3390/app6050129, accesso libero.
  [MDPI](https://www.mdpi.com/2076-3417/6/5/129). Rassegna di EQ parametrici, scaffali,
  EQ grafici, correzione di stanza e cuffie; codice sul sito SoundSoftware.
- **S. H. Linkwitz**, "Active Crossover Networks for Noncoincident Drivers", JAES 24(1),
  2–8, febbraio 1976. [AES](https://aes2.org/publications/elibrary-page/?id=2649).
  Origine dell'incrocio Linkwitz-Riley (due Butterworth in serie, idea di R. Riley): le due
  vie a −6 dB all'incrocio, somma piatta. Usato in `filters::lr4_*`.
  [Rane, primer LR](https://www.ranecommercial.com/legacy/pdf/ranenotes/Linkwitz_Riley_Crossovers_Primer.pdf).
- Precisione numerica dei biquad: con poli vicini al cerchio unitario (basse frequenze,
  scaffali, Q bassi) il rumore di arrotondamento cresce; in virgola mobile si preferisce la
  forma diretta trasposta.
  [Wikipedia](https://en.wikipedia.org/wiki/Digital_biquad_filter),
  [XMOS AN02004](https://www.xmos.com/documentation/XM-015057-AN/pdf/an02004_v1.1.0.pdf).
  Per `act-dsp`: stato e calcoli dei biquad in f64 (come il motore C# di RoomCurve).

## Livelli sonori (live)
- **DPCM 215/1999** (Italia, locali di pubblico spettacolo): 102 dB(A) LASmax e 95 dB(A)
  LAeq. [Normattiva](https://www.normattiva.it/eli/id/1999/07/02/099G0206/ORIGINAL),
  [linee guida ISPRA](https://www.isprambiente.gov.it/contentfiles/00003500/3530-manuali-2001-05.pdf).
  Il D.Lgs. 195/2006 ha aggiunto limiti di esposizione e picchi in ponderazione C
  ([CNR](https://openportal.isti.cnr.it/data/2016/354782/2016_354782.postprint.pdf)).
  Utile per un futuro registro dei livelli.

## Formati di altri programmi
- **Open Sound Meter** (P. Smokotnin), analizzatore FFT a due canali per l'allineamento di
  impianti, GPL-3.0: [github.com/psmokotnin/osm](https://github.com/psmokotnin/osm).
  Formati letti da `import` ricavati dai sorgenti: `src/source/stored.cpp` (misura salvata in
  JSON, export txt/csv/frd/WAV, calibrazione a 1/12 di ottava con coerenza > 0,97),
  `src/sourcelist.cpp` (progetto), `src/abstract/data.cpp` (modulo lineare, dB = 20·log10).
  Riferimento anche per le funzioni live (funzione di trasferimento, coerenza, ritardo).
  Manuale 1.0.5: [PDF](https://electronics.koncon.nl/wp-content/uploads/2021/10/Manual-OpensoundMeter.pdf).
- **REW** (J. Mulcahy): menu File, export in testo e WAV
  ([guida](https://www.roomeqwizard.com/help/help/html/file.html),
  [import](https://www.roomeqwizard.com/help/help/html/dataimport.html)). WAV della risposta
  all'impulso in PCM 16/24/32 bit o float 32, normalizzato o no, con t = 0 a un campione
  scelto. API HTTP locale (porta 4735, specifica OpenAPI) per un'eventuale integrazione
  ([API](https://www.roomeqwizard.com/help/help/html/api.html)). Il `.mdat` non è documentato.

## Allineamento: livelli, ritardi, sub, incroci, polarità
- **ISO 3382-1:2009**, allegato A: l'inizio della risposta all'impulso è dove il segnale esce
  dal rumore restando ~20 dB sotto il picco. ACT (come RoomCurve) usa il 20% del picco (−14 dB)
  nei 10 ms prima: più robusto col rumore, adatto all'allineamento più che agli indici
  acustici. Nota pratica (Odeon, [ISRA 2013](https://odeon.dk/pdf/ISRA2013_Paper_The_ISO_3382_parameters_Can_we_simulate_them_Can_we_measure_them.pdf)):
  l'arrivo del suono diretto stimato da una misura è incerto.
- **Picco contro fase all'incrocio** (Smaart, McCarthy): l'allineamento sul picco
  dell'impulso va bene fra casse simili; fra sub e casse conta la fase nella zona
  d'incrocio (ritardo di gruppo dei bassi) e il risultato va controllato sulla somma
  ([trascrizione ProSoundWeb](https://www.prosoundweb.com/transcript-smaart-impulse-phase-measurement/),
  [J. Anderson, filtro nel delay finder di Smaart](https://www.goodreads.com/author_blog_posts/18614525-smaart-beta-will-the-new-filter-control-in-the-delay-finder-help-with-y?tab=book)).
  Per ACT: ritardi delle casse principali dall'arrivo, sub cercato sulla somma fra xo/2 e
  2·xo (come lo strumento di allineamento di REW e alignSub di RoomCurve).
- **T. Welti, A. Devantier, "Low-Frequency Optimization Using Multiple Subwoofers"**, JAES
  54(5), 347–364, 2006 ([PDF Harman](https://www.harman.com/Documents/multsubs.pdf)): misura
  la variazione fra i posti dei bassi e la riduce con più sub prima dell'EQ. Per ACT: criterio
  "dispersione fra i posti" usato in `align_sub_multi` e `xo_score`, e base per `bassSupport`
  (più sub) quando servirà.
- **Polarità**: segno della prima oscillazione forte nella banda del woofer (100–400 Hz).
  Serve una maggioranza (≥3 casse); con due casse si può solo dire che sono diverse. La
  polarità assoluta si giudica solo con una catena di riferimento nota.

## DSP in tempo reale (`crates/dsp`)
Scelte guidate da qualità e precisione più che dalla latenza.
- **Struttura dei biquad**: J. O. Smith, *Introduction to Digital Filters* (forme diretta
  I/II e trasposte); J. Dattorro, "The Implementation of Recursive Digital Filters for
  High-Fidelity Audio", JAES 36(11), 851–878, 1988 (rumore e limiti delle forme dirette,
  a virgola fissa). CamillaDSP ([HEnquist/camilladsp](https://github.com/HEnquist/camilladsp),
  GPL-3.0): TDF-II in `f64`, subnormali azzerati a fine blocco, coefficienti cambiati senza
  toccare lo stato. Per ACT: TDF-II `f64` come CamillaDSP. Con l'interpolazione dei
  coefficienti le forme dirette possono diventare instabili (la forma TPT/SVF di Zavalishin,
  *The Art of VA Filter Design*, e di A. Simper/Cytomic regge la modulazione): ACT non
  interpola, ma fa la dissolvenza fra due catene complete.
- **Cambio di configurazione senza click**: la nuova catena gira a vuoto finché filtri e
  ritardi sono a regime (tempo dai poli: −60 dB), poi una dissolvenza a coseno di 50 ms.
  È la tecnica dei convolutori a partizioni (Wefers 2015, cap. sul cambio dei filtri) estesa a
  tutta la catena.
- **Ritardo frazionario**: T. I. Laakso, V. Välimäki, M. Karjalainen, U. K. Laine, "Splitting
  the Unit Delay", IEEE Signal Processing Magazine 13(1), 30–60, 1996: passa-tutto di Thiran
  (modulo piatto, ritardo di gruppo massimamente piatto in continua). Ordine 2 con D fra 1,1 e
  2,1, come CamillaDSP. Per ACT: 2 campioni fissi in più su ogni canale, ritardi con la
  frazione di campione (a 48 kHz un campione = 7 mm di distanza).
- **Convoluzione a partizioni**: F. Wefers, *Partitioned Convolution Algorithms for Real-Time
  Auralization*, Logos 2015; F. Wefers, M. Vorländer, "Optimal filter partitions for real-time
  FIR filtering using uniformly-partitioned FFT-based convolution in the frequency-domain",
  DAFx 2011. Uniforme overlap-save con linea di ritardo in frequenza (UPOLS), come CamillaDSP e
  BruteFIR. Le partizioni non uniformi (zita-convolver, Gardner 1995, "Efficient convolution
  without input-output delay", JAES 43(3)) servono solo se la latenza conta: per ora no.
- **Picco vero**: ITU-R BS.1770-5, allegato 2 (sovracampionamento ×4, filtro polifase di 48
  prese a 48 kHz). ACT usa un sinc con finestra di Kaiser (β 8, 48 prese per fase)
  calcolato per qualsiasi frequenza. Misurato (prova con rumore bianco 15 dB sopra la soglia,
  riferimento ×4 con 64 prese per fase): con 16 prese il picco vero usciva 1,4 dB sopra la
  soglia, con 48 circa 0,2 dB. Il contenuto vicino a Nyquist resta il caso difficile per
  qualsiasi misuratore ×4 (BS.1770 indica fino a ~0,7 dB di sottostima per toni a fs/2).
- **Limitatore**: D. Giannoulis, M. Massberg, J. D. Reiss, "Digital Dynamic Range Compressor
  Design — A Tutorial and Analysis", JAES 60(6), 399–408, 2012 (rivelatori, rilascio,
  ginocchio; servirà anche per il compressore). Look-ahead con minimo mobile e media mobile
  della stessa lunghezza: il guadagno non supera mai quello richiesto (schema dei limitatori
  "brickwall" a picco vero). Riferimento d'ascolto e misura: x42-dpl (R. Gareus, GPL), LSP
  Limiter.
- **Margine contro la saturazione**: da RoomCurve (`headroomDb`): livello + EQ + FIR delle
  casse principali, a passi di 0,5 dB, al più 6 dB.
- Da fare: compressore (Giannoulis 2012), volume costante con loudness EBU R128 / ITU-R
  BS.1770 (come l'autogain di EasyEffects, che usa libebur128), dither quando l'uscita è a
  16 bit (S. P. Lipshitz, R. A. Wannamaker, J. Vanderkooy, "Quantization and Dither: A
  Theoretical Survey", JAES 40(5), 355–375, 1992; TPDF).
