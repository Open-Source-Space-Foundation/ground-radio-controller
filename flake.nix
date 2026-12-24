{
  description = "Dev environment for the ground radio controller firmware";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    crane.url = "github:ipetkov/crane";
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      crane,
      ...
    }:
    let
      systems = [
        "aarch64-darwin"
        "x86_64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
      forAll =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [ rust-overlay.overlays.default ];
            }
          )
        );

      # The compiler the firmware builds with, read from rust-toolchain.toml.
      rustToolchain = pkgs: pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;

      # How the firmware links: the memory layout and the defmt sections. They
      # are set here and not in .cargo/config.toml, because a cargo that finds
      # rustflags in the environment ignores the ones in its config, and the
      # build needs the environment for its own flags. The linker is named here
      # too: rustc 1.100 linked with rust-lld and skipped the flip-link that
      # .cargo/config.toml names, so the stack stayed above .bss and the v2
      # never enumerated.
      firmwareLinkFlags = "-C linker=flip-link -C link-arg=--nmagic -C link-arg=-Tlink.x -C link-arg=-Tdefmt.x";

      # Kani is not in nixpkgs. This unpacks the release bundle the way
      # `cargo kani setup` would, and links the nightly it was built against,
      # so nothing is downloaded or installed outside the store. Built on
      # aarch64-darwin and by CI on x86_64-linux.
      kani =
        pkgs:
        let
          version = "0.68.0";
          bundles = {
            aarch64-darwin = {
              target = "aarch64-apple-darwin";
              hash = "sha256-pdOaXV50glOlU6pi8pXGw5coeSeijl4yaR1/8u2gw5g=";
            };
            x86_64-linux = {
              target = "x86_64-unknown-linux-gnu";
              hash = "sha256-MuK0hNc+3gu/ZKLPCHnEJZQiSX2K7E7mfUSN6a54Q9M=";
            };
          };
          bundle = bundles.${pkgs.stdenv.hostPlatform.system} or null;
          # The nightly named in the bundle's `rust-toolchain-version`.
          toolchain = pkgs.rust-bin.nightly."2026-08-21".default.override {
            extensions = [
              "rustc-dev"
              "llvm-tools"
              "rust-src"
            ];
          };
        in
        if bundle == null then
          null
        else
          pkgs.stdenv.mkDerivation {
            pname = "kani";
            inherit version;
            src = pkgs.fetchurl {
              url = "https://github.com/model-checking/kani/releases/download/kani-${version}/kani-${version}-${bundle.target}.tar.gz";
              inherit (bundle) hash;
            };
            sourceRoot = "kani-${version}";
            nativeBuildInputs = pkgs.lib.optional pkgs.stdenv.hostPlatform.isLinux pkgs.autoPatchelfHook;
            buildInputs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
              pkgs.stdenv.cc.cc.lib
              pkgs.zlib
            ];
            dontFixup = pkgs.stdenv.hostPlatform.isDarwin;
            # kani-compiler links librustc_driver, which the nightly carries.
            preFixup = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
              addAutoPatchelfSearchPath ${toolchain}/lib
            '';
            installPhase = ''
              mkdir -p $out/bin $out/kani-${version}
              cp -r . $out/kani-${version}
              ln -s ${toolchain} $out/kani-${version}/toolchain
              # goto-cc preprocesses with a tool named gcc.
              ln -s ${pkgs.stdenv.cc}/bin/cc $out/kani-${version}/bin/gcc
              for name in cargo-kani kani; do
                cat > $out/bin/$name <<EOF
              #!${pkgs.runtimeShell}
              export KANI_HOME=$out
              export PATH=$out/kani-${version}/bin:${toolchain}/bin:\$PATH
              exec -a $name $out/kani-${version}/bin/kani-driver "\$@"
              EOF
                chmod +x $out/bin/$name
              done
            '';
          };

      # fpp-to-dict, the FPP tool that writes dictionary.json from dictionary/.
      # It is not in nixpkgs. The release is a jar in the fprime-fpp wheel, so
      # this unpacks the wheel and runs the jar on a JDK.
      fpp =
        pkgs:
        pkgs.stdenvNoCC.mkDerivation rec {
          pname = "fpp";
          version = "3.4.0";
          src = pkgs.fetchurl {
            url = "https://files.pythonhosted.org/packages/py3/f/fprime-fpp/fprime_fpp-${version}-py3-none-any.whl";
            sha256 = "3412bfed70362e75b2db5b0b6e50640e4d72784870bf85c1140ca859c224ecc1";
          };
          nativeBuildInputs = [
            pkgs.unzip
            pkgs.makeWrapper
          ];
          unpackCmd = "unzip -q $curSrc";
          sourceRoot = ".";
          installPhase = ''
            mkdir -p $out/share/fpp $out/bin
            cp fprime_fpp/fpp.jar $out/share/fpp/fpp.jar
            # The wheel's launcher names the subcommand after the executable.
            for tool in to-dict; do
              makeWrapper ${pkgs.jdk25_headless}/bin/java $out/bin/fpp-$tool \
                --add-flags "--sun-misc-unsafe-memory-access=allow --enable-native-access=ALL-UNNAMED -jar $out/share/fpp/fpp.jar $tool"
            done
          '';
        };

      # The pinned nightly for Miri and cargo-fuzz. It never builds the
      # firmware, and only the `nightly` dev shell has it.
      rustNightly =
        pkgs:
        pkgs.rust-bin.nightly."2026-12-01".default.override {
          extensions = [
            "miri"
            "rust-src"
          ];
        };

      rustTools =
        pkgs:
        with pkgs;
        [
          (rustToolchain pkgs)
          flip-link
          taplo
          cargo-nextest
          cargo-deny
          cargo-machete
          cargo-mutants
          cargo-bloat
          cargo-binutils
          cargo-spellcheck
          cargo-llvm-cov
        ]
        ++ [ (fpp pkgs) ]
        ++ pkgs.lib.optional (kani pkgs != null) (kani pkgs);

      # The Rust workspace: a build of the portable crates for the host, the
      # checks CI runs, and the v2 firmware. The commit hash is the firmware
      # version (architecture section 10); evaluation fails without one.
      rustBuild =
        pkgs:
        let
          craneLib = (crane.mkLib pkgs).overrideToolchain (rustToolchain pkgs);
          src = pkgs.lib.fileset.toSource {
            root = ./.;
            fileset = pkgs.lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./rust-toolchain.toml
              ./rustfmt.toml
              ./clippy.toml
              ./taplo.toml
              ./deny.toml
              ./.cargo
              ./crates
              ./keys/dev
              ./keys/prod
              ./scripts/sign-firmware.py
              ./scripts/make-factory-image.py
              # Read by a test in grc-ccsds.
              ./research/bench/gds-session
            ];
          };
          common = {
            inherit src;
            strictDeps = true;
          };
          # The portable crates: a plain cargo command runs `default-members`
          # of Cargo.toml.
          host = common;
          cargoArtifacts = craneLib.buildDepsOnly host;
          # The shared board code on the host, its own run as in `make rust-test`.
          board = common // {
            cargoExtraArgs = "--locked -p grc-board";
            # The debug profile, as `make rust-test` runs it. The release
            # profile is the firmware's (fat LTO), which puts every defmt
            # string of the test binary into one object: past the 255
            # sections a Mach-O binary can have, so it fails on a Mac.
            CARGO_PROFILE = "dev";
          };
          boardArtifacts = craneLib.buildDepsOnly board;
          # The sticks (crates/boards.toml): the crate, the probe-rs chip and
          # the UF2 family of each.
          boards = builtins.fromTOML (builtins.readFile ./crates/boards.toml);
          # `tier` is "dev" or "prod": which committed `keys/<tier>/<board>.pub`
          # the bootloader accepts DFU images signed for. Both build from
          # public keys only, so no signing seed is ever in the build. The key
          # is picked by GRC_BOOT_PUBKEY, not the `prod-keys` feature, so the
          # two tiers compile the same code and differ only in the key bytes
          # and what moves with them: HIL boots the dev one.
          bootloaderArgs =
            tier: board:
            let
              b = boards.${board};
              featureFlags = pkgs.lib.optionalString (
                b ? bootloader_features
              ) " --no-default-features --features ${b.bootloader_features}";
            in
            common
            // {
              pname = "${b.bootloader_crate}-${board}${pkgs.lib.optionalString (tier == "prod") "-prod"}";
              version = "0.0.0";
              cargoExtraArgs = "-p ${b.bootloader_crate}${featureFlags} --target thumbv8m.main-none-eabihf";
              nativeBuildInputs = [
                pkgs.flip-link
                pkgs.gcc-arm-embedded
              ]
              ++ pkgs.lib.optional (b ? uf2_family) pkgs.picotool;
              doCheck = false;
              cargoArtifacts = null;
              doInstallCargoArtifacts = false;
              preBuild = ''
                export CARGO_TARGET_THUMBV8M_MAIN_NONE_EABIHF_RUSTFLAGS="${firmwareLinkFlags} --remap-path-prefix=$PWD=/src --remap-path-prefix=$CARGO_HOME=/cargo''${cargoVendorDir:+ --remap-path-prefix=$cargoVendorDir=/vendor}"
                export GRC_BOOT_PUBKEY=$PWD/keys/${tier}/${board}.pub
              '';
              installPhaseCommand = ''
                mkdir -p $out
                cp target/thumbv8m.main-none-eabihf/release/${b.bootloader_crate} $out/bootloader.elf
                arm-none-eabi-objcopy -O binary $out/bootloader.elf $out/bootloader.bin
                ${pkgs.lib.optionalString (
                  b ? uf2_family
                ) "picotool uf2 convert $out/bootloader.elf $out/bootloader.uf2 --family ${b.uf2_family}"}
              '';
            };
          bootloader = tier: board: craneLib.buildPackage (bootloaderArgs tier board);
          firmwareArgs =
            board:
            common
            // {
              pname = board.crate;
              version = "0.0.0";
              cargoExtraArgs = "-p ${board.crate} --target thumbv8m.main-none-eabihf";
              nativeBuildInputs = [
                pkgs.flip-link
                pkgs.gcc-arm-embedded
                pkgs.python314
              ]
              ++ pkgs.lib.optional (board ? uf2_family) pkgs.picotool;
              doCheck = false;
              GRC_VERSION = self.rev or self.dirtyRev;
              # The build directory differs from one build to the next on a
              # Mac, and it ends up in the debug info. Remapped, two builds
              # give the same ELF.
              preBuild = ''
                export CARGO_TARGET_THUMBV8M_MAIN_NONE_EABIHF_RUSTFLAGS="${firmwareLinkFlags} --remap-path-prefix=$PWD=/src --remap-path-prefix=$CARGO_HOME=/cargo''${cargoVendorDir:+ --remap-path-prefix=$cargoVendorDir=/vendor}"
              '';
            };
          # The image the HIL bench flashes (test/bench.py builds it). The spreading
          # factor is set at run time (ADR 0007), so there is one image per board.
          firmware =
            board:
            let
              b = boards.${board};
              bl = bootloader "dev" board;
            in
            craneLib.buildPackage (
              firmwareArgs b
              // {
                # No dependency cache: crane's dummy sources drop memory.x, so
                # the deps-only link step fails.
                cargoArtifacts = null;
                doInstallCargoArtifacts = false;
                installPhaseCommand = ''
                  mkdir -p $out
                  cp target/thumbv8m.main-none-eabihf/release/${b.crate} $out/${b.crate}.elf
                  arm-none-eabi-objcopy -O binary $out/${b.crate}.elf $out/${b.crate}.bin
                  python3 scripts/sign-firmware.py sign --dev ${board} \
                    $out/${b.crate}.bin $out/${b.crate}.dfu.bin
                  cp ${bl}/bootloader.elf $out/bootloader.elf
                  cp ${bl}/bootloader.bin $out/bootloader.bin
                  python3 scripts/make-factory-image.py \
                    $out/bootloader.bin $out/${b.crate}.bin $out/factory.bin \
                    --active-offset ${b.active_offset}
                  ${pkgs.lib.optionalString (b ? uf2_family)
                    "picotool uf2 convert $out/factory.bin -t bin $out/factory.uf2 -o ${b.flash_base} --family ${b.uf2_family}"
                  }
                  cp crates/grc-fprime/dictionary.json $out/dictionary.json
                '';
                postFixup = ''
                  python3 scripts/sign-firmware.py verify --pubkey keys/dev/${board}.pub \
                    $out/${b.crate}.dfu.bin
                '';
              }
            );
          # What a release ships for a board besides the signed app: the
          # bootloader built for `keys/prod/<board>.pub` and the factory image
          # of it with this commit's app. The release job only signs the app,
          # so these come from here, where the `reproducible` job checks them.
          release =
            board:
            let
              b = boards.${board};
              app = firmware board;
              bl = bootloader "prod" board;
            in
            pkgs.runCommand "release-${board}"
              {
                nativeBuildInputs = [
                  pkgs.python314
                ]
                ++ pkgs.lib.optional (b ? uf2_family) pkgs.picotool;
              }
              ''
                mkdir -p $out
                cp ${bl}/bootloader.elf $out/bootloader.elf
                python3 ${./scripts/make-factory-image.py} \
                  ${bl}/bootloader.bin ${app}/${b.crate}.bin $out/factory.bin \
                  --active-offset ${b.active_offset}
                ${pkgs.lib.optionalString (b ? uf2_family)
                  "picotool uf2 convert $out/factory.bin -t bin $out/factory.uf2 -o ${b.flash_base} --family ${b.uf2_family}"
                }
              '';
        in
        {
          packages = {
            bootloader-v1 = bootloader "dev" "v1";
            bootloader-v2 = bootloader "dev" "v2";
            bootloader-v3 = bootloader "dev" "v3";
            bootloader-v5e = bootloader "dev" "v5e";
            release-v1 = release "v1";
            release-v2 = release "v2";
            release-v3 = release "v3";
            release-v5e = release "v5e";
            firmware-v2 = firmware "v2";
            firmware-v3 = firmware "v3";
            firmware-v1 = firmware "v1";
            firmware-v5e = firmware "v5e";
          };
          checks = {
            rust-fmt = craneLib.cargoFmt { inherit src; };
            rust-taplo = craneLib.taploFmt { inherit src; };
            rust-clippy = craneLib.cargoClippy (
              host
              // {
                inherit cargoArtifacts;
                cargoClippyExtraArgs = "-- -Dwarnings";
              }
            );
            rust-doc = craneLib.cargoDoc (
              host
              // {
                inherit cargoArtifacts;
                env.RUSTDOCFLAGS = "-Dwarnings";
              }
            );
            rust-nextest = craneLib.cargoNextest (host // { inherit cargoArtifacts; });
            rust-clippy-board = craneLib.cargoClippy (
              board
              // {
                cargoArtifacts = boardArtifacts;
                cargoClippyExtraArgs = "-- -Dwarnings";
              }
            );
            rust-doc-board = craneLib.cargoDoc (
              board
              // {
                cargoArtifacts = boardArtifacts;
                env.RUSTDOCFLAGS = "-Dwarnings";
              }
            );
            rust-nextest-board = craneLib.cargoNextest (board // { cargoArtifacts = boardArtifacts; });
          };
        };

      tools =
        pkgs:
        with pkgs;
        [
          uv
          python314
          git
          gnumake
          gcc-arm-embedded
          probe-rs-tools
          picotool
          dfu-util
          # Wrapped so nixpkgs' Python setup hook doesn't leak its own
          # interpreter into PATH/PYTHONPATH of the dev shell.
          # Hook executables and linters that .pre-commit-config.yaml runs.
          python3Packages.pre-commit-hooks
          typos
          shellcheck
          actionlint
          zizmor
          nixfmt
          statix
          deadnix
          markdownlint-cli
          gitleaks
          ruff
          # Sets up the HIL runner (ansible/).
          ansible
          ansible-lint
          # Downloads the peer's release in the hil job.
          gh
          # Checks commit messages are conventional commits (commit-msg hook).
          cocogitto
          (writeShellScriptBin "pre-commit" ''exec ${pre-commit}/bin/pre-commit "$@"'')
        ]
        ++ rustTools pkgs;

      env =
        pkgs:
        {
          # Marker the Makefile checks to confirm it runs inside the flake.
          GRC_NIX_SHELL = "1";
          CARGO_TARGET_THUMBV8M_MAIN_NONE_EABIHF_RUSTFLAGS = firmwareLinkFlags;
          # Never let uv fetch or pick its own interpreter; use the one from Nix.
          UV_PYTHON_DOWNLOADS = "never";
          UV_PYTHON_PREFERENCE = "only-system";
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          # The venv's manylinux wheels (pyzmq) link libstdc++, which Nix's
          # Python can't find on the host.
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [ pkgs.stdenv.cc.cc.lib ];
        };

      # Creates fprime-venv and installs requirements.txt into it, but only when
      # the requirements files or the Python version changed since the last sync.
      # Runs from the repo root with VIRTUAL_ENV set.
      syncVenv = ''
        sync_venv() {
          local f=requirements.txt
          local stamp="fprime-venv/.requirements-stamp" want
          want="$({ python --version; cat "$f"; } | shasum | cut -d' ' -f1)"
          if [ "$(cat "$stamp" 2>/dev/null)" != "$want" ]; then
            if uv venv fprime-venv --allow-existing \
              && uv pip install --requirement requirements.txt; then
              echo "$want" > "$stamp"
            else
              echo "warning: venv sync failed; rerun 'nix develop'" >&2
            fi
          fi
        }
      '';
    in
    {
      packages = forAll (pkgs: (rustBuild pkgs).packages);
      checks = forAll (pkgs: (rustBuild pkgs).checks);

      devShells = forAll (pkgs: {
        default = pkgs.mkShell (
          {
            packages = tools pkgs;
            shellHook = ''
              # Nix's Python setup hook fills PYTHONPATH; keep it out of the venv.
              unset PYTHONPATH
              export VIRTUAL_ENV="$PWD/fprime-venv"
              export PATH="$VIRTUAL_ENV/bin:$PATH"
              # Implicit venv: sync on entry (a no-op unless requirements changed).
              ${syncVenv}
              ( cd "$(git rev-parse --show-toplevel)" && sync_venv )
              # Enforce the git hook: install it whenever it is missing.
              for hook_type in pre-commit commit-msg; do
                if hook="$(git rev-parse --git-path "hooks/$hook_type" 2>/dev/null)" && [ ! -e "$hook" ]; then
                  pre-commit install --hook-type "$hook_type" >/dev/null || echo "warning: pre-commit install failed" >&2
                fi
              done
            '';
          }
          // env pkgs
        );

        # Miri and cargo-fuzz: `nix develop .#nightly -c cargo miri test`.
        nightly = pkgs.mkShell {
          packages = [
            (rustNightly pkgs)
            pkgs.cargo-fuzz
          ];
        };
      });

      apps = forAll (pkgs: {
        # Regenerate the HIL bench plate files in docs/hil-bench from its scripts.
        # The text outputs are byte-reproducible on every platform; the images
        # are not (macOS and Linux rasterize differently), so they are
        # re-rendered only when a source they show changes, tracked by
        # images.sha256. A pre-commit hook runs this.
        bench-plate =
          let
            # The Darwin build renames the binary to openscad-unstable, but
            # meta.mainProgram says openscad on every platform, so getExe
            # can't find it there.
            scad = pkgs.openscad-unstable;
            openscad = "${scad}/bin/${
              if pkgs.stdenv.hostPlatform.isDarwin then "openscad-unstable" else "openscad"
            }";
          in
          {
            type = "app";
            program = pkgs.lib.getExe (
              pkgs.writeShellApplication {
                name = "bench-plate";
                runtimeInputs = with pkgs; [
                  git
                  coreutils
                  (python3.withPackages (p: [ p.ezdxf ]))
                  librsvg
                ];
                runtimeEnv = {
                  # Pin the label font so the engraving doesn't depend on the host's fonts.
                  FONTCONFIG_FILE = pkgs.makeFontsConf {
                    fontDirectories = [ pkgs.liberation_ttf ];
                  };
                  # ezdxf writes its CLASS section in set order, which
                  # follows Python's per-process string hash seed.
                  PYTHONHASHSEED = "0";
                }
                // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
                  # Point libglvnd at Mesa's EGL driver so OpenSCAD renders
                  # without a display (as nixpkgs' mesa.llvmpipeHook does).
                  __EGL_VENDOR_LIBRARY_FILENAMES = "${pkgs.mesa}/share/glvnd/egl_vendor.d/50_mesa.json";
                };
                text = ''
                  cd "$(git rev-parse --show-toplevel)/docs/hil-bench"
                  python3 plate/bench_plate.py plate/bench-plate.svg plate/bench-wiring.svg
                  python3 plate/bench_plate_dxf.py plate/bench-plate.dxf
                  python3 plate/bench_plate_scad.py plate/bench-plate.scad
                  # No metadata: it carries a creation timestamp.
                  ${openscad} --backend=manifold --export-format 3mf \
                    -O export-3mf/add-meta-data=false \
                    -o plate/bench-plate.3mf plate/bench-plate.scad
                  python3 plate/fix_3mf_uuids.py plate/bench-plate.3mf
                  sources=(plate/bench-plate.svg plate/bench-wiring.svg plate/bench-plate.scad)
                  want="$(sha256sum "''${sources[@]}")"
                  if [ -f images.sha256 ] && [ "$(cat images.sha256)" = "$want" ]; then
                    exit 0
                  fi
                  for name in bench-plate bench-wiring; do
                    rsvg-convert -d 150 -p 150 -b white -o "$name.png" "plate/$name.svg"
                  done
                  ${openscad} --backend=manifold --render --camera=126.4,45.5,0,50,0,20,480 \
                    --imgsize=1600,900 \
                    --colorscheme=Tomorrow -o bench-plate-3d.png plate/bench-plate.scad
                  printf '%s\n' "$want" > images.sha256
                '';
              }
            );
          };
      });
    };
}
