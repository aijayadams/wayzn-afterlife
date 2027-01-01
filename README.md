# The website

https://aijayadams.github.io/wayzn-afterlife/, served by GitHub Pages from this branch.

| | |
|---|---|
| `index.html`, `home/` | The home page. The cartoon, the dogs and the boards are rendered elsewhere; only the finished files are here |
| `tech/` | "Under the hood": how it all works. Its drawings are copies of those in `docs/` on `main` |
| `board/` | The Board swap's control board: layout viewer, schematic, building guide, ordering, pins and files |
| `door/` | The door page. **Don't edit it here:** it comes from `tools/door-app` on `main` with every release |
| `data/`, `img/`, `files/` | What those two show. Made from the sources on `main`: |

    python3 _src/build.py <path to a wayzn-afterlife checkout>

That writes `data/board.json` (geometry from `hardware/control-board/out/assembly.json`, parts and nets from `design.py`,
part numbers from `fab/order-bom.csv`) and copies the renders, PDFs and fab files. It also copies the drawings, and the schematic as an SVG (needs poppler). Every `index.html` is written by hand.

To see changes: `python3 -m http.server` here, then http://localhost:8000.

Before committing, strip metadata from every image (`exiftool -all= -overwrite_original img/*`) and check that no EXIF or
GPS tags remain. The lettering is Atkinson Hyperlegible Next, under the SIL Open Font Licence in `home/`.
