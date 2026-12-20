# wayzn-afterlife: control board site

The GitHub Pages site for the Board swap control board. Built from the main repo's sources:

    python3 _src/build.py <path to a wayzn-afterlife checkout>

That writes `data/board.json` (geometry from `hardware/control-board/out/assembly.json`, parts and nets from
`design.py`, MPNs from `fab/order-bom.csv`) and copies the renders, PDFs and fab files. `index.html` is hand-written.

Before committing, strip metadata from every image (`exiftool -all= -overwrite_original img/*`, or re-save with
Pillow) and check that no EXIF or GPS tags remain.
