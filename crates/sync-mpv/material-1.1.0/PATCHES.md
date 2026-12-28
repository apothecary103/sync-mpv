# Changes to the Material components

This folder is Slint Material Components 1.1.0, downloaded from
https://material.slint.dev/zip/material-1.1.0.zip. It is MIT licensed, see `LICENSE.md`.

sync-mpv changes two files:

- `ui/styling/material_typography.slint` uses a type scale for desktop windows instead of
  phones. Body text is 13 and 14 pixels instead of 14 and 16. Regular text has weight 400
  instead of 300, because thin text is hard to read on screens with low density. Titles and
  labels have weight 600, so that small text shows its importance through weight and large
  text through size.
- `ui/components/elevation.slint` gives the outer shadow layer the same background as the
  inner one. Without a background, Slint draws no shadow for that layer and warns about it.

To update the components, download the new version, put it next to this one, and apply the
same changes.
