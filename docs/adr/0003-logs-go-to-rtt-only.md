---
status: proposed
---
# Logs go to RTT only

The Rust stick writes `tracing` events with typed fields over `defmt-rtt` and
nothing to the control port. Today the control port carries console text that
F Prime wraps in events; sending logs there would add control-port traffic the
GDS must parse and would spend USB bandwidth the relay needs. The cost is that
reading logs needs a probe, which `make attach*` already provides. If no
workable on-target `tracing` subscriber exists, `defmt` is the fallback on the
stick only.
