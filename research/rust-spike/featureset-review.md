# Radio stick featureset review (first principles)

Scope item 1 of #74. It starts from what the stick has to do and checks each
F Prime and Zephyr feature the v2 image uses against that. Every feature gets
a verdict: **keep**, **keep (behavior only)** or **drop**. Each verdict names
who depends on the feature and what breaks without it. The port implements
only the **keep** rows. This is for review before any code is written.

Sources: `FprimeZephyrReference/` (topology, instances, components, config),
`lib/fprime-zephyr` Drv/LoRa and Drv/ZephyrUartDriver with `patches/` applied,
`prj.conf`, the v2 board files, the generated dictionary
(`build-hil-proves_radio_stick_v2`, framework `v4.4.2-2`), the HIL tests in
`test/`, the measure scripts, and the recorded GDS session in
`research/bench/gds-session/`.

## 1. The stick's job

1. **Relay** bytes between the host's *data port* (CDC ACM `if02`) and the
   LoRa radio, both ways. Toward the radio it sends one framed TC frame per
   LoRa packet. Toward the host it passes on whatever the radio received.
2. **Retune** the radio when the operator asks (`SET_FREQ`).
3. **Enter BOOTSEL** on command, so the stick can be reflashed remotely.
4. **Stay GDS-compatible** on the *control port* (CDC ACM `if00`): the GDS
   must be able to send commands and decode the responses.
5. **Be debuggable**: RTT logs and a gdb stub over the probe.

Anything in the image that does none of these is overhead.

## 2. What runs today

### Threads and scheduling

- `main` spins `timer.cycle()` (a `ZephyrRateDriver`) at 1 kHz forever. It
  drives two rate groups: **100 Hz** (UART polls ×2, `activityLeds`,
  aggregator flush) and **1 Hz** (`comQueue`, health, buffer-manager
  telemetry, `tlmSend`, `cmdDisp`, uplink/downlink `ComQueue` telemetry).
- 10 active-component threads with 8 KiB stacks each: `rateGroup100Hz`,
  `rateGroup1Hz`, `uplinkComQueue`, `downlinkComQueue`, `prmDb`,
  `CdhCore.cmdDisp`, `events`, `tlmSend`, `ComCcsds.comQueue`, `aggregator`.
  Zephyr adds the system workqueue (LoRa RX re-arm, UART TX retry, CDC ACM),
  the deferred-log thread and idle. `stack_used_max_one_bytes` is 4604 of
  8192.
- The CPU is 92% idle while streaming (`cpu_idle_one_streaming`, v3). No
  real-time load comes close to the budget.

### Data path, host → radio (uplink)

```text
CDC ACM if02 ─► UART RX ISR ─► 1 KiB ring (RX off when full = USB backpressure)
  ─► 100 Hz poll, ≤256 B chunk (dataBufferManager, 8 × 256 B)
  ─► ComStub ─► FrameAccumulator (CcsdsTcFrameDetector, ring = 248 B)
  ─► frame buffer (dataFrameBufferManager, 17 × 248 B)
  ─► PassThroughRouter ─► uplinkComQueue (depth 16) ─► LoRa.dataIn
  ─► prepend 4 × 0x00 header ─► lora_send (≤ 252 B), blocking until TX done
  ─► 5 ms delayed RX re-arm, cancelled by the next send
```

The accumulator is the only part of the stick that checks frame structure:

- It slides byte by byte until it sees a TC primary header with the expected
  flags token, any SCID (`configure(0, acceptAllScid=true)`) and any VCID.
- The frame length comes from the header, and the frame must pass its
  CRC-16/CCITT FECF. Bytes that fail are discarded one at a time, with no
  event (`test_link_drops_unframed_bytes`).
- A header claiming more than 248 bytes raises
  `FrameDetectionSizeError(size)`, and one byte is discarded
  (`test_rejects_oversized_tc_frame`).
- With no free frame buffer it raises `NoBufferAvailable`, and the frame
  stays in the ring until the next host write
  (`test_reports_no_frame_buffer_available`,
  `test_link_recovers_after_frame_buffer_exhaustion`).
