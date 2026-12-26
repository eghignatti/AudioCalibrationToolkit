//! Nomi dei nodi PipeWire di ACT: davanti all'uscita `X` ci sono il sink virtuale `act_X_sink`
//! (dove suonano le applicazioni) e il filtro `act_X_filter`.

/// Inizio del nome di tutti i nodi di ACT.
const PREFIX: &str = "act_";

/// Sink virtuale davanti all'uscita `out`.
pub fn sink_of(out: &str) -> String {
    format!("{PREFIX}{out}_sink")
}

/// Nodo del DSP davanti all'uscita `out`.
pub fn filter_of(out: &str) -> String {
    format!("{PREFIX}{out}_filter")
}

/// Uscita vera dietro un sink di ACT (`act_X_sink` → X); `None` se non è un sink di ACT.
pub fn target_of(sink: &str) -> Option<&str> {
    sink.strip_prefix(PREFIX)?.strip_suffix("_sink")
}

/// È un nodo di ACT.
pub fn is_act(node: &str) -> bool {
    node.starts_with(PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn andata_e_ritorno() {
        assert_eq!(target_of(&sink_of("casse")), Some("casse"));
        assert_eq!(target_of("casse"), None);
        assert_eq!(target_of(&filter_of("a")), None);
        assert!(is_act(&filter_of("a")) && !is_act("alsa_output.pci"));
    }
}
