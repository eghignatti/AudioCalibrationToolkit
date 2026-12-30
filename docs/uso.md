# ACT – come si usa

*[Read in English](usage.md)*

## Avvio

```
act-audio
```

Oppure dal menu, «ACT – Audio Calibration Toolkit». Installazione e compilazione: [README](../README.it.md).
`act-audio` cerca `act-engine` nella sua stessa cartella (oppure `ACT_ENGINE=percorso`).

Nella finestra restano valori, stati e avvisi; le spiegazioni compaiono fermando il mouse su un comando o sul
segno «i» accanto a un titolo, anche se il comando è spento (e allora dicono perché). I pulsanti con
l'altoparlante fanno suonare le casse. I colori seguono il tema chiaro o scuro del sistema.

In alto: il menu del progetto (il suo nome), «Salva», le schede e, a destra, cosa sta suonando e dove, e
la lingua. Di partenza segue il sistema: italiano se il sistema è in italiano, altrimenti inglese. La riga di
comando fa lo stesso, o la prende da `ACT_LANG=it|en`.

## Progetti

Un progetto è un file `.actk` per impianto, salvato dove vuoi: dentro ci sono le impostazioni
dell'impianto (uscita, canali, microfono, livello), la calibrazione del microfono (copiata dentro),
i punti misurati con le registrazioni originali (per poterli rianalizzare quando il metodo
migliora), e le **varianti** della correzione, ognuna con le sue scelte, il profilo calcolato, la
verifica "lascia fuori uno" e la misura di verifica. Riaprendo il file ritrovi tutto.

- Clic sul nome del progetto, in alto a sinistra: «Nuovo», «Apri…», «Recenti», «Salva come…», «Importa
  misure…». Accanto, «Salva»: colorato quando ci sono modifiche non salvate (lo dice anche il pallino nel
  titolo della finestra); chiudendo o cambiando progetto ACT chiede
  se salvarle. All'avvio si riapre l'ultimo progetto.
- «Importa misure…»: progetto nuovo da una cartella di `act-engine measure --save` (p1, p2, …).
- Il file è un archivio ZIP (JSON e WAV): si apre anche con un programma qualsiasi. Circa 2 MB per
  punto. Un progetto fatto in una lingua si apre anche nell'altra; i nomi delle varianti restano quelli di quando
  sono nate.
- Se ACT si chiude male, alla riapertura propone di recuperare il progetto non salvato.

Fuori dal progetto restano solo, in `~/.config/audio-calibration-toolkit/` (nome per esteso perché
`act` è anche un altro programma che usa `~/.config/act/`):
- `impostazioni.json`: file recenti, ultime cartelle usate, lingua;
- `uscite/<uscita>.json`: il profilo che l'engine applica a quell'uscita (serve anche a GUI chiusa).

Mentre è aperto, il progetto vive in una copia di lavoro in `~/.cache/audio-calibration-toolkit/aperti/`,
tolta alla chiusura. In Flatpak le stesse cartelle stanno dentro `~/.var/app/<id>/`. Per le prove:
`ACT_CONFIG`, `ACT_WORK` (copie di lavoro) e `ACT_RUN` (stato del servizio), ognuna `=cartella`.

## 1 · Misura

A sinistra l'impianto e i punti, a destra le risposte misurate.

- «Uscita»: il dispositivo delle casse (non quello di ACT). «Canali»: FL e FR per un 2.0. La freccia
  circolare accanto a «Impianto» rilegge i dispositivi.
- «Microfono» e suo «Ingresso»; «Calibrazione»: file facoltativo (senza: niente aumenti sopra
  8 kHz, correzione fino a 16 kHz).
- «Livello» dello sweep: si parte da −20 dBFS e si alza il volume delle casse finché il rapporto
  segnale/rumore (S/R, accanto a ogni punto) supera 40–50 dB. Poi il volume non si tocca più. Un punto con
  segnale debole o assente ha un avviso.
- «Punti»: 9 nella disposizione suggerita (mouse sul segno «i» accanto a «Punti»). «Misura»/«Rifai» per un
  punto (il prossimo da misurare è colorato); l'altoparlante con «»» a destra misura di seguito da lì
  all'ultimo, con la «Pausa» per spostare il microfono (due note = sposta, tre note = finito).

Tipo di misura (in alto a sinistra):
- «Sweep nei punti» (standard): quella sopra. Dà risposte all'impulso, ritardi, dispersione fra
  i punti e la verifica «lascia fuori uno».