- TM frames, or any non-TC bytes the host writes, never reach the radio.

### Data path, radio → host (downlink)

<!-- markdownlint-disable MD013 -->

```text
SX126x DIO1 ─► Zephyr lora_recv_async callback (workqueue/ISR context)
  ─► strip 4-byte header ─► dataBufferManager buffer
  ─► PassThroughRouter ─► downlinkComQueue (depth 2) ─► ComStub
  ─► UART TX: copy into 2 KiB TX ring, ISR drains with uart_fifo_fill
     (ring full → whole frame dropped, OP_OK returned; 1 ms retry when USB takes 0 B)
```

<!-- markdownlint-enable MD013 -->

The downlink is an opaque relay. It does no framing or CRC check: every LoRa
packet the modem accepts (its PHY CRC passed) goes to the host, minus its
first 4 bytes. `receive()` does not check `size >= 4`, so a 0–3 byte packet
underflows `payload_size`. The port must reject packets that short.

### Control path (GDS)

```text
CDC ACM if00 ─► UART poll ─► ComCcsds.comStub ─► frameAccumulator (2 KiB)
  ─► TcDeframer (SCID 0x44, CRC) ─► SpacePacketDeframer ─► FprimeRouter
  ─► cmdDisp ─► component handler ─► cmdResponse
events/tlm ─► comQueue ─► SpacePacketFramer (APID seq count)
  ─► ComAggregator (fills one 1024-B TM data field, flushed at 100 Hz)
  ─► TmFramer (1024-B TM frame, CRC-16, 0x44 idle fill) ─► ComStub ─► if00
```

The recorded session shows 7 TC frames from the GDS (19–34 bytes, all
`0x2044…`, CRC ok) and 28 valid 1024-byte TM frames in 31,728 bytes.

**Finding: console text shares the control port.** The devicetree sets
`zephyr,console = &cdc_acm_uart0`, and `.config` has `CONFIG_UART_CONSOLE=y`
and `CONFIG_LOG_BACKEND_UART=y`. `printk`, Zephyr logs and F Prime's
`Os::Console` text event log all go out on `if00` between the TM frames. The
recorded session has `[Os::Console] EVENT: (16777218) … OpCodeCompleted …` in
the TM stream. The GDS copes because it resyncs on the CRC. The port should
send logs only to RTT and keep `if00` binary-only. This is a deliberate,
visible change (§8.4).

## 3. Feature-by-feature verdicts

### 3.1 Commands (48 in the dictionary)

<!-- markdownlint-disable MD013 MD060 -->

| Command | Opcode | Verdict | Depends on it | If dropped |
| --- | --- | --- | --- | --- |
| `CdhCore.cmdDisp.CMD_NO_OP` | `0x1000000` | **keep** | conftest boot check (`_booted` waits for `OpCodeCompleted`), every GDS test, `cmd_rtt_median_s` | Every GDS test fails in setup |
| `ReferenceDeployment.uhf.SET_FREQ(U32 freq_hz)` | `0x10017009` | **keep** | operators; `test_link_survives_valid_freq_change`, `test_link_breaks_after_mismatched_freq` | The stick's one operational command is gone |
| `ReferenceDeployment.bootloaderTrigger.ARM_BOOTLOADER(U32 key)` | `0x1001e000` | **keep** | `scripts/remote-flash.sh`, 3 one-board tests | No remote reflash |
| `ReferenceDeployment.bootloaderTrigger.TRIGGER_BOOTLOADER(U32 key)` | `0x1001e001` | **keep** | same | same |
| `CdhCore.cmdDisp.CMD_NO_OP_STRING` | `0x1000001` | drop | `test/one-board/command_measure.py` only (a metric, not a test) | That metric switches to `CMD_NO_OP` (§8.5) |
| `CdhCore.fatalHandler.RESTART` | `0x1007000` | drop | nothing in the repo | No reboot by command; unplugging or BOOTSEL still works (§8.3) |
| `uhf.CONTINUOUS_WAVE(U16 s)` | `0x10017008` | drop | nothing in the repo | No CW test tone for RF bench checks (§8.3) |
| `uhf.TRANSMIT(TransmitState)` | `0x1001700a` | drop | nothing | The stick always transmits, as it does at boot today |
| `uhf.*_PRM_SET` / `*_PRM_SAVE` (SF, CR, BW TX/RX) | `0x10017000`–`07` | drop | nothing; `prmDb` has no filesystem, so SAVE can never persist | Radio settings become build-time constants (as the defaults already are) |
| `prmDb.PRM_SAVE_FILE` / `PRM_LOAD_FILE` / `PRM_COMMIT_STAGED` | `0x10018000`–`02` | drop | nothing; there is no filesystem | nothing |
| `cmdDisp.CMD_TEST_CMD_1`, `CMD_CLEAR_TRACKING` | | drop | nothing | nothing |
| `events.SET_EVENT_FILTER`, `SET_ID_FILTER`, `DUMP_FILTER_STATE` | | drop | nothing | nothing |
| `health.HLTH_*` (3) | | drop | nothing | nothing |
| `version.ENABLE`, `version.VERSION` | | drop | nothing | nothing |
| `tlmSend.*` (10) | | drop | nothing | nothing |
| `*.comQueue.FLUSH_QUEUE` / `FLUSH_ALL_QUEUES` / `SET_QUEUE_PRIORITY` (×3 instances) | | drop | nothing | nothing |

