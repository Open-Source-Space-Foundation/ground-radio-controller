# Kani proof traceability

Each Kani proof traces to the document its rule comes from. The `Source:`
line in each proof's doc comment holds the same reference.
`scripts/check-kani-traceability.py` fails CI when a proof has no `Source:`
line or no row here, or when a row names a proof that no longer exists.

Status:

- **proved on the chip fake**: Kani proves the real driver against a fake
  chip. The fake records each SPI command and the RF switch pins, and lets
  any SPI, pin, BUSY or DIO1 call fail. It encodes the cited rule but is not
  the silicon, so each proof is only as good as the fake.
- **proved on the real logic**: the proof runs the firmware's own state
  machine. It needs no hardware model.
- **gap shown (expected failure)**: the proof fails on purpose and documents
  a known gap.

"Project policy" marks a rule with no datasheet basis.

## Sources

The PDFs are not committed. Check a download against its sha256.

<!-- markdownlint-disable MD013 MD060 -->

| Key | Document | Revision | File | sha256 | Fetched from |
|---|---|---|---|---|---|
| DS68 | Semtech SX1268 datasheet (DS.SX1268.W.APP) | Rev 1.2, Dec 2024 | `DS_SX1268.pdf` | `c94c95f1379044233e76f41b1e51c66015e68c826d0b6d79ba133c0e38bd8be7` | <https://semtech.my.salesforce.com/sfc/p/E0000000JelG/a/RQ000008nGa9/v.ea8jp.cso4PrL7koonfOfzpF4krk_NglUXEPVQRzg> |
| DS76 | Semtech SX1276/77/78/79 datasheet | Rev 7, May 2020 | `DS_SX1276.pdf` | `330745f933df00015d2de3efd582608339350ba3a21001d11b9d449839ce016b` | <https://semtech.my.salesforce.com/sfc/p/E0000000JelG/a/2R0000001Rbr/6EfVZUorrpoKFfvaF_Fkpgp5kzjiNyiAbqcpqh9qSjE> |
| E22M | Ebyte E22-400M30S user manual (third-party mirror, OCR scan) | V1.3, 2020-11-26 | `E22-400M30S_UserManual_voltiq.pdf` | `e6352da871f3ae87e517619dbe9a2716e9627ac9dbe88490ba731437f9ad69f9` | <https://voltiq.ru/datasheets/ebyte/E22-400M30S-user-manual.pdf> |

## Proofs

<!-- markdownlint-disable MD013 MD060 -->