- «Rumore in movimento» (come Drizza): ogni cassa suona rumore marrone per la «Durata» scelta
  (15 secondi predefiniti), una alla volta; intanto si muove piano il microfono nella zona
  d'ascolto, all'altezza delle orecchie (circa mezzo metro intorno alla testa, avanti e indietro,
  destra e sinistra, un po' su e giù). Tre note alla fine. Il risultato è la media sul percorso,
  in una misura sola (nel progetto in `rumore/`). Niente ritardi, polarità, curva sul suono
  diretto, verifica «lascia fuori uno». Il grafico la confronta con la media dei punti con lo
  sweep, se ci sono.

Nei grafici la legenda sta sopra le curve: clic su una voce la nasconde o la mostra, Alt+clic lascia solo quella.

Le due misure possono stare nello stesso progetto: ogni variante sceglie quale usare («Misure»
nella scheda Correzione), così si confrontano anche in ascolto.

## 2 · Correzione

Metodo dell'EQ (tendina «EQ»):
- «ACT» (predefinito): campane libere ottimizzate insieme, pesi dalla dispersione fra i punti.
- «come RoomCurve»: l'autoPEQ di RoomCurve, per i confronti.
- «Drizza»: gemello di [Drizza](https://github.com/reaperiani/drizza) (di reaperiani, licenza MIT,
  portato con il suo accordo). 16 campane fisse da 25 Hz a 18 kHz (Q 2,26), ognuna porta la sua
  banda verso la media delle bande; «Quantità» come l'Amount del plugin (100 % = circa il 30 %
  della correzione, 150 % = intera); guadagno automatico contro la saturazione; niente livelli né
  ritardi fra le casse. «Un profilo per cassa» = Dual Mono, «un profilo per tutte» = Stereo
  Linked. Le misure sono quelle di ACT (sweep nei punti) al posto del rumore marrone col
  microfono in movimento: in media danno la stessa cosa.

Partenza: curva piatta, EQ di ACT, intensità normale, 16 bande, L e R uguali sopra 300 Hz, zona
35 Hz–17 kHz. «Bande» è il numero massimo di campane per canale (il calcolo si ferma prima se
un'altra non serve; con L e R uguali sopra una frequenza le campane comuni contano nel totale). La
zona scelta a mano vale anche senza calibrazione del microfono (senza spunta, «auto», la trova il calcolo,
al massimo 16 kHz senza calibrazione); senza calibrazione niente aumenti sopra 8 kHz.

Prima di calcolare il grafico è un'anteprima: misura (media dei punti), curva obiettivo e due linee
tratteggiate ai limiti della zona, aggiornate mentre si cambiano curva e zona. Dopo «Calcola»
compaiono correzione, risposta prevista e campane. Cambiando le scelte di una variante calcolata si
torna all'anteprima delle scelte nuove, finché non si calcola.

Varianti: in alto le scelte, «Calcola» crea una variante nuova con quelle scelte e il nome composto
dalle scelte (es. «ACT-piatta-normale-16 bande-LR uguali sopra 300 35-17k», «… zona auto» senza zona a mano);
se una variante con le stesse scelte c'è già, ricalcola quella. Il popup di «Calcola» dice cosa
farà. L'elenco delle varianti sta a sinistra del grafico: clic per vederla (le scelte in alto
diventano le sue, da cui partire per la prossima), doppio clic per metterla in ascolto, tasto
destro per rinominarla (Invio conferma, Esc annulla), cestino per eliminarla (chiede conferma). Sotto il nome, la verifica se è stata fatta.
«Importa da EasyEffects…» crea una variante dall'equalizzatore di un preset di EasyEffects
(`~/.local/share/easyeffects/output/`, o `~/.var/app/com.github.wwmm.easyeffects/data/easyeffects/output/`
se è installato come Flatpak): il profilo è quello del preset e non si calcola; la scheda
mostra la correzione, la risposta prevista sulla media dei punti, i filtri e quello che del preset
non si riproduce (gli altri effetti). Serve a confrontarla all'ascolto con le correzioni di ACT.

Curva obiettivo: «Piatta» (predefinita) rende piatta la risposta in stanza al posto d'ascolto;
«Piatta sul suono diretto» sotto 200 Hz è uguale, sopra 500 Hz rende piatto il suono diretto della
cassa e lascia alla stanza il suo andamento (nel grafico compare il suono diretto stimato). Poi
intensità, metodo dell'EQ (ACT o come RoomCurve), L e R (separati, uguali sopra
300 Hz: predefinito, tutti uguali), zona a mano. «Calcola», poi «Verifica» («lascia fuori uno»):
quanto la correzione regge nei punti non usati per calcolarla (è il numero più onesto per
confrontare scelte diverse). «Esporta…» per altri
programmi, nella cartella che scegli. Sotto il grafico: la tabella per canale e, da aprire con un clic, le
campane, la verifica con il microfono e il registro dell'engine.

### Ascolto (nella scheda Correzione)

