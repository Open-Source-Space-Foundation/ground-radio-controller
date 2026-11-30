# HIL runner

`hil-runner.yml` turns a Raspberry Pi into the HIL bench's self-hosted GitHub
Actions runner (label `grc-hil`), which the `hil` CI job runs on. It does
steps 1–3 of [Runner setup](../test/README.md#runner-setup-linux).

> [!WARNING]
> Once the runner is registered, the `hil` job flashes the sticks and keys
> both radios on every push. Fit at least 40 dB of attenuation first
> ([test/README.md](../test/README.md)).

## What it sets up

- **Nix** 2.35.6, multi-user, unless a Nix (upstream or Determinate) is
  already installed. Either way, `/etc/nix/nix.custom.conf` turns on flakes
  and collects garbage when free space drops below 2 GiB.
- **udev rules** (`files/99-grc-hil.rules`) that give `plugdev` the sticks,
  the probes and the RP2350 bootloader, and keep ModemManager off the sticks.
- **A `runner` user** with no login shell and no password, in `plugdev`. Its
  home `/home/runner` holds the runner and `bench.toml`.
- **A USB controller reset**, `/usr/local/sbin/grc-hil-reset-usb`, which
  rebinds the driver of the controller at `usb_controller` (set it in the
  inventory). A sudo rule lets `runner` run it, with no arguments, and nothing
  else. The hil job runs it through `make recover` when a stick or probe is off
  USB or a probe does not answer: the Pi's controller can stop enumerating
  everything on it, or leave the probes on USB without answering. Leave
  `usb_controller` unset and neither is installed.
- **A USB power cycle**, `/usr/local/sbin/grc-hil-cycle-usb-power`, which
  switches the ports of the hubs in `usb_power_hubs` off and on with
  `uhubctl` (installed with it). A sudo rule lets `runner` run it, with no
  arguments. `make recover` runs it when the stick and controller resets
  leave a fault, since a probe can stop enumerating and only losing power
  brings it back. On a Pi 4 the four ports switch together, so it restarts
  the sticks too. Leave
  `usb_power_hubs` unset and neither is installed. With neither this nor the
  controller reset, the runner service also sets `NoNewPrivileges`, which
  blocks sudo.
- **The runner** in `/home/runner/actions-runner`, registered to this
  repository and run by systemd as `actions-runner.service`. Every job gets
  `BENCH=/home/runner/bench.toml` and Nix on its `PATH`.

The runner runs as its own user because every job runs code from the branch
that triggered it. With sudo for only the USB reset and power cycle, a job
can't change the Pi's setup, the udev rules or the runner, and it isn't a Nix
trusted user, so it can't put anything in the store that other users trust.

## Run it

You need:

- 64-bit Raspberry Pi OS (Lite is enough), with SSH and a sudo user.
- `gh` logged in as an admin of the repository, which fetches the
  registration token.
- The bench file: the repo's `bench.toml` by default.

```sh
cd ansible
cp inventory.example.yml inventory.yml   # set the Pi's address and your user
ansible-playbook hil-runner.yml --ask-become-pass
```

The playbook applies the udev rules to boards already plugged in, so nothing
needs replugging. Before the job runs on its own, flash and test once by hand
as the runner user, from a checkout in its home:

```sh
sudo -u runner -H env PATH=/nix/var/nix/profiles/default/bin:/usr/bin:/bin \
  BENCH=/home/runner/bench.toml bash
```

Running the playbook again is safe. A change to the runner's environment or
service restarts the runner, which stops any job it is running, so run it
while the bench is idle. The runner updates itself; the playbook installs a
version only the first time.
