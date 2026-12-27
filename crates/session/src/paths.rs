//! Dove ACT tiene i suoi file, secondo le cartelle XDG (in Flatpak le variabili XDG puntano già
//! dentro `~/.var/app/<id>/`, quindi non serve altro).
//!
//! - Configurazione: `$XDG_CONFIG_HOME/APP_DIR` (di solito `~/.config/audio-calibration-toolkit`):
//!   impostazioni dell'interfaccia (`impostazioni.json`) e profili attivi per uscita
//!   (`uscite/<uscita>.json`, quelli che l'engine applica).
//! - Progetti aperti: copia di lavoro in `$XDG_CACHE_HOME/APP_DIR/aperti/` (vedi
//!   [`crate::project`]); il progetto vero è il file `.actk` che l'utente salva dove vuole.
//!
//! - Stato del servizio: `$XDG_RUNTIME_DIR/APP_DIR/servizio.json` (vedi [`service_status`]).
//!
//! Variabili per le prove: `ACT_CONFIG` (cartella di configurazione), `ACT_WORK` (copie di
//! lavoro), `ACT_RUN` (stato del servizio).

use act_core::tr;
use std::path::PathBuf;

/// Nome delle cartelle: per esteso, perché `act` è anche un programma diffuso (esegue in locale
/// le GitHub Actions) che usa `~/.config/act/`.
pub const APP_DIR: &str = "audio-calibration-toolkit";

/// ID dell'applicazione: Flatpak, file `.desktop`, icona, finestra.
pub const APP_ID: &str = "io.github.eghignatti.AudioCalibrationToolkit";

/// Siamo dentro un Flatpak.
pub fn in_flatpak() -> bool {
    std::path::Path::new("/.flatpak-info").exists()
}

/// Cartella XDG: la variabile se è un percorso assoluto (la specifica dice di ignorare quelli
/// relativi), altrimenti `~/<predefinita>`.
fn xdg(var: &str, home_rel: &str) -> PathBuf {
    if let Some(p) = std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()) {
        return p;
    }
    std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join(home_rel))
        .unwrap_or_else(|| PathBuf::from(".").join(home_rel))
}

/// Cartella di configurazione.
pub fn config_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("ACT_CONFIG") {
        return PathBuf::from(p);
    }
    xdg("XDG_CONFIG_HOME", ".config").join(APP_DIR)
}

/// Cartella dei progetti aperti (copie di lavoro): `ACT_WORK`, oppure
/// `$XDG_CACHE_HOME/APP_DIR/aperti` (di solito `~/.cache/audio-calibration-toolkit/aperti`).
pub fn work_root() -> PathBuf {
    if let Some(p) = std::env::var_os("ACT_WORK") {
        return PathBuf::from(p);
    }
    xdg("XDG_CACHE_HOME", ".cache").join(APP_DIR).join("aperti")
}

/// Cartella dei preset d'uscita di EasyEffects: installato nel sistema o come Flatpak (la prima che
/// c'è). Il percorso è quello della casa vera, non quello delle cartelle XDG di ACT.
pub fn easyeffects_presets() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    [".local/share", ".var/app/com.github.wwmm.easyeffects/data"]
        .iter()
        .map(|d| home.join(d).join("easyeffects/output"))
        .find(|d| d.is_dir())
}

/// File delle impostazioni dell'interfaccia.
pub fn settings_file() -> PathBuf {
    config_dir().join("impostazioni.json")
}

/// Cartella dei profili attivi, uno per uscita.
pub fn outputs_dir() -> PathBuf {
    config_dir().join("uscite")
}

/// Cartella dei file di stato mentre gira il servizio: `ACT_RUN`, oppure
/// `$XDG_RUNTIME_DIR/APP_DIR` (di solito `/run/user/<uid>/audio-calibration-toolkit`). In Flatpak
/// `$XDG_RUNTIME_DIR` è privato per ogni istanza: si usa `$XDG_RUNTIME_DIR/app/<id>`, condiviso fra
/// tutte le istanze dello stesso pacchetto (GUI e servizio).
pub fn runtime_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("ACT_RUN") {
        return PathBuf::from(p);
    }
    let Some(run) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return config_dir().join("run");
    };
    match std::env::var("FLATPAK_ID")
        .ok()
        .filter(|i| !i.is_empty() && !i.contains('/'))
    {
        Some(id) => run.join("app").join(id),
        None => run.join(APP_DIR),
    }
}

/// Stato del servizio (`act-engine serve`): uscite gestite; c'è solo mentre gira.
pub fn service_status() -> PathBuf {
    runtime_dir().join("servizio.json")
}

/// File che il servizio tiene bloccato (`flock`) finché gira: chi riesce a bloccarlo sa che il
/// servizio non c'è. Funziona anche fra processi che non si vedono (Flatpak, spazi dei pid diversi).
pub fn service_lock() -> PathBuf {
    runtime_dir().join("servizio.lock")
}

/// Richiesta di chiusura: chi crea questo file chiede al servizio di finire (in ordine, come con
/// SIGTERM). In Flatpak GUI e servizio non si vedono fra loro e non possono mandarsi segnali.
pub fn service_stop_request() -> PathBuf {
    runtime_dir().join("servizio.ferma")
}

/// Prova a prendere il blocco (`flock`) senza aspettare; vale finché il file resta aperto.
fn try_lock(f: &std::fs::File, how: libc::c_int) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: flock su un descrittore aperto
    unsafe { libc::flock(f.as_raw_fd(), how | libc::LOCK_NB) == 0 }
}

/// Prende il blocco del servizio, da tenere finché il servizio vive (`Err`: è già acceso).
pub fn lock_service() -> Result<std::fs::File, String> {
    let p = service_lock();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&p)
        .map_err(|e| format!("{}: {e}", p.display()))?;
    if !try_lock(&f, libc::LOCK_EX) {
        return Err(tr!("il servizio è già acceso", "the service is already running").into());
    }
    Ok(f)
}

/// Il servizio è acceso: qualcuno tiene bloccato [`service_lock`].
pub fn service_running() -> bool {
    // il blocco, se preso, si toglie chiudendo il file
    std::fs::File::open(service_lock()).is_ok_and(|f| !try_lock(&f, libc::LOCK_SH))
}

/// Da dove viene il profilo attivo di un'uscita (`uscite/<out>.info`, JSON): nome vero del nodo,
/// progetto, variante, bypass. Non finisce in `.json`, così il servizio non lo prende per un profilo.
pub fn active_info(out: &str) -> PathBuf {
    active_profile(out).with_extension("info")
}

/// Profilo attivo dell'uscita `out` (nome del nodo PipeWire): `uscite/<out>.json`. I caratteri
/// che non vanno bene in un nome di file diventano `_`.
pub fn active_profile(out: &str) -> PathBuf {
    let safe: String = out
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe = if safe.is_empty() || safe.starts_with('.') {
        format!("_{safe}")
    } else {
        safe
    };
    outputs_dir().join(format!("{safe}.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nomi_dei_profili() {
        let d = outputs_dir();
        assert_eq!(active_profile("casse"), d.join("casse.json"));
        assert_eq!(
            active_profile("alsa_output.usb-X/Y:1"),
            d.join("alsa_output.usb-X_Y_1.json")
        );
        assert_eq!(active_profile("..").file_name().unwrap(), "_...json");
    }
}
