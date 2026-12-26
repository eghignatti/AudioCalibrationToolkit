//! Processi `act-engine` avviati da altri pezzi di ACT (servizio, interfaccia).

use std::process::Child;
use std::time::{Duration, Instant};

/// Chiede al figlio di chiudersi in ordine (SIGTERM: l'engine toglie i suoi nodi).
pub fn terminate(c: &mut Child) {
    if let Ok(None) = c.try_wait() {
        // SAFETY: segnale a un figlio ancora nostro (non ancora raccolto)
        unsafe {
            libc::kill(c.id() as libc::pid_t, libc::SIGTERM);
        }
    }
}

/// Chiude il figlio e lo aspetta al massimo `max`, poi lo ferma a forza (`false`).
pub fn stop(c: &mut Child, max: Duration) -> bool {
    terminate(c);
    let t = Instant::now();
    while t.elapsed() < max {
        if let Ok(Some(_)) = c.try_wait() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = c.kill();
    let _ = c.wait();
    false
}
