//! Accesso al DSP su Linux tramite `/dev/hidrawN` (nessuna libreria USB).
//!
//! Il DSP usa report senza numero: si scrivono i 64 byte della trama così come sono (il primo
//! byte, `0x10`, non è zero, quindi il kernel non lo prende per un numero di report) e si leggono
//! 64 byte. Il file è aperto con un blocco esclusivo (`flock`): un secondo programma che usa lo
//! stesso accorgimento trova il DSP occupato. Per usarlo da utente serve una regola udev:
//! `SUBSYSTEM=="hidraw", ATTRS{idVendor}=="0168", ATTRS{idProduct}=="0821", TAG+="uaccess"`.

use act_core::tr;
use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::device::Link;
use crate::proto::{PID, REPORT, VID};

/// Nodo hidraw del DSP, cercato in sysfs per fornitore e prodotto.
pub fn find() -> Option<PathBuf> {
    let id = format!("HID_ID=0003:{:08X}:{:08X}", VID, PID);
    let mut found: Vec<PathBuf> = std::fs::read_dir("/sys/class/hidraw")
        .ok()?
        .flatten()
        .filter(|e| std::fs::read_to_string(e.path().join("device/uevent")).is_ok_and(|u| u.lines().any(|l| l == id)))
        .map(|e| Path::new("/dev").join(e.file_name()))
        .collect();
    found.sort();
    found.into_iter().next()
}

pub struct Hidraw {
    f: File,
    /// `ACT_DSP_DEBUG=1`: stampa le trame mandate e ricevute.
    debug: bool,
}

fn hex(b: &[u8]) -> String {
    // fino alla fine della trama (10 03 + checksum), il resto è riempitivo
    let end = b
        .windows(2)
        .position(|w| w == [0x10, 0x03])
        .map(|i| (i + 3).min(b.len()))
        .unwrap_or(b.len());
    b[..end]
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

impl Hidraw {
    pub fn open(path: &Path) -> io::Result<Hidraw> {
        let f = OpenOptions::new().read(true).write(true).open(path)?;
        // SAFETY: descrittore valido finché vive `f`.
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                tr!("DSP in uso", "DSP in use"),
            ));
        }
        let debug = std::env::var_os("ACT_DSP_DEBUG").is_some();
        let mut h = Hidraw { f, debug };
        // scarta risposte rimaste da un uso precedente
        while h.recv(Duration::from_millis(20))?.is_some() {}
        Ok(h)
    }
}

impl Link for Hidraw {
    fn send(&mut self, report: &[u8; REPORT]) -> io::Result<()> {
        if self.debug {
            eprintln!("> {}", hex(report));
        }
        self.f.write_all(report)
    }

    fn recv(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        let mut pfd = libc::pollfd {
            fd: self.f.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: un solo pollfd valido.
        let n = unsafe { libc::poll(&mut pfd, 1, timeout.as_millis().min(i32::MAX as u128) as i32) };
        if n < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::Interrupted {
                Ok(None)
            } else {
                Err(e)
            };
        }
        if n == 0 {
            return Ok(None);
        }
        if pfd.revents & (libc::POLLERR | libc::POLLHUP) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                tr!("DSP scollegato", "DSP disconnected"),
            ));
        }
        let mut buf = vec![0u8; REPORT];
        let k = self.f.read(&mut buf)?;
        buf.truncate(k);
        if self.debug {
            eprintln!("< {}", hex(&buf));
        }
        Ok(Some(buf))
    }
}