| Proof | Rule | Source (section, page) | sha256 | Status |
|---|---|---|---|---|
| `crates/grc-radio/src/sx126x/proofs.rs::a_send_keys_rf_only_on_the_tx_path` | A send keys RF only while TXEN is high and RXEN is low. | DS68, §13.1.4 SetTx, p.73 (SetTx switches the PA on); E22M, §3 pin table, pins 6-7 RXEN/TXEN (RF switch, active high), p.7; RXEN low while keyed: project policy (the E22 manual gives no rule) | DS68 `c94c95f13790`, E22M `e6352da871f3` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::start_cw_keys_rf_only_on_the_tx_path` | A continuous wave keys RF only while TXEN is high and RXEN is low. | DS68, §13.1.9 SetTxContinuousWave, p.78; E22M, §3 pin table, pins 6-7 RXEN/TXEN (RF switch, active high), p.7; RXEN low while keyed: project policy (the E22 manual gives no rule) | DS68 `c94c95f13790`, E22M `e6352da871f3` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::start_rx_opens_only_the_rx_path` | Starting receive never keys RF, raises RXEN only once the chip stands by, and starts receive only with TXEN low and RXEN high. | DS68, §13.1.5 SetRx, p.74; §13.1.2 SetStandby, p.72; E22M, §3 pin table, pins 6-7 RXEN/TXEN (RF switch, active high), p.7; RXEN only after standby: project policy | DS68 `c94c95f13790`, E22M `e6352da871f3` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::init_never_keys_rf` | Init never keys RF. | DS68, §11.1 Table 11-1, p.65 (only SetTx, SetTxContinuousWave and SetTxInfinitePreamble put the chip in TX) | DS68 `c94c95f13790` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::a_retune_never_keys_rf` | A retune never keys RF. | DS68, §13.4.1 SetRfFrequency, p.87; DS68, §11.1 Table 11-1, p.65 (only SetTx, SetTxContinuousWave and SetTxInfinitePreamble put the chip in TX) | DS68 `c94c95f13790` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::a_spreading_factor_change_never_keys_rf` | A new spreading factor never keys RF. | DS68, §13.4.5 SetModulationParams, p.89; DS68, §11.1 Table 11-1, p.65 (only SetTx, SetTxContinuousWave and SetTxInfinitePreamble put the chip in TX) | DS68 `c94c95f13790` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::a_packet_read_never_keys_rf` | A packet read never keys RF. | DS68, §13.2.4 ReadBuffer, p.83; §13.5.2 GetRxBufferStatus, p.100; DS68, §11.1 Table 11-1, p.65 (only SetTx, SetTxContinuousWave and SetTxInfinitePreamble put the chip in TX) | DS68 `c94c95f13790` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::a_send_that_works_ends_with_the_pa_path_off` | A send that returns `Ok` leaves the chip in standby with TXEN and RXEN low. | DS68, §13.1.4 SetTx, p.73 (back to STDBY_RC after TX_DONE); §13.1.2 SetStandby, p.72; E22M, §3 pin table, pins 6-7 RXEN/TXEN (RF switch, active high), p.7 | DS68 `c94c95f13790`, E22M `e6352da871f3` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::a_send_that_keyed_ends_with_the_pa_path_off` | A send that keyed RF ends with TXEN and RXEN low whatever failed after key-up (a failed IRQ read, say), once the pin writes work. | DS68, §13.1.4 SetTx, p.73; §13.1.2 SetStandby, p.72; E22M, §3 pin table, pins 6-7 RXEN/TXEN (RF switch, active high), p.7 | DS68 `c94c95f13790`, E22M `e6352da871f3` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::a_send_stands_by_before_it_switches_the_pa_path_off` | A send lowers TXEN only once the chip stands by or, if the standby failed, once NRESET has stopped it, unless a pin write failed. | DS68, §13.1.2 SetStandby, p.72; §8.1 Reset, p.52; §13.3.5 SetDIO2AsRfSwitchCtrl, p.85 (DIO2 drops after the PA ramp-down; TXEN copies that order: project policy); E22M, §3 pin table, pins 6-7 RXEN/TXEN, p.7 | DS68 `c94c95f13790`, E22M `e6352da871f3` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::stop_cw_that_works_ends_with_the_pa_path_off` | Stopping a continuous wave that returns `Ok` leaves the chip in standby with TXEN and RXEN low. | DS68, §13.1.9 SetTxContinuousWave, p.78 (TX until a mode command); §13.1.2 SetStandby, p.72; E22M, §3 pin table, pins 6-7 RXEN/TXEN (RF switch, active high), p.7 | DS68 `c94c95f13790`, E22M `e6352da871f3` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::the_pa_config_and_power_stay_in_the_sx1268_envelope` | Every PA config and TX power written stays in the SX1268 envelope: paDutyCycle at most 0x04 (above it the PA can be damaged), hpMax at most 0x07 (above it the chip can age early), deviceSel 0x00, paLut 0x01, and a power of -9 to 22 dBm, whatever the configured power. `configure` is the only writer of both; `init` runs it. | DS68, §13.1.14 SetPaConfig, Table 13-20, p.80 (hpMax, deviceSel, paLut); §13.1.14.1 Caution, p.81 (paDutyCycle at most 0x04); §13.4.4 SetTxParams, Table 13-40, p.88 | DS68 `c94c95f13790` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::a_send_keys_the_chip_only_with_a_tx_timeout` | A send, finished or dropped mid DIO1 wait, leaves the chip standing by or keyed by a `SET_TX` with a nonzero timeout, which ends TX and returns to STDBY_RC without the MCU. | DS68, §13.1.4 SetTx, Table 13-7 SetTx Timeout Duration, p.73 | DS68 `c94c95f13790` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::a_send_the_chip_timed_out_fails` | A send whose IRQ status shows the TX timeout fails, even with TxDone set too. | DS68, §13.1.4 SetTx, p.73; §8.5 IRQ Handling, Table 8-4, bit 9 Timeout, p.57 | DS68 `c94c95f13790` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::stop_cw_ends_the_carrier_before_the_pa_path_goes_off_whatever_fails` | Stopping a continuous wave ends it whatever fails (standby, or NRESET when the standby fails), and TXEN and RXEN drop only after that, unless a pin write failed. | DS68, §13.1.9 SetTxContinuousWave, p.78 (no CW timeout); §8.1 Reset, p.52; §13.1.2 SetStandby, p.72; TXEN after the PA: §13.3.5, p.85, project policy | DS68 `c94c95f13790` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::a_send_dropped_mid_wait_then_stop_cw_ends_the_carrier` | A send dropped by the task timeout mid DIO1 wait, then `stop_cw`, ends the carrier with TXEN and RXEN low, unless a pin write failed. | Project policy: `crates/grc-board/src/radio_task.rs` (`TX_TIMEOUT`, then `stop_cw`); DS68, §8.1 Reset, p.52; §13.1.2 SetStandby, p.72 | DS68 `c94c95f13790` | proved on the chip fake |
| `crates/grc-radio/src/sx126x/proofs.rs::after_a_recovery_reset_nothing_keys_rf_until_init` | A chip whose settings a recovery reset wiped is never keyed, and TXEN is never driven high, whatever call comes before `init`. | Project policy (refuse until `init`); DS68, §8.1 Reset, p.52 (after NRESET "any previous context is lost") | DS68 `c94c95f13790` | proved on the chip fake |
| `crates/grc-stick/src/bootloader.rs::a_stick_without_a_key_never_enters` | A stick with no key never enters the bootloader, whatever the commands. | project policy (no datasheet basis): arm-then-trigger entry, docs/adr/0008-embassy-boot-dfu.md | n/a | proved on the real logic |
| `crates/grc-stick/src/bootloader.rs::entering_needs_the_key_and_an_open_window` | Entering takes the right key on a trigger that follows an arm with the right key by no more than the window. | project policy (no datasheet basis): arm-then-trigger entry, docs/adr/0008-embassy-boot-dfu.md | n/a | proved on the real logic |
| `crates/grc-stick/src/bootloader.rs::confirming_requires_a_nonzero_matching_key` | Confirming requires a non-zero key that matches the board's key. | project policy (no datasheet basis): arm-then-trigger entry, docs/adr/0008-embassy-boot-dfu.md | n/a | proved on the real logic |
| `crates/grc-stick/src/bootloader.rs::a_trigger_always_disarms` | Any command, right or wrong, leaves the stick unarmed after a trigger, so a second trigger never enters. | project policy (no datasheet basis): arm-then-trigger entry, docs/adr/0008-embassy-boot-dfu.md | n/a | proved on the real logic |
| `crates/grc-stick/src/control.rs::a_continuous_wave_command_is_clamped_to_the_cap` | A carrier the radio task is asked to start lasts 1 to `MAX_CW_DURATION_S` seconds, whatever duration the command carried. | project policy: MAX_CW_DURATION_S cap, proves-omni-radio-stick issue #18 (GRC transmit safety); needed because the chip has no CW timeout: DS68, §13.1.9 SetTxContinuousWave, p.78 | DS68 `c94c95f13790` | proved on the real logic |
| `crates/grc-stick/src/control.rs::a_set_freq_command_stays_in_the_board_range` | A retune the radio task is asked for is inside the board's range. | docs/adr/0006-set-freq-is-range-checked.md; E22M, §2 specification, operating frequency 410-493 MHz, p.5 | E22M `e6352da871f3` | proved on the real logic |
| `crates/grc-stick/src/radio.rs::step_never_panics` | Whatever the state, input and time, a step returns. | project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit safety) | n/a | proved on the real logic |
| `crates/grc-stick/src/radio.rs::failed_is_absorbing` | A radio that failed at boot stays failed and never sends or retunes. | project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit safety) | n/a | proved on the real logic |
| `crates/grc-stick/src/radio.rs::disabled_tx_never_sends` | A machine with transmit disabled never starts a send or continuous wave. | project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit safety) | n/a | proved on the real logic |
| `crates/grc-stick/src/radio.rs::a_send_never_starts_while_sending` | A send starts only from a state that is receiving or waiting to, and a send is never started while one is in progress. | project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit safety) | n/a | proved on the real logic |
| `crates/grc-stick/src/radio.rs::reset_only_after_the_retries` | A reset is asked for only once the retries are used up. | project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit safety) | n/a | proved on the real logic |
| `crates/grc-stick/src/radio.rs::continuous_wave_exits_on_stop_or_deadline` | Continuous wave exits on `StopCw` or on a `Tick` at or after `deadline_ms`. | project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit safety) | n/a | proved on the real logic |
| `crates/grc-stick/src/radio.rs::a_cw_deadline_is_at_most_the_cap_after_now` | A carrier started or extended for at most the cap ends at most the cap after now, for any now. | project policy: CW deadline, proves-omni-radio-stick issue #18 (GRC transmit safety); needed because the chip has no CW timeout: DS68, §13.1.9 SetTxContinuousWave, p.78 | DS68 `c94c95f13790` | proved on the real logic |
| `crates/grc-stick/src/radio.rs::without_start_cw_a_tick_past_the_deadline_ends_cw` | Without a new `StartCw`, no input moves a carrier's deadline later, so a `Tick` once that deadline has passed always ends it. | project policy: CW deadline, proves-omni-radio-stick issue #18 (GRC transmit safety); needed because the chip has no CW timeout: DS68, §13.1.9 SetTxContinuousWave, p.78 | DS68 `c94c95f13790` | proved on the real logic |
| `crates/grc-stick/src/radio.rs::transmit_stays_off_until_set_transmit_true` | Once `SetTransmit(false)` is taken, no run of inputs without `SetTransmit(true)` starts a send or a carrier. | project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit safety) | n/a | proved on the real logic |
| `crates/grc-stick/src/throttle.rs::never_more_than_the_limit_between_clears` | Between clears, no more than `limit` emits are allowed. | project policy (no datasheet basis): F Prime style event throttle used by crates/grc-board/src/data_port.rs | n/a | proved on the real logic |