Clic su una variante: la mostra. Doppio clic: la mette in ascolto (led verde accanto al nome) e, se
l'engine è spento, lo avvia: compare l'uscita «ACT – nome uscita», da scegliere nelle impostazioni
audio o nel programma che suona. Tasto destro sul nome: «Rinomina», «Metti in ascolto». Sopra
l'elenco: «Bypass» (la stanza senza correzione) e «Ferma». Passare da una variante all'altra o al
bypass è una dissolvenza, senza interrompere l'audio. Tutte le varianti (anche quelle importate) e il
bypass suonano forti uguali: stesso volume percepito (ponderazione A) sulla media dei punti misurati,
con i picchi di tutti sotto 0 dB, così l'engine non abbassa nessuno per conto suo e il confronto non
premia la versione più forte. Chiudendo la finestra l'engine si ferma. I messaggi dell'engine sono
in «Registro dell'engine», sotto il grafico.

Con il servizio acceso (sotto) la GUI non avvia un engine suo: il doppio clic scrive il profilo
dell'uscita del progetto e lo applica il servizio, anche a finestra chiusa. Sopra l'elenco: «Bypass»
e «Togli ACT» (il servizio smette di correggere quell'uscita). Se sull'uscita suona un
profilo di un altro progetto, è scritto lì. Progetti senza misure (per esempio le cuffie): nella
scheda Misura si sceglie l'uscita, nella Correzione «Importa da EasyEffects…» e doppio clic.

«Verifica con il microfono» (sotto il grafico): con la variante mostrata in ascolto e il bypass
spento, microfono al punto 1, misura attraverso ACT e confronto con la previsione (salvata nella
variante).

## Servizio (correzione sempre accesa)

Si accende e si spegne con «Correzione sempre accesa» nella scheda Correzione: parte subito e a ogni
accesso, anche senza finestra. Con il pacchetto o l'archivio è il servizio systemd dell'utente
`act-engine`; in Flatpak l'avvio all'accesso passa dal portale del sistema, che può chiedere il permesso.
Se EasyEffects è acceso si prende i suoni e ACT non li corregge: la finestra avvisa.

`act-engine serve` tiene accesa la correzione su ogni uscita che ha un profilo in
`~/.config/audio-calibration-toolkit/uscite/` (lo scrive la GUI col doppio clic): per ognuna
l'uscita «ACT – <uscita>». Come EasyEffects: nel pannello audio del sistema si sceglie sempre il
dispositivo vero (casse, cuffie), e il servizio sposta i suoni delle applicazioni
sull'uscita ACT di quel dispositivo, con la sua variante; cambiando dispositivo cambiano uscita e
correzione. Un'applicazione spostata a mano (pavucontrol) su un dispositivo gestito passa dalla sua
uscita ACT e ci resta. Le uscite «ACT – …» non vanno scelte come predefinite: se succede, il servizio
rimette il dispositivo vero. Quando il servizio si ferma, i suoni tornano ai dispositivi
(`--no-follow`: non sposta nulla). Un engine caduto riparte da solo. Con systemd:
messaggi con `journalctl --user -u act-engine -f`, e dopo un aggiornamento `systemctl --user restart
act-engine` per usare la versione nuova.
Se PipeWire si chiude, il servizio esce con un errore e systemd lo riavvia; in Flatpak (`--retry`)
riprova da solo ogni 2 secondi.

## DSP esterno

Scheda per comandare il DSP del sub collegato via USB (per ora the t.racks DSP 4x4 Mini e Mini Pro).
- **Strisce:** per i 4 ingressi e le 4 uscite livello in tempo reale, guadagno, muto (M) e polarità (Ø). Il nome in
  alto sceglie il canale mostrato sotto.
- **Uscita scelta:** nome, ingressi sommati, ritardo, passa-alto e passa-basso, PEQ a 7 bande (nella tabella o
  trascinando i punti del grafico), compressore e limitatore. Per un ingresso: nome e gate.
- **Collegato con:** i canali collegati hanno le stesse regolazioni (tranne nome e ingressi sommati); chi si collega prende quelle del canale mostrato,
  guadagno compreso (chiede conferma).
- **Preset:** la tendina carica un preset del DSP, «Salva nel DSP…» salva quello che si sente. Senza salvare, le
  modifiche restano finché non si carica un preset.
- **Tornare indietro:** «Annulla» toglie l'ultima modifica, «Com'era all'inizio» tutte. Prima della prima modifica
  ACT salva lo stato in `~/.config/audio-calibration-toolkit/dsp/prima-….json` (tiene gli ultimi 20): si riprende con
  «Da file…».

Le modifiche si sentono subito; i guadagni salgono a passi di 1 dB. Quando ci si ferma ACT rilegge il DSP e controlla.
La curva del grafico è una stima, perché il produttore non documenta i suoi filtri. Il muto non si
vede nei misuratori. Mentre la scheda è aperta il DSP è occupato da ACT;
passando a un'altra scheda torna libero per il programma del produttore.

Serve, una volta sola, una regola udev che dia l'accesso al DSP all'utente della sessione (poi
ricollegare il DSP). Il pacchetto Arch la mette da solo; in Flatpak serve anche
`flatpak override --user --device=all io.github.eghignatti.AudioCalibrationToolkit`:

```
echo 'SUBSYSTEM=="hidraw", ATTRS{idVendor}=="0168", ATTRS{idProduct}=="0821", TAG+="uaccess"' | sudo tee /etc/udev/rules.d/70-act-dsp-tracks.rules
sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=hidraw --action=change
```

Da terminale: `act-engine dsp [--json FILE] [--levels SECONDI]`. Per cambiarlo
(vedi `act-engine dsp --help`):
- `--out N` con `--delay-ms`/`--delay-samples`, `--gain DB`, `--lpf HZ:PENDENZA|off`,
  `--hpf HZ:PENDENZA|off`, `--polarity normale|invertita`: cambia l'uscita N, rilegge e controlla. Per
  due uscite collegate si regola la prima (il DSP aggiorna l'altra). Un guadagno più alto su un'uscita
  che suona vuole `--allow-louder`.
- `--backup SLOT NOME`: salva la configurazione attiva in un preset utente libero (U01–U30; uno già
  usato solo con `--overwrite`; mai il preset di fabbrica). Il preset diventa quello attivo.
- `--restore FILE`: rimette tutto (ingressi, uscite, PEQ, matrice, collegamenti, nomi) come nello stato
  salvato con `--json`, e controlla che la configurazione sia identica.
- `ACT_DSP_DEBUG=1` stampa le trame mandate e ricevute.

### Regolazioni del sub (impianto ibrido)

Due giri di misura negli stessi punti e allo stesso volume della scheda: solo casse (sub spento) e
solo sub (casse spente, DSP neutro: passa-basso escluso, ritardo 0, polarità normale; prima
`act-engine dsp --json stato-sub.json`). Poi:

```
act-engine sub-fit --mains CASSE --sub SUB --caps tracks --measured stato-sub.json --out 1 [--current FILE]
```

Stampa lo scarto dalla piatta (prima e dopo l'EQ di ACT) con le sole casse, con il sub come nella
misura e con la proposta. Poi la proposta (passa-basso, ritardo, guadagno, polarità) con il comando
`act-engine dsp` già pronto, le alternative e gli avvisi (sub che arriva tardi, misura poco
affidabile, guadagno molto più alto). `--caps generic|knobs` per un DSP qualsiasi o un sub con le
manopole.

## Confronti d'ascolto con EasyEffects e senza correzione

```
act-engine import-ee ~/.local/share/easyeffects/output/Speaker.json --like ACT.json --profile EE.json
act-engine level --points CARTELLA --ref ACT.json --set EE.json --bypass SENZA.json
```

`import-ee` legge l'equalizzatore di un preset di EasyEffects (campane come «RLC (BT)», scaffali,
passa-alto/basso, muto e solo, guadagni d'ingresso e d'uscita; avviso per gli altri effetti) e scrive
un profilo con le stesse uscite di ACT.json. `level` porta i profili allo stesso volume percepito
(ponderazione A sulla media dei punti) con tutti i picchi sotto 0 dB: l'engine allora non toglie
margini diversi per profilo. Per passare dall'uno all'altro senza cambiare uscita, si copia il
profilo scelto sul file che l'engine sta seguendo (`--profile`): lo ricarica con una dissolvenza.

## Da sapere

- Se su quell'uscita c'è già un engine di ACT avviato da riga di comando, la GUI non ne avvia un
  secondo: chiudere prima l'altro.
- Frequenza: ACT lavora a quella del grafo di PipeWire, qualunque sia, e la segue se cambia (i filtri si
  ridisegnano, i FIR si ricampionano). Durante il cambio c'è un breve silenzio. Un progetto va
  misurato tutto alla stessa frequenza; il profilo poi vale a tutte. Se la frequenza cambia durante
  una misura, la misura si ferma e va rifatta.
- Senza `--target`, `--out`, `--in` la riga di comando usa l'uscita e il microfono predefiniti del sistema.
- Schede con canali senza posizione (AUX0, AUX1, …, profilo «Pro Audio»): i canali si prendono
  nell'ordine: 2 = sinistra e destra, 3 = anche il sub, 6 = 5.1, 8 = 7.1.
- `sub-fit` parte da un DSP generico; per il t.racks serve `--caps tracks`.
