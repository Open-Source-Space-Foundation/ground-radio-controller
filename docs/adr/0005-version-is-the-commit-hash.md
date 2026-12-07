---
status: proposed
---
# The firmware version is the commit hash, and builds are reproducible

The version is the full commit hash (`<hash>-dirty` for an unclean tree),
passed in by the build system and never read from `.git` or the clock. Builds
embed no paths or timestamps, and CI builds twice in different directories and
compares. This lets anyone tell exactly which source runs on a stick;
`Svc.Version` is dropped. The hash is logged on RTT at boot and kept in a
static in flash.
