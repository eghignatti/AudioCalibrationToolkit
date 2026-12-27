//! File di progetto `.actk`: un impianto con tutto quello che serve per riprenderlo.
//!
//! È un archivio ZIP con la stessa struttura della cartella di lavoro:
//! - `progetto.json`: impianto (uscita, canali, microfono, livello…), varianti della correzione con
//!   le loro scelte, variante scelta e variante in ascolto (scritto dall'interfaccia);
//! - `calibrazione/`: copia del file di calibrazione del microfono, se c'è;
//! - `p1/`, `p2/`, …: punti misurati come li scrive `act-engine measure` (`punto.json` con la
//!   risposta all'impulso, `rec.wav` con la registrazione originale, per rianalizzare);
//! - `varianti/<id>/`: profilo calcolato (`profilo.json`) e misura di
//!   verifica (`verifica/`).
//!
//! Aprendo un progetto lo si estrae in una cartella di lavoro ([`crate::paths::work_root`]); si
//! lavora lì (le misure di `act-engine` scrivono lì) e salvando si riscrive l'archivio intero,
//! prima in un file temporaneo e poi con una rinomina: un salvataggio interrotto non rovina il file.

use act_core::t;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Estensione dei file di progetto.
pub const EXT: &str = "actk";
/// File principale dentro il progetto.
pub const MANIFEST: &str = "progetto.json";
/// Identificativo del formato (campo `formato` di `progetto.json`).
pub const FORMAT: &str = "audio-calibration-toolkit/progetto";

/// File della copia di lavoro (non va nell'archivio) con il percorso del file `.actk` da cui viene:
/// serve a recuperare il lavoro se il programma si è chiuso senza salvare.
pub const ORIGIN: &str = ".origine";

/// Copie di lavoro rimaste da un programma che si è chiuso senza pulire (il processo che le ha
/// create non c'è più), dalla più recente. Per ognuna il file `.actk` da cui viene, se c'è.
pub fn orphans() -> Vec<(PathBuf, Option<PathBuf>)> {
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(crate::paths::work_root())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join(MANIFEST).is_file())
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let pid = n.split('-').next().unwrap_or("");
            pid != std::process::id().to_string() && !Path::new("/proc").join(pid).exists()
        })
        .map(|e| {
            (
                e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH),
                e.path(),
            )
        })
        .collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    v.into_iter()
        .map(|(_, d)| {
            let o = std::fs::read_to_string(d.join(ORIGIN))
                .ok()
                .map(|t| PathBuf::from(t.trim()));
            (d, o)
        })
        .collect()
}

