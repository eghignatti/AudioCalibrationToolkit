# Metodo di misura e correzione

Cosa fa ACT e perché. Il punto di partenza è RoomCurve, che resta disponibile come modo «come RoomCurve» per i
confronti. Le fonti sono in [riferimenti.md](riferimenti.md) e in fondo a questa pagina.

## Misura (`core::sweep`, `core::measure`)

- Sweep esponenziale di 3 s per cassa, in più punti intorno al posto d'ascolto, una cassa alla volta.
- **Deconvoluzione** con limite di banda dolce e a fase minima. Con il taglio netto a 18 Hz di RoomCurve un
  impulso ideale esce circa 0,2 dB basso fra 30 e 200 Hz.
- **Finestra:** 300 ms in alto; sotto 150–300 Hz si allunga (0,5–2 s) fin dove la coda incontra il rumore, perché
  un modo della stanza può durare di più e verrebbe letto più basso e più largo.
- **Rumore per frequenza:** il segnale/rumore si calcola banda per banda. Un numero solo inganna: il rumore di
  una stanza sta quasi tutto sotto 100 Hz.
- **Volume dell'uscita:** entra nella misura. Viene salvato con il punto; se cambia durante uno sweep la misura
  si ferma, se cambia fra due punti viene compensato.
- **Senza calibrazione del microfono:** niente aumenti sopra 8 kHz; la zona trovata da sola arriva a 16 kHz.
- In alternativa, rumore marrone con il microfono in movimento (`core::noise`): dà solo il modulo medio, senza
  ritardi né risposte all'impulso.

## EQ automatica (`core::autoeq`)

La curva da correggere è la media dei punti, smussata a 1/24 di ottava sotto 200 Hz e più larga salendo.

**Quanto pesa ogni frequenza:**
- meno dove i punti non sono d'accordo fra loro (la correzione reggerebbe solo in un punto);
- niente sotto 20 dB di segnale/rumore, tutto da 30 in su;
- i picchi il doppio dei buchi (si sentono di più); i buchi stretti un quinto, perché vengono da
  cancellazioni e riempirli spreca margine.

**Limiti:** aumento *totale* massimo (non per campana), taglio massimo per campana, Q fino a 20 sotto 120 Hz (la
larghezza di un modo), fino a 10 sotto 300 Hz, fino a 4 sopra.

**Ricerca:** scelta di una campana per volta, poi Levenberg-Marquardt su tutte insieme; ci si ferma quando una
campana in più non serve.

**Fase:** le campane sono a fase minima. Sui modi della stanza il taglio giusto accorcia anche la coda; restano i
residui se il taglio è più largo del modo, da cui la risoluzione fine e il Q alto nei bassi. La parte di fase non
minima della stanza non si corregge.

**Sinistra e destra** sono uguali sopra 300 Hz, se non si sceglie altro: EQ diverse in alto spostano l'immagine
stereo. Nei bassi ognuna ha le sue.

**Verifica «lascia fuori uno»:** la correzione si calcola senza un punto e si giudica su quello, a turno. È il
numero da guardare per dire se una modifica al metodo è un miglioramento.

## Curve obiettivo (`core::target`)

- **Piatta** (predefinita): piatta in stanza al posto d'ascolto.
- **Piatta sul suono diretto:** sotto 200 Hz uguale; sopra 500 Hz rende piatto il suono diretto (finestra di 8
  cicli) e lascia che la stanza faccia scendere la curva come deve. In campo vicino le due quasi coincidono.
- Le altre (musica, Harman, curva X, …) vengono da RoomCurve.

## Altri metodi