<!-- markdownlint-enable MD013 MD060 -->

Kept commands answer with the normal F Prime command response (`OK`,
`VALIDATION_ERROR`, `EXECUTION_ERROR`) through `OpCodeCompleted` /
`OpCodeError`. `send_and_assert_command` relies on that.

### 3.2 Events (104 in the dictionary)

<!-- markdownlint-disable MD013 MD060 -->

| Event | ID | Verdict | Depends on it |
| --- | --- | --- | --- |
| `CdhCore.cmdDisp.OpCodeCompleted(opcode)` | `0x1000002` | **keep** | conftest boot check, `send_and_assert_command` |
| `CdhCore.cmdDisp.OpCodeError(opcode, response)` | `0x1000003` | **keep** | `send_and_assert_command` failure path |
| `CdhCore.cmdDisp.OpCodeDispatched` | `0x1000001` | **keep** | GDS command history (cheap) |
| `CdhCore.cmdDisp.NoOpReceived` | `0x1000007` | keep (cheap) | GDS operator view |
| `CdhCore.cmdDisp.InvalidCommand`, `MalformedCommand` | `0x1000005`, `04` | **keep** | an operator sending a dropped command must see why |
| `dataFrameAccumulator.FrameDetectionSizeError(size)` | `0x1001a001` | **keep** | `test_rejects_oversized_tc_frame` (checks the arg) |
| `dataFrameAccumulator.NoBufferAvailable` | `0x1001a000` | **keep** | `test_reports_no_frame_buffer_available` |
| `bootloaderTrigger.BootloaderArmed`, `KeyRejected`, `NotArmed`, `EnteringBootloader` | `0x1001e000`–`03` | **keep** | bootloader tests, remote-flash |
| `bootloaderTrigger.BootloaderUnsupported` | `0x1001e004` | drop on v2 | STM32 test only (v3, out of scope) |
| `uhf.SendFailed(status)`, `ConfigurationFailed(mode)` | `0x10017001`, `00` | **keep** | `assert_no_warnings` must still see radio faults |
| `uhf.AllocationFailed(size)` | `0x10017002` | keep (behavior only) | the downlink's "no buffer" fault; rename is fine if tests don't name it (they don't) |
| `version.FrameworkVersion` / `ProjectVersion` | `0x1003000`, `01` | drop | nothing: the boot check uses `CMD_NO_OP` (§8.1) |
| `fatalAdapter.AF_ASSERT_*`, `health.*`, `prmDb.*`, `tlmSend.*`, `events.*`, `rateGroup*.*`, `*ComQueue.*`, `*BufferManager.*`, `tcDeframer.*`, `spacePacket*.*`, `apidManager.*`, `fprimeRouter.*` | | drop | Internal to the machinery being removed. A port fault shows as a reboot (see FatalHandler) or as one of the kept events |

<!-- markdownlint-enable MD013 MD060 -->

`assert_no_warnings` fails on any WARNING_LO, WARNING_HI or FATAL event.
Every event the port emits keeps the severity it has today.

### 3.3 Telemetry (59 channels, 6 packets)

<!-- markdownlint-disable MD013 MD060 -->

| Channel | ID | Verdict | Depends on it |
| --- | --- | --- | --- |
| `CdhCore.cmdDisp.CommandsDispatched` | `0x1000000` | **keep** | `test_downlinks_telemetry`, `headroom_measure` |
| `uhf.LastRssi`, `uhf.LastSnr` | `0x10017003`, `04` | **keep** | `headroom_measure` (`rssi_dbm`, `snr_db`); operators judging the link |
| `uhf.SendFailures` | `0x10017002` | **keep** | `headroom_measure` (`send_failures`); #29 |
| `uhf.BytesSent`, `uhf.BytesReceived` | `0x10017001`, `00` | keep (cheap) | operators |
| `uplinkComQueue.buffQueueDepth` | `0x10004001` | keep (behavior only) | `headroom_measure` (`uplink_queue_depth_peak`). Report the uplink queue depth under this name, or change the metric |
| `version.FrameworkVersion` | `0x1003000` | drop | nothing (§8.1) |
| `commsBufferManager.HiBuffs/NoBuffs`, `rateGroup*.RgMaxTime/RgCycleSlips`, `events.EventsDropped` | | drop | `headroom_measure` metrics only. They measure the F Prime machinery itself, so they are ignored (§8.5) |
| everything else (health, buffer managers, comQueue depths, version library/custom, tlmSend config) | | drop | nothing |

<!-- markdownlint-enable MD013 MD060 -->

Packets: the port sends each channel as its own `FW_PACKET_TELEM` packet,
which the GDS always decodes (§8.2). `TlmPacketizer` and its packet set are
dropped.

### 3.4 F Prime components

<!-- markdownlint-disable MD013 MD060 -->

| Component | Verdict | Reason |
| --- | --- | --- |
| `ZephyrUartDriver` ×2 | keep (behavior only) | USB CDC ACM I/O. Keep RX backpressure (stop reading USB when full), and drop a whole TX frame, never part of one, when the host doesn't read |
| `ComStub` (data), `PassThroughRouter` ×2, `BufferManager` ×3 | drop | Glue. Replace with fixed buffers / channels |
| `FrameAccumulator` + `CcsdsTcFrameDetector` (data) | keep (behavior only) | The relay's only frame check: TC header, any SCID/VCID, length ≤ 248, CRC-16 |
| `ComQueue` uplink (16) / downlink (2) | keep (behavior only) | Buffering while LoRa is busy. Depth 16 + 1 in flight is test-visible (`UPLINK_FRAME_BUFFERS = 17`). Drops the APID logic and `fprime-comqueue-raw-buffer-apid.patch` |
| `Zephyr.LoRa` (`uhf`) | keep (behavior only) | See §4 for the radio settings to match |
| `CdhCore.cmdDisp` | keep (behavior only) | Opcode → handler table for 4–6 commands, plus the response events |
| `CdhCore.events`, `ComCcsds.comQueue` | keep (behavior only) | One small serializer and queue for events and telemetry |
| ComCcsds TC deframe chain (`frameAccumulator`, `tcDeframer`, `spacePacketDeframer`, `fprimeRouter`) | keep (behavior only) | Decode GDS TC frames (SCID 0x44) → space packet → command packet |
| ComCcsds TM chain (`spacePacketFramer`, `apidManager`, `aggregator`, `framer`) | keep (behavior only) | 1024-byte TM frames with CRC-16 and 0x44 idle fill; per-APID sequence counts |
| `BootloaderTrigger` | keep | Key = last 4 bytes of the HWINFO chip ID (big-endian) = last 8 hex digits of the USB serial; 30 s arm window; 500 ms delay so the event leaves before `reset_usb_boot(0, 0)` |
| `FatalHandler` + `AssertFatalAdapter` | keep (behavior only) | An internal fault must reboot the stick: the HIL suite detects that as re-enumeration. In Rust: a panic handler that logs over RTT and resets |
| `ActivityLeds` | drop on v2 | v2's devicetree has no `heartbeat-led` / `activity-led` aliases, so the component compiles to a no-op today. Needed for the v3 |
| `Svc.Version` | drop | The boot check uses `CMD_NO_OP` (§8.1) |
| `Health`, `PrmDb`, `TlmPacketizer`, `PassiveTextLogger`, `RateGroupDriver`, `ActiveRateGroup` ×2, `ZephyrRateDriver`, `ZephyrTime` | drop | No ping targets that matter; no filesystem; per-channel packets replace the packetizer; logs go to RTT; Embassy tasks replace rate groups. Event timestamps can come from the uptime clock |

<!-- markdownlint-enable MD013 MD060 -->

### 3.5 Zephyr features in use

<!-- markdownlint-disable MD013 MD060 -->

| Feature | Config / source | Verdict for Embassy |
| --- | --- | --- |
| USB device stack (`USB_DEVICE_STACK_NEXT`), two CDC ACM functions with IAD (`code_triple` 0xEF/0x02/0x01) | `Main.cpp`, dts | **keep**: `embassy-usb` with two `CdcAcmClass` |
| VID `0x0028`, PID `0x000F` (dev-only IDs), max power 100 mA, no remote wakeup | `prj.conf`, `Kconfig` | keep identical |
| Product "Ground Radio Controller", manufacturer "F Prime" (the Kconfig default, never overridden) | `Kconfig` | keep identical: `test/bench.py` finds ports at `/dev/serial/by-id/usb-F_Prime_Ground_Radio_Controller_<serial>-if00` / `-if02` |
| Serial number = HWINFO chip ID, hex (`CONFIG_HWINFO_RPI_PICO_CHIP_ID`) | `prj.conf` | keep identical: `bench.toml` and the bootloader key depend on it. Check that embassy-rp's unique-ID read produces the same string |
| CDC ACM TX: 64-byte buffers, `CDC_ACM_TX_DELAY_MS=100`, resume-after-suspend fix | `.config`, `zephyr-cdc-acm-resume-tx.patch` | keep the behavior: queued TX must go out after resume (`test_link_delivers_after_usb_suspend`) |
| SX126x driver (`LORA_SX126X`) on SPI1 at 562.5 kHz, NSS GPIO9, RESET GPIO6, BUSY GPIO14, DIO1 GPIO15, TXEN GPIO21, RXEN GPIO20 | v2 `hardware.dtsi` | keep: `lora-phy` or a thin driver |
| DIO3 TCXO 1.8 V, 4 ms start-up; `rx-boosted`; `rf_pwr_en` GPIO18 driven high at boot | v2 `hardware.dtsi` | keep identical |
| Driver patches: busy-spin, wake-up BUSY delay, idle in `STDBY_XOSC` | `patches/zephyr-sx126x-*.patch`, `zephyr-sx12xx-xosc-idle.patch` | keep the behavior. Each is worth throughput or correctness (the wake-up race made `SET_FREQ` fail ~40% on the v5e) |
| GPIO, pinctrl, SPI | `prj.conf` | embassy-rp HAL |
| `hwinfo`, `sys_reboot`, `pico/bootrom` `reset_usb_boot` | `BootloaderTrigger`, `FatalHandler` | embassy-rp `rom_data::reset_to_usb_boot`, `SCB::sys_reset` |
| SEGGER RTT log backend (4 KiB up buffer, drop mode) | `prj.conf` | `defmt-rtt` (or `tracing` → RTT, item 9) |
| `DEBUG_THREAD_INFO`, `INIT_STACKS`, `arch_cpu_idle` symbol | `prj.conf`, `test/two-board/probe_measure.py` | optional: `probe_measure` samples the PC for `arch_cpu_idle` and reads painted stacks. Provide an idle symbol (the executor's WFE) and a stack paint if cheap; otherwise ignore the metric (§8.5) |
| UART console on `if00`, `LOG_BACKEND_UART`, `printk` | dts `chosen`, `.config` | drop: see the finding in §2 |
| Dynamic thread pool (13 × 8 KiB), libc malloc, C++14, kernel mem pool, `RING_BUFFER` | `prj.conf` | drop: static allocation |
| `k_work_delayable` (RX re-arm 5 ms, UART TX retry 1 ms) | LoRa, UART driver | Embassy timers in tasks |

<!-- markdownlint-enable MD013 MD060 -->

## 4. Radio settings the port must match

The v3 peer (current firmware, SX1276) and the satellites must still hear the
port, so these are not up for redesign:

- 437.4 MHz at boot (`LoRaConfig::DEFAULT_FREQ`); `SET_FREQ` retunes RX at once
  and every later TX.
- SF7 or SF8 (the spike targets both; CI images run SF8, see
  `step1-findings.md`), BW 125 kHz TX and RX, CR 4/5, preamble 8, 23 dBm into
  the E22-400M30S.
- Zephyr's `lora_modem_config` defaults: explicit header, payload CRC on, IQ
  not inverted, `public_network = false` (private sync word). Check the exact
  SX126x sync-word register value the Zephyr driver writes and use it.
- 4-byte all-zero payload header on TX, stripped on RX. Its size must match
  flight `LoRaCfg::HEADER`.
- Max LoRa payload 252 bytes = 248-byte TC frame + 4-byte header.
- After each send the radio goes back to RX 5 ms later, unless another send
  starts first (`fprime-zephyr-lora-deferred-rx-rearm.patch`). The radio does
  not listen during that window.
- A failed send (such as a TX-done timeout, -11) drops the frame, counts it in
  `SendFailures`, raises `SendFailed` and keeps the uplink running
  (`fprime-zephyr-lora-send-failed-recover.patch`). It must never stop the
  queue.

## 5. Behavior the HIL tests pin

<!-- markdownlint-disable MD013 MD060 -->

| Behavior | Test(s) |
| --- | --- |
| Junk around TC frames is discarded silently | `test_link_drops_unframed_bytes` |
| Frames > 248 B rejected, `FrameDetectionSizeError(len)` | `test_rejects_oversized_tc_frame` |
| 17 max-size frames buffered; the 18th raises `NoBufferAvailable`, and the link recovers | `test_reports_no_frame_buffer_available`, `test_link_delivers_burst_that_fills_uplink_buffers`, `test_link_recovers_after_frame_buffer_exhaustion` |
| Any SCID and VCID are relayed | `test_link_allows_different_scids_and_vcids` |
| Back-to-back frames in one USB write all go out, without waiting for a later write | `test_link_one_to_two_back_to_back_packets`, `test_link_delivers_gds_command_burst` |
| An unread data port drops frames, never stalls, and resumes | `test_link_recovers_after_unread_data_port` |
| TX queued during USB suspend goes out on resume | `test_link_delivers_after_usb_suspend` |
| Frequency change works; a 35 kHz mismatch breaks the link | `test_link_survives_valid_freq_change`, `test_link_breaks_after_mismatched_freq` |
| Command round trip median < 0.5 s (0.12 s today, set by the 100 Hz aggregator flush) | `test_command_round_trip_is_fast` |
| Bootloader key check, arm window, BOOTSEL entry | the four `test_bootloader_*` / `test_enter_bootloader_*` tests |
| No reboot during any test; no WARNING or FATAL event during link tests | conftest re-enumeration check, `assert_no_warnings` |
| Rate ≥ 607.1 / 604.5 B/s, 64-frame streams, ping-pong < 60 s | `throughput_measure.py`, `long_test.py` |

<!-- markdownlint-enable MD013 MD060 -->

Tests use the full dictionary names (`ReferenceDeployment.dataFrameAccumulator.*`,
`ReferenceDeployment.uhf.SET_FREQ`, `CdhCore.cmdDisp.CMD_NO_OP`, …). If the
generated dictionary keeps these names and IDs, no test needs to change.
Renaming anything is a test change, and the spike report has to list it.

## 6. The written subset to implement

**Control port (`if00`), binary only:**

- Uplink: TC frame (SCID 0x44, CRC-16) → space packet → command packet
  (opcode U32, seq U32, args).
- Commands: `CMD_NO_OP`, `SET_FREQ(U32)`, `ARM_BOOTLOADER(U32)`,
  `TRIGGER_BOOTLOADER(U32)`.
- Events: `OpCodeDispatched`, `OpCodeCompleted`, `OpCodeError`,
  `InvalidCommand`, `MalformedCommand`, `NoOpReceived`,
  `FrameDetectionSizeError`, `NoBufferAvailable`, the four bootloader events,
  `SendFailed`, `ConfigurationFailed`, and a downlink no-buffer event.
- Telemetry: `CommandsDispatched`, `LastRssi`, `LastSnr`, `SendFailures`,
  `BytesSent`, `BytesReceived`, uplink queue depth, each in its own
  `FW_PACKET_TELEM` packet.
- Downlink: event/telemetry packets → space packets with per-APID sequence
  counts → 1024-byte TM frames (CRC-16, 0x44 idle fill), flushed within
  10 ms of a packet.
- Same opcodes, event IDs, channel IDs and names as today's dictionary.

**Data port (`if02`):** the relay in §2 with the limits in §4 and §5.

**Board:** USB descriptors and serial as in §3.5; RTT logging; reset on panic.

Everything else listed in §3 is left out.

## 7. Baseline to compare against

v2 image (`build-hil-proves_radio_stick_v2/zephyr/zephyr.elf`, built
2026-12-03):

<!-- markdownlint-disable MD013 MD060 -->

| | Bytes |
| --- | ---: |
| text (flash) | 440,284 |
| data | 4,460 |
| bss (static RAM) | 238,542 |

<!-- markdownlint-enable MD013 MD060 -->

Project-owned firmware source (non-blank lines across the stick's components,
deployment, config, and the patched fprime-zephyr LoRa and UART drivers):
2,148. F Prime, fprime-zephyr and Zephyr themselves are on top of that.

## 8. Review decisions

1. **`FrameworkVersion` is not needed.** The GDS setup wait was replaced by
   the `CMD_NO_OP` → `OpCodeCompleted` boot check in `test/conftest.py`.
   `Svc.Version` and its event and channel are dropped. `test/README.md`
   still describes the old setup and should be updated.
2. **Telemetry goes out one channel per packet.** The GDS always registers
   its channel decoder for `FW_PACKET_TELEM`, and registers the packet
   decoder for `FW_PACKET_PACKETIZED_TLM` only when packets are defined
   (`fprime_gds/common/pipeline/encoding.py`). Per-channel packets decode
   whatever the dictionary declares, so `TlmPacketizer` is dropped with no
   GDS risk.
3. **`CONTINUOUS_WAVE` and `RESTART` are dropped** unless an operator objects.
   `CONTINUOUS_WAVE` keys the radio with a steady tone for RF bench checks.
   `RESTART` reboots the stick by command. Nothing in the repo uses either.
   A reboot is still available through unplugging or the BOOTSEL flow.
4. **Logs go to RTT only.** On `if00` the text lines are mostly copies of
   events the GDS already receives as binary event packets (`Os::Console
   EVENT: …`), plus a few boot lines such as the LoRa settings. RTT over the
   probe (`make attach1`) already carries the same logs. A stick in the
   field with no probe loses only those duplicate text lines. If boot
   settings must be visible without a probe, send them as an event.
5. **Metrics tied to F Prime internals are ignored** when they no longer make
   sense: rate-group time and slips, comms buffer peaks, `EventsDropped`, and
   `CMD_NO_OP_STRING` in `command_measure.py` (switch it to `CMD_NO_OP`).
   CPU idle and stack use still make sense; the port reports them if it can
   do so cheaply, and otherwise they are ignored too.