/// Toglie una copia di lavoro (solo dentro [`crate::paths::work_root`]).
pub fn remove_work_dir(dir: &Path) {
    if dir.starts_with(crate::paths::work_root()) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Nuova cartella di lavoro vuota in [`crate::paths::work_root`].
pub fn new_work_dir() -> Result<PathBuf, String> {
    let root = crate::paths::work_root();
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let d = root.join(format!("{}-{t}", std::process::id()));
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    Ok(d)
}

/// File da mettere nell'archivio: tutto tranne i temporanei (`*.tmp`) e i nascosti (`.nome`: note
/// della copia di lavoro, come [`ORIGIN`]), percorsi relativi con `/`.
fn files(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut out = Vec::new();
    let mut stack = vec![(String::new(), dir.to_path_buf())];
    while let Some((rel, d)) = stack.pop() {
        let mut ents: Vec<_> = std::fs::read_dir(&d)
            .map_err(|e| format!("{}: {e}", d.display()))?
            .flatten()
            .collect();
        ents.sort_by_key(|e| e.file_name());
        for e in ents {
            let name = e.file_name().to_string_lossy().to_string();
            let r = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let ft = e.file_type().map_err(|x| format!("{}: {x}", e.path().display()))?;
            if ft.is_dir() {
                stack.push((r, e.path()));
            } else if ft.is_file() && !name.ends_with(".tmp") && !name.starts_with('.') {
                out.push((r, e.path()));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Scrive la cartella di lavoro `dir` nel file di progetto `file` (sostituendolo per intero).
pub fn pack(dir: &Path, file: &Path) -> Result<(), String> {
    if !dir.join(MANIFEST).is_file() {
        return Err(t!("{}: manca {MANIFEST}", "{}: {MANIFEST} is missing", dir.display()));
    }
    let tmp = file.with_extension(format!("{EXT}.tmp"));
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", tmp.display());
    let f = std::fs::File::create(&tmp).map_err(|e| err(&e))?;
    let mut z = zip::ZipWriter::new(std::io::BufWriter::new(f));
    let deflate = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    // i WAV a virgola mobile si comprimono poco: salvati così come sono (più veloce)
    let stored = deflate.compression_method(zip::CompressionMethod::Stored);
    let result = (|| -> Result<(), String> {
        for (rel, path) in files(dir)? {
            let wav = rel.to_ascii_lowercase().ends_with(".wav");
            z.start_file(rel.as_str(), if wav { stored } else { deflate })
                .map_err(|e| err(&e))?;
            let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            z.write_all(&data).map_err(|e| err(&e))?;
        }
        let w = z.finish().map_err(|e| err(&e))?;
        w.into_inner().map_err(|e| err(&e))?.sync_all().map_err(|e| err(&e))
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, file).map_err(|e| format!("{}: {e}", file.display()))
}

/// Estrae il file di progetto `file` nella cartella `dir` (vuota). Accetta solo percorsi interni
/// all'archivio (niente `..` né percorsi assoluti) e controlla che ci sia `progetto.json`.
pub fn unpack(file: &Path, dir: &Path) -> Result<(), String> {
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let f = std::fs::File::open(file).map_err(|e| err(&e))?;
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| {
        t!(
            "{}: non è un progetto ACT ({e})",
            "{}: not an ACT project ({e})",
            file.display()
        )
    })?;
    if z.by_name(MANIFEST).is_err() {
        return Err(t!(
            "{}: non è un progetto ACT (manca {MANIFEST})",
            "{}: not an ACT project ({MANIFEST} is missing)",
            file.display()
        ));
    }
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|x| err(&x))?;
        let Some(rel) = e.enclosed_name() else {
            return Err(t!(
                "{}: percorso non valido nell'archivio: {:?}",
                "{}: invalid path in the archive: {:?}",
                file.display(),
                e.name()
            ));
        };
        let out = dir.join(rel);
        if e.is_dir() {
            std::fs::create_dir_all(&out).map_err(|x| format!("{}: {x}", out.display()))?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|x| format!("{}: {x}", p.display()))?;
        }
        let mut data = Vec::new();
        e.read_to_end(&mut data).map_err(|x| err(&x))?;
        std::fs::write(&out, data).map_err(|x| format!("{}: {x}", out.display()))?;
    }
    Ok(())
}

/// Copia una cartella di misure (`pK/` di `act-engine measure`) nella cartella di lavoro.
/// Restituisce i numeri dei punti copiati.
pub fn import_points(src: &Path, dir: &Path) -> Result<Vec<usize>, String> {
    let ks = crate::point_numbers(src);
    if ks.is_empty() {
        return Err(t!(
            "{}: nessun punto misurato (cartelle p1, p2, … con punto.json)",
            "{}: no measured points (folders p1, p2, … with punto.json)",
            src.display()
        ));
    }
    for &k in &ks {
        let (from, to) = (src.join(format!("p{k}")), dir.join(format!("p{k}")));
        copy_dir(&from, &to)?;
    }
    Ok(ks)
}

/// Copia ricorsiva di una cartella (solo file e cartelle).
pub fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for (rel, path) in files(from)? {
        let out = to.join(&rel);
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        std::fs::copy(&path, &out).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Aggiunge l'estensione `.actk` se manca.
pub fn with_ext(p: &Path) -> PathBuf {
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXT)) {
        p.to_path_buf()
    } else {
        let mut s = p.as_os_str().to_owned();
        s.push(format!(".{EXT}"));
        PathBuf::from(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("act-prova-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn salva_e_riapre() {
        let a = tmp("progetto-a");
        std::fs::write(a.join(MANIFEST), r#"{"formato":"x"}"#).unwrap();
        std::fs::create_dir_all(a.join("p1")).unwrap();
        std::fs::write(a.join("p1/punto.json"), "{}").unwrap();
        let wav: Vec<u8> = (0..100_000u32).map(|i| (i * 7919 % 251) as u8).collect();
        std::fs::write(a.join("p1/rec.wav"), &wav).unwrap();
        std::fs::create_dir_all(a.join("varianti/v1/verifica")).unwrap();
        std::fs::write(a.join("varianti/v1/profilo.json"), "[1]").unwrap();
        std::fs::write(a.join("scarto.tmp"), "no").unwrap();
        std::fs::write(a.join(ORIGIN), "/x.actk").unwrap();
        let f = with_ext(&a.with_file_name(format!("act-prova-{}", std::process::id())));
        pack(&a, &f).unwrap();
        assert!(f.to_string_lossy().ends_with(".actk"));
        let b = tmp("progetto-b");
        unpack(&f, &b).unwrap();
        assert_eq!(std::fs::read(b.join("p1/rec.wav")).unwrap(), wav);
        assert_eq!(
            std::fs::read_to_string(b.join("varianti/v1/profilo.json")).unwrap(),
            "[1]"
        );
        assert!(!b.join("scarto.tmp").exists() && !b.join(ORIGIN).exists());
        // un file che non è un progetto
        std::fs::write(&f, b"PK no").unwrap();
        assert!(unpack(&f, &b).is_err());
        for d in [&a, &b] {
            std::fs::remove_dir_all(d).unwrap();
        }
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn niente_percorsi_fuori_dalla_cartella() {
        let d = tmp("progetto-c");
        let f = d.join("cattivo.actk");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&f).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        z.start_file(MANIFEST, o).unwrap();
        z.write_all(b"{}").unwrap();
        z.start_file("../fuori.txt", o).unwrap();
        z.write_all(b"x").unwrap();
        z.finish().unwrap();
        let out = d.join("out");
        std::fs::create_dir_all(&out).unwrap();
        assert!(unpack(&f, &out).is_err());
        assert!(!d.join("fuori.txt").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
