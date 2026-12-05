{ pkgs ? import (fetchTarball
  "https://github.com/NixOS/nixpkgs/archive/nixos-unstable.tar.gz") { } }:

with pkgs;

mkShell rec {
  nativeBuildInputs = [ pkg-config cargo rustc rust-analyzer rustfmt clippy ];
  buildInputs = [
    udev
    alsa-lib
    vulkan-loader
    # The vulkan loader is only a loader; the ICD manifests that point it at a
    # real driver come from mesa
    mesa
    libGL
    wayland
    libxkbcommon
    libx11
    libxcursor
    libxi
    libxrandr
    # `system_font_discovery`: fontique finds the installed fonts through it
    fontconfig
  ];

  LD_LIBRARY_PATH = lib.makeLibraryPath buildInputs;

  # Fonts for `system_font_discovery` to fall back on for every character the
  # embedded Fira Mono subset lacks: the host's own, and DejaVu (Latin, Greek,
  # Cyrillic), so text outside ASCII draws even where none are installed.
  FONTCONFIG_FILE = writeText "gesso-fonts.conf" ''
    <?xml version="1.0"?>
    <!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
    <fontconfig>
      <include ignore_missing="yes">/etc/fonts/fonts.conf</include>
      <dir>${dejavu_fonts}/share/fonts</dir>
      <cachedir prefix="xdg">fontconfig</cachedir>
    </fontconfig>
  '';

  # The nixpkgs vulkan loader finds its ICD manifests under /run/opengl-driver,
  # which only a NixOS host populates. Elsewhere wgpu panics with "Unable to
  # find a GPU", so fall back to mesa.
  shellHook = ''
    if [ ! -d /run/opengl-driver ]; then
      export VK_DRIVER_FILES="$(echo ${mesa}/share/vulkan/icd.d/*.json | tr ' ' ':')"
      export VK_ICD_FILENAMES="$VK_DRIVER_FILES"
    fi
  '';
}
