# Libraries that Slint and winit open at run time on Linux, instead of linking them.
pkgs: [
  pkgs.fontconfig
  pkgs.freetype
  pkgs.libGL
  pkgs.libxkbcommon
  pkgs.wayland
  pkgs.libx11
  pkgs.libxcursor
  pkgs.libxi
  pkgs.libxrandr
]
