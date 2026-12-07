---
status: proposed
---
# Telemetry is sent on change

Each telemetry channel is sent when its value changes, grouped at the TM flush
(at most every 10 ms), instead of F Prime's once-a-second sampling. Values
reach the GDS sooner and the sampling task goes away. The cost is that
control-port traffic now follows link activity, and
`test_telemetry_rate_and_drops` counts channel updates, so its meaning
changes.
