{ pkgs, config, ... }:
let
  # Crates come only from this Nix-vendored directory (fixed-output fetch, hash from Cargo.lock), never from cargo itself.
  vendor = pkgs.rustPlatform.importCargoLock {
    # readFile (not a bare path) so devenv's eval cache notices when Cargo.lock changes
    lockFile = pkgs.writeText "Cargo.lock" (builtins.readFile ./Cargo.lock);
  };
in
{
  # .cargo/config.toml (git-ignored, written by devenv): crates.io is replaced by the store directory and cargo runs offline,
  # so a missing crate fails instead of downloading into ~/.cargo or .devenv/state.
  files.".cargo/config.toml".text = ''
    [net]
    offline = true
    [source.crates-io]
    replace-with = "vendored"
    [source.vendored]
    directory = "${vendor}"
  '';

  # cargo keeps its state inside the project (.devenv/state), never in ~/.cargo.
  # Crates (serde, a TUI crate, ...) are vendored by Nix (importCargoLock) when needed.
  env = {
    CARGO_HOME = "${config.devenv.state}/cargo";
    CARGO_TARGET_DIR = "${config.devenv.state}/target";
  };

  packages = [
    pkgs.cargo
    pkgs.rustc
    pkgs.clippy
    pkgs.rustfmt
    pkgs.git # the engine calls the real git; tests build throwaway repos with it
    pkgs.coreutils # stty puts the terminal in raw mode for the screen
    pkgs.typst # builds typst document versions and their changes views
    # latexmk plus the packages the changes view adds (xcolor, ulem), the smallest set that builds a LaTeX version
    (pkgs.texlive.combine { inherit (pkgs.texlive) scheme-basic latexmk xcolor ulem; })
    pkgs.openssh # ssh-keygen signs and verifies made-by and seen-by statements
    # the editor packages are tested in the real editors (tests/editor/run.sh)
    pkgs.neovim
    pkgs.vim
    pkgs.emacs-nox
    pkgs.jq # scripts/hooks.sh edits the Claude Code settings with it
    # scripts/shot-tui.sh draws a real terminal on a virtual display (nothing opens on your screen) and photographs it
    pkgs.xvfb-run
    pkgs.st
    pkgs.xdotool
    pkgs.imagemagick
    pkgs.dejavu_fonts
    # scripts/arch-vm.sh: throwaway Arch VM for the clean-room install test (disk and ISO in data/arch-vm)
    pkgs.qemu
    pkgs.libarchive # bsdtar takes the kernel out of the ISO
    pkgs.curl
  ];

  # `devenv shell arch-vm fetch|disk|install|run|clean`: manual Arch install test VM, ssh on 127.0.0.1:2222.
  scripts.arch-vm.exec = "bash \"$DEVENV_ROOT/scripts/arch-vm.sh\" \"$@\"";

  # `devenv shell try` builds the program and opens it on a demo store (.devenv/state/demo); delete that folder to start over.
  scripts.try.exec = "bash \"$DEVENV_ROOT/scripts/demo.sh\"";

  # `devenv shell tui` builds if needed and opens the screen on the real store (store/); extra arguments run the task command instead.
  # EDITOR is used as set in your environment.
  scripts.tui.exec = "cargo build -q && AGENT_MONITOR_STORE=\"$DEVENV_ROOT/store\" exec \"$DEVENV_STATE/target/debug/agent-monitor\" \"$@\"";

  # `devenv shell hooks-install` adds the Claude Code hooks that feed the Health page and carry ask to the active session;
  # `devenv shell hooks-remove` takes them out. Add --dry-run to see the result without writing.
  scripts.hooks-install.exec = "bash \"$DEVENV_ROOT/scripts/hooks.sh\" install \"$@\"";
  scripts.hooks-remove.exec = "bash \"$DEVENV_ROOT/scripts/hooks.sh\" remove \"$@\"";

  # `devenv shell lock-crates` rewrites Cargo.lock after Cargo.toml gains a dependency; Nix then vendors the crates (importCargoLock above).
  scripts.lock-crates.exec = "bash \"$DEVENV_ROOT/scripts/lock-crates.sh\"";
}
