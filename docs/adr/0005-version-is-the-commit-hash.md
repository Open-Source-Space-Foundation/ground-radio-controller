---
status: accepted
---

# The firmware version is the commit hash, and builds are reproducible

The version is the full commit hash (`<hash>-dirty` for an unclean tree),
passed in by the build system and never read from `.git` or the clock. Builds
embed no paths or timestamps, and CI builds twice in different directories and
compares. The hash is logged on RTT at boot and kept in `.rodata.grc_version`
in flash.

Operators also read the version and board name over the control port without a
debug probe. The legacy `Svc.Version` component is replaced by
`CdhCore.version`. When the control port connects after boot, the stick emits
`CdhCore.version.BootVersion` and the `CdhCore.version.FirmwareVersion`
telemetry channel once. Sending `CdhCore.version.VERSION` emits
`CdhCore.version.FirmwareVersion`, `CdhCore.version.BoardName`, and the
`CdhCore.version.FirmwareVersion` telemetry channel again.

The event formats are stable for scripts to parse, and `<release_name>` matches
`crates/boards.toml`.

- `CdhCore.version.FirmwareVersion`: `firmware=<hash>`
- `CdhCore.version.BoardName`: `board=<release_name>`
- `CdhCore.version.BootVersion`: `boot board=<release_name> firmware=<hash>`
