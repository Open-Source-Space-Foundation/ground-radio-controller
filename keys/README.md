# Firmware Signing Keys

GRC firmware updates delivered over USB DFU carry an appended 64-byte Ed25519
signature over the SHA-512 digest of the padded firmware binary
(`embassy-boot` with `ed25519-salty`).

Each board has its own keypair so a firmware image built for one board cannot
be flashed onto another.

## Key tiers

- **`keys/dev/<board>.pub`**: Committed non-production public keys derived
  deterministically by `scripts/sign-firmware.py --dev <board>`. Used for local
  builds, pull requests, and the HIL bench so signature verification is tested
  on every PR without requiring production secrets.
- **`keys/prod/<board>.pub`**: Committed production public keys. Nix builds
  the release bootloaders and factory images from them (`nix build
  .#release-<board>`), so no build ever needs a seed.
  `scripts/sign-release-assets.py` refuses a seed that does not match. The
  corresponding 32-byte hex private seeds live only in GitHub Actions
  repository secrets, and only the release job's signing step, which runs no
  third-party code, reads them. The seeds of the keys committed now were in
  the environment of every release build up to v3.0.0 (#128), so until they
  are replaced, no release's bootloader should go on a field stick:
  - `GRC_SIGNING_KEY_V1`
  - `GRC_SIGNING_KEY_V2`
  - `GRC_SIGNING_KEY_V3`
  - `GRC_SIGNING_KEY_V5E`

## Provisioning production keys

Generate one keypair per board on a trusted machine:

```sh
scripts/sign-firmware.py keygen
```

Store `seed_hex` in the matching GitHub Actions repository secret (and back it
up in your password manager), and commit the raw 32-byte public key as
`keys/prod/<board>.pub`:

```sh
GRC_SIGNING_KEY_V2=<seed_hex> \
  scripts/sign-firmware.py pubkey --key-env GRC_SIGNING_KEY_V2 keys/prod/v2.pub
```
