//! act-core (ACT – Audio Calibration Toolkit): matematica di misura e calcolo, senza I/O.
//!
//! Nasce come porting di RoomCurve (`app/calmath.js`, GPL-3.0): le funzioni portate seguono
//! l'originale passo per passo, compresi arrotondamenti e finestre, così i risultati si possono
//! confrontare con quelli di RoomCurve sugli stessi dati (vedi `tests/roomcurve.rs`). Sono di ACT:
//! l'analisi [`measure::Method::Act`], l'autoPEQ [`autoeq`], la misura col rumore [`noise`], le
//! regolazioni del sub [`subfit`], l'importazione [`import`]; [`drizza`] è il gemello di Drizza.

pub mod align;
pub mod autoeq;
pub mod cal;
pub mod compute;
pub mod drizza;
pub mod easyeffects;
pub mod export;
pub mod fdw;
pub mod fft;
pub mod filters;
pub mod grid;
pub mod import;
pub mod ir;
pub mod layout;
pub mod lingua;
pub mod measure;
pub mod noise;
pub mod peq;
pub mod response;
pub mod smooth;
pub mod subfit;
pub mod sweep;
pub mod target;

pub use align::{
    PolarityFlag, ReIm, SubAlign, SubAlignOpts, SubPair, XO_CANDIDATES, XoPair, XoScore, align_sub, align_sub_multi,
    arrival_delays, channel_level, choose_xover, polarity_check, polarity_sign, recommend_xover, trim_db, xo_score,
};
pub use cal::{MicCal, apply_cal, cal_db, cal_on_grid, interp_log, parse_cal, spl_of};
pub use compute::{
    Calibration, ChannelMeas, ChannelResult, Curve, GroupSettings, Position, Settings, Warning, compute,
};
pub use export::{ExportFile, ExportInfo, export_all, parse_rew};
pub use fdw::{fdw_delta, fdw_time};
pub use filters::{Biquad, Filter, Kind, Q_BUTTERWORTH, Side, lr4_h, lr4_sections, peq_response};
pub use grid::grid;
pub use import::{FreqPoint, FreqResponse, GridResponse, ImportError, Imported, Impulse, Origin, import};
pub use ir::{Onset, onset, peak_index, snr_db};
pub use layout::{BassManagement, Ch, Crossover, Group, Layout, MAX_CH, Matrix, SubFeed, UpStyle, matrices};
pub use measure::{MeasWarning, Method, Plan, PointFile, PointMeas, analyze};
pub use peq::{AutoPeq, AutoPeqOpts, Intensity, auto_peq, soften};
pub use response::{Response, response};
pub use smooth::{average, average_w, band_mean, main_boost_at, smooth, smooth_frac, smooth_hf, spread};
pub use sweep::{F1, F2, deconvolve, make_sweep};
pub use target::{PRESETS, Preset, Target, auto_target};

/// `Math.round` di JavaScript: arrotonda le metà verso +infinito
/// (`f64::round` le porta lontano da zero: diverso per i negativi).
#[inline]
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// Come `js_round`, come indice/numero di campioni (i negativi diventano 0).
#[inline]
pub(crate) fn round_usize(x: f64) -> usize {
    let r = js_round(x);
    if r <= 0.0 { 0 } else { r as usize }
}