- **Come RoomCurve** (`core::peq`): copia fedele, per i confronti.
- **Drizza** (`core::drizza`): gemello di [Drizza](https://github.com/reaperiani/drizza), 16 bande fisse.

## Sub con DSP proprio (`core::subfit`)

Il caso: il sub riceve una copia del segnale delle casse attraverso un suo DSP, quindi ACT non può trattarlo a
parte. ACT calcola le regolazioni da mettere nel DSP (passa-basso, ritardo, guadagno, polarità) *prima* dell'EQ.

- Due giri negli stessi punti: solo casse, e solo sub con il DSP neutro. Poi un terzo con tutto acceso, su cui si
  calcola l'EQ.
- Le fasi dei due giri si riportano allo stesso istante (inizio dello sweep), poi la somma prevista è
  `casse + sub × filtri nuovi / filtri della misura`.
- Un sub da solo non ha un fronte netto: la sua finestra deve partire al più tardi dove parte quella delle casse
  (`act-engine analyze --t0-from`).
- Si cerca il minimo di: dispersione fra i punti, scarto dalla curva (i buchi pesano di più: l'EQ non li riempie)
  e cancellazione fra casse e sub. Sui migliori candidati si fa girare anche l'EQ.
- Il ritardo si può solo aggiungere al sub: se arriva già tardi ACT avvisa, e la soluzione è spostarlo.

## Voci aperte

1. **Verifica automatica:** misurare con la correzione accesa, confrontare con la previsione e ritoccare.
2. **Ritardi:** oggi vengono dal primo fronte dell'impulso, letto al campione. Una correlazione in banda con
   interpolazione sarebbe più ripetibile. L'orecchio sente spostamenti da circa 30 µs.
3. **Polarità assoluta** anche con due sole casse (il controllo attuale ne vuole almeno tre).
4. **Decadimento:** T60 per banda, Q massimo ricavato dal modo, equalizzazione modale, confronto prima e dopo.
5. **Export:** le campane di ACT seguono il filtro analogico fino in alto (Vicanek), quelle degli altri programmi
   no: con gli stessi parametri la curva cambia sopra 5 kHz circa. Vanno ricalcolati all'export.
6. **Scaffali** nella stessa forma delle campane.
7. **Sub:** verifica «lascia fuori uno» e peso del segnale/rumore in `subfit`; più sub insieme.
8. **FIR** a fase mista: il convolutore c'è già (`dsp::conv`), manca il progetto dei filtri.

## Altre fonti

**Misura**
- A. Novak, P. Lotton, L. Simon, "Synchronized Swept-Sine: Theory, Application, and
  Implementation", JAES 63(10), 2015. [AES](https://aes2.org/publications/elibrary-page/?id=18042);
  [testo libero (versione IEEE 2009)](https://hal.archives-ouvertes.fr/hal-02504286/file/2009_IEEE_NLswept.pdf).
- O. Kirkeby, P. A. Nelson, "Digital filter design for inversion problems in sound
  reproduction", JAES 47(7/8), 1999 (regolarizzazione dipendente dalla frequenza; non letto).
- E. Lundeby et al., "Uncertainties of measurements in room acoustics", Acustica 81, 1995
  (limite del rumore nella coda). Confronto di metodi: [Farina et al., ICA 2013](https://angelofarina.it/Public/papers/271-ICA2013.pdf).

**Robustezza nello spazio, medie, smussamento**
- P. Radlović, R. C. Williamson, R. A. Kennedy, "Equalization in an acoustic reverberant
  environment: robustness results", IEEE Trans. Speech Audio Proc. 8(3), 311–319, 2000.
  [ANU](https://researchportalplus.anu.edu.au/en/publications/equalization-in-an-acoustic-reverberant-environment-robustness-re/).
- S. J. Elliott, P. A. Nelson, "Multiple-point equalization in a room using adaptive digital
  filters", JAES 37(11), 1989 (non letto).
- S. Bharitkar, P. Hilmes, C. Kyriakakis, "Robustness of spatial averaging equalization
  methods: a statistical approach", [USC ICT](https://ict.usc.edu/pubs/Robustness%20of%20Spatial%20Averaging%20Equalization%20Methods-%20A%20Statistical%20Approach.pdf).
- P. Hatziantoniou, J. Mourjopoulos, "Generalized Fractional-Octave Smoothing of Audio and
  Acoustic Responses", JAES 48(4), 259–280, 2000. [AES](https://aes2.org/publications/elibrary-page/?id=12070).
- J. G. Tylka, B. B. Boren, E. Y. Choueiri, "A Generalized Method for Fractional-Octave
  Smoothing of Transfer Functions that Preserves Log-Frequency Symmetry", JAES 65(3), 2017.
  [Princeton](https://collaborate.princeton.edu/en/publications/a-generalized-method-for-fractional-octave-smoothing-of-transfer-/).
- Prova di EQ robusta su più punti con punti lasciati fuori (non revisionata):
  [GitHub ksj1999/room_eq_optimization](https://github.com/ksj1999/room_eq_optimization).

**Percezione e curve obiettivo**
- R. Bücklein, "The Audibility of Frequency Response Irregularities", JAES 29(3), 1981 (picchi
  più udibili dei buchi; dal riassunto).
- F. E. Toole, S. E. Olive, "The Modification of Timbre by Resonances", JAES 1988; S. Olive et
  al. sulle risonanze nei bassi, 1997. [AES](https://aes2.org/publications/elibrary-page/?id=5024).
- S. Olive et al., "The Subjective and Objective Evaluation of Room Correction Products", AES
  127ª Convention, paper 7960, 2009. [AES](https://www.aes.org/e-lib/browse.cfm?elib=15154);
  [riassunto dell'autore](https://seanolive.blogspot.com/2009/11/subjective-and-objective-evaluation-of.html).
  Preferite le correzioni con risposta più liscia ed estesa al posto principale; piatta in
  stanza non è la migliore; due prodotti su cinque non meglio o peggio di nessuna correzione.
- F. E. Toole, "The Measurement and Calibration of Sound Reproducing Systems", JAES 63(7/8),
  2015. [AES](https://aes2.org/publications/elibrary-page/?id=17839);
  [copia](https://linkwitzlab.com/Toole-Room%20calibration.pdf).
- B. Fazenda et al., "Subjective Preference of Modal Control Methods in Listening Rooms", JAES
  60(5), 338–349, 2012. [Salford](https://salford-repository.worktribe.com/output/1436840/subjective-preference-of-modal-control-methods-in-listening-rooms).
- S. Møller et al., "On the Audibility of All-Pass Phase in Electroacoustical Transfer
  Functions", JAES 55(3), 2007. [AAU](https://vbn.aau.dk/files/227876517/2007_M_ller_et_al_AES_Journal.pdf).
  Spostamento laterale dell'immagine udibile da ~35 µs di ritardo di gruppo in bassa frequenza.
- J. Liski, A. Mäkivirta, V. Välimäki, "Audibility of Loudspeaker Group Delay
  Characteristics", 2018. [Aalto](https://acris.aalto.fi/ws/portalfiles/portal/52513428/Audibility_of_Loudspeaker_Group_Delay_Characteristics_AAM.pdf).

**Ottimizzazione dei filtri**
- J. Ramos, J. J. López, "Filter design method for loudspeaker equalization based on IIR
  parametric filters", JAES 54(12), 2006 (non letto).
- H. Behrends et al., "Automatic Equalization Using Parametric IIR Filters", JAES 59(3), 2011.
  [AES](https://aes2.org/publications/elibrary-page/?id=15778).
- G. Vairetti et al., "An Automatic Design Procedure for Low-Order IIR Parametric Equalizers",
  JAES 66(11), 935–952, 2018. [AAU](https://vbn.aau.dk/en/publications/an-automatic-design-procedure-for-low-order-iir-parametric-equali).
- G. Pepe, L. Gabrielli, S. Squartini, L. Cattani, "Deep Optimization of Parametric IIR
  Filters for Audio Equalization", IEEE/ACM TASLP, 2022. [arXiv 2110.02077](https://arxiv.org/pdf/2110.02077).
- P. Aubert, AutoEQ (Rust, GPL): ottimizzatori con vincoli, errore asimmetrico, stanza a fase
  mista. [GitHub](https://github.com/pierreaubert/autoeq),
  [errori](https://docs.rs/crate/autoeq/0.4.36/source/src/loss.rs),
  [fase mista](https://docs.rs/crate/autoeq/latest/source/src/roomeq/mixed_phase.rs).

**Modi, fase mista, più sub**
- A. Mäkivirta, P. Antsalo, M. Karjalainen, V. Välimäki, "Modal Equalization of
  Loudspeaker-Room Responses at Low Frequencies", JAES 51(5), 324–343, 2003.
  [AES](https://aes2.org/publications/elibrary-page/?id=12226).
- S. T. Neely, J. B. Allen, "Invertibility of a room impulse response", JASA 66(1), 1979 (fase
  non minima; non letto). Ritardo di gruppo in eccesso:
  [REW, Minimum Phase](https://www.roomeqwizard.com/help/help/html/minimumphase.html).
- L.-J. Brännmark, A. Ahlén, "Spatially Robust Audio Compensation Based on SIMO Feedforward
  Control", IEEE Trans. Signal Proc. 57(5), 1689–1702, 2009; brevetto
  [US 8,194,885](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/8194885).
- T. Welti, A. Devantier, "Low-Frequency Optimization Using Multiple Subwoofers", JAES 54(5),
  347–364, 2006. [AES](https://aes2.org/publications/elibrary-page/?id=13680);
  [presentazione Harman](https://www.harman.com/Documents/multsubs.pdf).
- [Dirac Live Bass Control](https://www.dirac.com/live/bass-control/) (pratica commerciale).

**Lavori recenti**
- Brooks-Park et al., "Room compensation for loudspeaker reproduction using a supporting
  source", [arXiv 2604.12439](https://arxiv.org/abs/2604.12439).
- "A DDSP Framework for Adaptive Room Equalization", [arXiv 2606.22563](https://arxiv.org/pdf/2606.22563).
- Compensazione della stanza con criteri percettivi, [arXiv 2611.18103](https://arxiv.org/pdf/2611.18103).
