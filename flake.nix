{
  description = "A lightweight, keyboard-driven IDE for the terminal";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
        "x86_64-darwin"
      ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAll (pkgs: rec {
        trcode = pkgs.rustPlatform.buildRustPackage {
          pname = "trcode";
          version = (pkgs.lib.importTOML ./Cargo.toml).workspace.package.version;
          src = self;
          cargoLock.lockFile = ./Cargo.lock;

          # cmake: tree-sitter's WebAssembly support (grammars from plugins) builds wasmtime's
          # C API, which runs it to install its headers.
          nativeBuildInputs = [ pkgs.makeWrapper pkgs.cmake ];
          # It is only for that script: the project is built by cargo.
          dontUseCmakeConfigure = true;

          # The tests start shells and time frames, which the build sandbox
          # does not suit; CI runs them.
          doCheck = false;

          # The clipboard uses these when they are there; rust-analyzer is
          # found on the PATH when the user has it installed. The system's file dialog
          # (ctrl+e in Open File and Open Folder) talks to the desktop portal through
          # libdbus, which the program loads when it is asked to, so it has to be findable.
          postInstall = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
            wrapProgram $out/bin/trcode \
              --suffix PATH : ${pkgs.lib.makeBinPath [ pkgs.wl-clipboard pkgs.xclip ]} \
              --suffix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath [ pkgs.dbus ]}
          '';

          meta = {
            description = "A lightweight, keyboard-driven IDE for the terminal";
            license = [ pkgs.lib.licenses.mit pkgs.lib.licenses.asl20 ];
            mainProgram = "trcode";
          };
        };
        # The name before 1.0, kept for every 1.x: `.#terminal_code` builds the same package.
        terminal_code = trcode;
        default = trcode;
      });

      apps = forAll (pkgs: rec {
        trcode = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.trcode}/bin/trcode";
        };
        terminal_code = trcode;
        default = trcode;
      });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            clippy
            rustfmt
            rust-analyzer
            cmake
          ];
          # For the system's file dialog (see the package above), when running with cargo.
          shellHook = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
            export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath [ pkgs.dbus ]}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
          '';
        };
      });
    };
}
