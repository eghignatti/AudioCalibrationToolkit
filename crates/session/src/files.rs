//! Lettura e scrittura dei file di ACT: errori con il percorso davanti, scritture che chi
//! sorveglia il file non può leggere a metà.

use act_core::{MicCal, PointFile};
use act_dsp::Profile;
use std::path::Path;

fn at(path: &Path) -> impl Fn(&dyn std::fmt::Display) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// Scrive un file per intero in un colpo solo (file temporaneo accanto, poi rinomina). Un
/// percorso che non è un file normale (`/dev/stdout`) si scrive direttamente.
pub fn write_atomic(path: &Path, data: impl AsRef<[u8]>) -> Result<(), String> {
    if path.metadata().is_ok_and(|m| !m.is_file()) {
        return std::fs::write(path, data).map_err(|e| at(path)(&e));
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data).map_err(|e| at(&tmp)(&e))?;
    std::fs::rename(&tmp, path).map_err(|e| at(path)(&e))
}

pub fn read_text(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| at(path)(&e))
}

/// Profilo dell'engine.
pub fn load_profile(path: &Path) -> Result<Profile, String> {
    Profile::from_json(&read_text(path)?).map_err(|e| at(path)(&e))
}

/// Un punto misurato (`punto.json`).
pub fn load_point_file(path: &Path) -> Result<PointFile, String> {
    PointFile::from_json(&read_text(path)?).map_err(|e| at(path)(&e))
}

/// Calibrazione del microfono.
pub fn load_cal(path: &Path) -> Result<MicCal, String> {
    MicCal::parse(&read_text(path)?).map_err(|e| format!("{}: {e:?}", path.display()))
}
