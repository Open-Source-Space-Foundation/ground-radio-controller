# Ground Radio Controller

A USB radio stick that relays bytes between a ground computer and a satellite
over LoRa, and takes a few commands from the F Prime GDS.

## Language

**Stick**:
One radio board (v2, v3 or the v5e configured as a ground station) plugged
into the ground computer over USB.
_Avoid_: Dongle, modem, device

**Control port**:
The stick's first USB serial port (`if00`). It carries F Prime commands,
events and telemetry to and from the GDS.
_Avoid_: Command port, console

**Data port**:
The stick's second USB serial port (`if02`). It carries opaque frame bytes
that the stick relays over LoRa.
_Avoid_: Radio port, payload port

**GDS**:
The F Prime ground data system that operators use to command the stick and
read its telemetry.
_Avoid_: Ground station software

**Uplink**:
The direction from the data port to the radio, toward the satellite.
_Avoid_: TX path, upstream

**Downlink**:
The direction from the radio to the data port, from the satellite.
_Avoid_: RX path, downstream

**TC frame**:
A CCSDS telecommand frame written to the data port. The stick detects its
boundaries and relays it as one LoRa packet.
_Avoid_: Packet (when meaning the frame), uplink message

**TM frame**:
A fixed 1024-byte CCSDS telemetry frame the stick writes to the control port
for the GDS.
_Avoid_: Telemetry packet

**Link header**:
The four all-zero bytes on every LoRa packet that the downlink strips.
_Avoid_: Preamble (that is the LoRa preamble)

**Frame pool**:
The fixed set of buffers that hold uplink frames waiting for the radio.
Running out is reported as `NoBufferAvailable`.
_Avoid_: Frame buffers, queue

**Arm-then-trigger**:
The two-step command flow that enters the USB DFU bootloader: arm with a key,
then trigger within the arm window.
_Avoid_: Reboot command

**Spike**:
The proof (#74) that the stick firmware can be Rust on Embassy; it replaced
the F Prime firmware on Zephyr.
_Avoid_: Migration, port (until a go decision)

**Bench**:
The hardware-in-the-loop setup of real sticks that runs the HIL tests.
_Avoid_: Test rig
