# cp2kkit-viewer

This standalone Rust viewer (`cp2kkit-viewer`) is a lightweight read-only
structure, vibrational-mode, and volumetric-field inspector designed to work
either directly from the command line or alongside `cp2kkit`. It renders a built-in synthetic three-atom demo scene (not CP2K
results), CP2K `.inp` / `.restart` files (including `&CELL`, `&KIND` element
mapping, inline `&COORD` or `&TOPOLOGY` XYZ `COORD_FILE_NAME`,
`&MOTION/&CONSTRAINT/&FIXED_ATOMS`, and `&KIND MAGNETIZATION`), VASP5
`POSCAR` / `CONTCAR` / `.vasp` / `.poscar` (with `Selective dynamics`
fixed-atom display), Gaussian `.gjf` / `.com` (Cartesian coordinates, optional
freeze flag, and `Tv` cell vectors), `.cif` (explicit symmetry operations or
declared P1), single/multi-frame `.pdb` trajectories (with `CRYST1`),
Gaussian/CP2K `.cube` volumetric charge-density / spin-density /
density-difference / Hartree-potential files with interactive 3D isosurfaces
and dual-CUBE color mapping, Molden `.mol` / `.molden` vibrational normal-mode
files (such as CP2K `*-VIBRATIONS-1.mol`, optionally paired with `--cell FILE`
to attach periodic cell, `&FIXED_ATOMS`, and `MAGNETIZATION`), `.xyz` /
`.extxyz` single-frame and multi-frame trajectories, or
`cp2kkit-viewer-scene-v1` JSON scene files exported from CP2K vibrational
outputs.

`cp2kkit` can invoke `cp2kkit-viewer` directly as an optional external binary
via `cp2kkit view`, CLI `--view` flags (`cube-diff`, `cube-check`, `vibration`,
`export-structure`, `generate-input`), and interactive TUI `v` actions. The
viewer itself never parses CP2K `.out` files, edits or overwrites inputs, or
runs calculations; all input files are opened read-only.

## Element palette and bond radii provenance

- **Element colors**: VESTA-inspired crystallographic RGB palette covering
  elements 1–118, chosen independently without copying proprietary VESTA files.
- **Bond perception radii**: single-bond covalent radii for **Z = 1–96 (H–Cm)**
  from B. Cordero, V. Gómez, A. E. Platero-Prats, M. Revés, J. Echeverría,
  E. Cremades, F. Barragán, and S. Alvarez, *Covalent radii revisited*,
  *Dalton Trans.*, **2008**, 2832–2838 (DOI: `10.1039/B801115J`), using C sp³
  (0.76 Å) and low/high-spin midpoints for Mn (1.50 Å), Fe (1.42 Å) and
  Co (1.38 Å). Elements **Z = 97–118 (Bk–Og)** are outside Cordero (2008) and
  have no default bond radius (`None`).
- Default bond drawing uses geometric distances `0.40 <= d <= min(3.80, 1.20 * (r_i + r_j))`
  and can be tuned with `--bond-scale`, `--bond-pair`, and `--no-bond`. Drawn
  bonds are visual guides only, not chemical bond-order determinations.

## Build and run

Build with Rust 1.88+ (`edition = "2024"`), Cargo and a C compiler. Run on
Linux with `libX11`. Interactive mode needs a reachable X11 display (including
XWayland on WSLg); headless PNG export does not need `DISPLAY`:

```sh
# Build the release binary
cargo build --release --locked

# Or install into ~/.cargo/bin (discovered automatically when on PATH)
cargo install --locked --path .

# Or build/install into a Python environment via maturin (bindings = "bin")
# so `cp2kkit` discovers `cp2kkit-viewer` in the same environment's bin/ directory
uv pip install --python /path/to/env/bin/python .

# Built-in synthetic demo scene (with harmonic displacement arrows)
cp2kkit-viewer

# Open a CP2K .inp or .restart directly (automatically reads &CELL, &FIXED_ATOMS, MAGNETIZATION)
cp2kkit-viewer path/to/slab-opt.inp \
  --boundary=-0.05:1.05,-0.05:1.05,-0.1:0.4 --no-bond Ga-Ga

# Inspect CP2K Molden vibrational modes with companion cell/fixed-atom metadata
cp2kkit-viewer path/to/slab-freq-VIBRATIONS-1.mol --cell path/to/slab-freq.inp \
  --boundary=-0.05:1.05,-0.05:1.05,-0.1:0.4 --no-bond Ga-Ga

# Map a second CUBE (e.g. v_hartree / ESP) onto an electron-density isosurface
# Note: CP2K V_HARTREE_CUBE has opposite sign to physical ESP; pass --flip-color-sign explicitly if desired
cp2kkit-viewer path/to/water-ELECTRON_DENSITY-1_0.cube \
  --color-cube path/to/water-v_hartree-1_0.cube --colormap rwb --flip-color-sign
```

When used through `cp2kkit` (`cp2kkit view`, CLI `--view`, or TUI `v`), install
`cp2kkit-viewer` into the same Python environment's `bin/` directory, place it
on `PATH`, set `CP2KKIT_VIEWER`, or pass `--viewer PATH`.

### CLI options

- `[FILE.inp|restart|poscar|vasp|gjf|com|cif|pdb|mol|molden|cube|xyz|extxyz|json]`: read-only CP2K `.inp`/`.restart`, VASP5 `POSCAR`/`CONTCAR`/`.vasp`, Gaussian `.gjf`/`.com`, `.cif`, `.pdb`, Molden `.mol`/`.molden` vibrations, Gaussian/CP2K `.cube` volumetric density, XYZ/extXYZ trajectory, or `cp2kkit-viewer-scene-v1` JSON
- `--cell FILE`: attach periodic cell and `&FIXED_ATOMS` from a matching `.inp`, `.restart`, or `.extxyz` file (requires identical atom count and element order; useful with Molden `.mol` or `.cube`)
- `--cube FILE`: attach a `.cube` volumetric field to a loaded structure. Atom count and element order must match the selected frame, and each atom must align within 0.01 Å. Periodic images are accepted only for a fully periodic frame whose cell matches the CUBE grid. The same atom checks apply to `--color-cube`.
- `--cube-length-unit bohr|angstrom`: assert the spatial unit of the primary CUBE (the `--cube` file when given, otherwise the positional file). A conflict with a `-Quickstep-` header or with a cp2kkit `cube-diff`, `cube-mo`, or `cube-esp` header is an error.
- `--color-cube FILE`: map a second scalar field (e.g. `v_hartree` / ESP) onto the primary isosurface. Requires the same atom count, ordered elements, and spatial sampling grid; no registration or resampling of mismatched grids.
- `--colormap NAME`: select color-map palette (`rainbow`, `rwb`, `coolwarm`, `viridis`, `plasma`, or `inferno`; default `rainbow`; cycle with `K` or inside `Iso ▾`)
- `--flip-color-sign`: explicitly negate `--color-cube` values (useful for CP2K `V_HARTREE_CUBE`, which has opposite sign to physical ESP; never flipped automatically)
- `--iso VAL`: initial positive isosurface level (e.g. `0.002`)
- `--iso-sign pos|both|neg`: initial isosurface lobe sign mode (`+`, `+/-`, or `-`)
- `--no-iso`: hide the isosurface on startup
- `--no-spins`: hide collinear initial magnetic-moment arrows parsed from CP2K `&KIND MAGNETIZATION`
- `--boundary X0:X1,Y0:Y1,Z0:Z1`: fractional-coordinate display box with periodic replication and auto-refit to the displayed range
- `--no-cell`: hide the periodic unit-cell wireframe box on startup
- `--bond-scale F`: covalent-radius sum multiplier (`0.2..=2.5`, default `1.20`)
- `--bond-pair EL1-EL2=MIN:MAX`: explicit bond range in Å (repeatable)
- `--no-bond EL1-EL2`: suppress bonds between two elements (repeatable)
- `--fixed SPEC`: 1-based inclusive fixed-atom indices/ranges (e.g. `1-180,185`)
- `--hide-fixed`: hide fixed atoms on startup (default shows fixed atoms)
- `--mode ball|space|atoms`: initial display style
- `--light` / `--dark`: initial theme (default `light`)
- `--arrows` / `--no-arrows`: initial displacement arrow visibility
- `--smoke-test`: open window, submit three frames, and exit

### Coordinate and grid interpretation

- XYZ without `Properties` uses element and Cartesian position in the first four
  columns. With `Properties`, the viewer locates `species:S:1` and `pos:R:3`
  by name, even when other columns come first; unsupported coordinate layouts
  or rows not matching the declared width are rejected. This does not expand the
  separate Python structure reader's supported extXYZ subset.
- Standalone CUBEs honor `cube-diff`, `cube-mo`, and `cube-esp` length metadata
  from cp2kkit, as well as native CP2K length metadata.
  Other untagged CUBEs default to the signed-count convention (positive = bohr,
  negative = angstrom), unless an explicit `--cube-length-unit` overrides it for
  the primary CUBE. `cube-check --view`, `cube-diff --view` and their TUI
  equivalents use the resolved analysis unit; an unknown analysis unit cannot
  open the viewer. Length interpretation does not convert scalar values or
  infer scalar meaning.
- A standalone CUBE has unknown periodicity and is rendered without wraparound.
  Wrapping is enabled only for an explicit `XYZ` structure cell (provided by
  `--cell` or by the structure used with `--cube`) that matches the zero-aligned
  `N × step` span componentwise. An absent, incompatible or partially periodic
  cell does not wrap the grid. Dual-CUBE matching requires equal dimensions and
  compares accumulated sampling-position differences per Cartesian component.
  Both use a base tolerance of `1e-4 Å`, increased slightly with voxel count on
  large grids to allow for fixed-width step rounding. The periodic origin check
  stays at `1e-4 Å`.

## Controls

- **Top toolbar**:
  - **`Display ▾` menu**: toggle `Cell box (U)`, `Show fixed atoms (H)`, `Mark fixed atoms (×) (F)`, cycle `Style (B)`, toggle `Theme (T)`, `Fit view (R)`, and toggle `Mode arrows (A)`
  - **`Boundary ▾` panel** (when a cell is present): enable/disable periodic boundary display, edit `X` / `Y` / `Z` fractional `min..max` ranges simultaneously, and `Apply & Fit` (re-centers and rescales the viewport to the displayed range while preserving rotation) or `Reset 0..1`
  - `VIEW` **`X` / `Y` / `Z`**: align view along +X, +Y (with +Z up), or +Z (top-down XY)
  - `ROT` **`X-` / `X+` / `Y-` / `Y+` / `Z-` / `Z+`**: rotate by the step angle around the 3 screen axes
  - `ANG` **angle input (`°`)**: click to edit step angle in `(0, 360]` (default `15`)
  - **`Modes ▾` panel & `<` / `>`** (shown only when vibrational modes are present): scrollable frequency list (imaginary modes highlighted as `IMAG`), `Play`/`Pause`, `Arrows`, `Focus` (zooms onto moving atoms + neighbors), and `Amp -/+` controls
  - **`Iso ▾` panel** (shown only when a `.cube` grid is loaded): toggle isosurface (`I`), cycle `Smooth` (VESTA-like translucent depth-peeled glossy surface) / `Solid` / `Wireframe` (`O`), select lobe sign (`+` yellow, `+/-`, `-` cyan), step `/2` or `x2`, adjust opacity, enter custom isovalues (including scientific notation like `2e-4`), or click data-adaptive preset levels
- **Bottom status bar**: shows clicked atom index/coordinates/fixed state/lattice shift, 2-atom distance (`Å`), 3-atom ordered bond angle (`°`) and per-pair distances, or 4-atom signed dihedral angle (`°`) and central axis bond length, plus a clickable **`Clear (C)`** button.
- **Mouse in 3D viewport**:
  - **Left-click** (without dragging): select up to 4 atoms (2 atoms draw a distance line + badge; 3 atoms draw two lines, a 3D bond-angle arc + single angle badge; 4 atoms draw three lines, a 3D dihedral arc around the central bond + single dihedral badge); click background, click `Clear (C)`, or press `C` to clear
  - **Left-drag**: screen-space trackball rotation (360°, no gimbal lock)
  - **Ctrl + Left-drag** or **Q / E**: roll around viewing axis
  - **Right-drag / Middle-drag / Shift + Left-drag**: pan view
  - **Wheel**: zoom (or scroll mode list when hovering over the open `Modes ▾` panel)
- **Keyboard** (when no toolbar input is focused):
  - **Space**: start/pause animation (vibrational modes or multi-frame trajectory)
  - **Left / Right**: step trajectory frame or switch vibrational mode
  - **`[` / `]`**: decrease/increase vibrational and arrow amplitude
  - **`A`**: toggle displacement arrows
  - **`M`**: focus camera on moving atoms and coordination neighbors (preserving rotation)
  - **`I`**: toggle CUBE isosurface visibility
  - **`O`**: cycle CUBE isosurface shading (`Smooth` / `Solid` / `Wireframe`)
  - **`K`**: cycle color-map palette (`Rainbow` / `RWB` / `Coolwarm` / `Viridis` / `Plasma` / `Inferno`) when `--color-cube` is loaded
  - **`S`**: toggle collinear magnetic-moment arrows (when CP2K `&KIND MAGNETIZATION` is present)
  - **`B`**: cycle `Ball-and-stick` / `Space-filling` / `Atoms-only`
  - **`U`**: toggle periodic unit-cell box
  - **`H`**: show/hide fixed atoms (shown by default)
  - **`F`**: toggle fixed-atom `×` lock overlay, outline, and desaturation
  - **`T`**: toggle `Light` (VESTA-like) / `Dark` theme
  - **`1` / `2` / `3`**: align along +X / +Y / +Z
  - **`R`**: reset view and auto-fit; **`C`**: clear selection; **`Esc`**: close window
  - **`P`**: export a PNG of the current view (transparent if launched with `--transparent`).
    **`Shift+P`** always exports with transparency. The **Display ▾** menu has
    **Export PNG** (opaque) and **Export PNG (alpha)** (transparent).

The renderer uses pure software drawing with a depth buffer and subpixel edge
anti-aliasing; it does not require OpenGL or Vulkan. The window defaults to
1280×860 and resizes at native 1:1 pixel resolution (`ScaleMode::UpperLeft`),
avoiding aspect-ratio stretching. Native Wayland, Windows and macOS are not
supported targets.

## PNG export

Render directly to PNG without an X11 display. No toolbar or status bar is
included in either headless or interactive exports.

```sh
DISPLAY= cargo run --release --locked -- --render-png demo.png
DISPLAY= cp2kkit-viewer density.cube --render-png density.png \
  --width 2400 --height 1600 --supersample 2 --transparent \
  --view-axis z --rot 30,-45,15 --iso-style smooth --iso-opacity 0.55 --no-axes
```

| Option | Effect |
| --- | --- |
| `--render-png PATH` | Render once and exit without opening a window; incompatible with `--smoke-test`. |
| `--width W`, `--height H` | Output dimensions in pixels, each 1–8192. Headless defaults: 1280×860. Interactive exports default to the current scene viewport size. |
| `--supersample N` | Render at 1× (default), 2×, or 4× per dimension, then downsample to the requested output size. The render buffer is capped at 36 million pixels. |
| `--transparent` | Export RGBA instead of RGB. Antialiased edges and translucent surfaces are composited without baking in the theme background. |
| `--view-axis x\|y\|z` | Align the initial camera along the selected axis. |
| `--rot RX,RY,RZ` | Rotate about the screen axes in X, Y, Z order, in degrees, after any axis alignment. `--rot=RX,RY,RZ` also works. |
| `--zoom F` | Multiply the fitted camera scale by a finite positive factor. |
| `--frame N` | Select a one-based trajectory frame. |
| `--mode-index N` | Select a one-based vibration mode by list position, not mode ID. |
| `--phase DEG` | Set the starting vibration phase in degrees (default: 0). |
| `--iso-style smooth\|solid\|wireframe` | Set the initial isosurface style. |
| `--iso-opacity F` | Set the smooth isosurface opacity (0.15–0.96). |
| `--iso-palette vesta\|mo-rb\|mo-gp` | Choose unmapped positive/negative lobe colors: yellow/cyan (default), red/blue, or green/purple. Applies to all isosurface styles. |
| `--color-range MIN:MAX` | Fix the display range for `--color-cube` instead of using the 2nd–98th surface percentiles. Both bounds must be finite, with `MIN < MAX`. Either `--color-range -0.05:0.05` or `--color-range=-0.05:0.05` works. Flipping the mapped values does not change these bounds. |
| `--color-symmetric` | Use equal-magnitude negative and positive bounds based on the larger absolute 2nd/98th percentile for the current surface. Zero maps to the colormap midpoint. Mutually exclusive with `--color-range`. |
| `--colorbar-label TEXT` | Replace the colormap title with a single line of 1–48 printable ASCII characters, e.g. `--colorbar-label 'ESP (kcal/mol)'`. |
| `--no-colorbar` | Omit the color scale for a mapped isosurface. |
| `--no-axes` | Omit the orientation axes. |
| `--overwrite` | Allow headless export to replace an existing regular file. Input files and symlinks are never overwritten. |

Headless export refuses to write a PNG if the visible isosurface exceeds the
240,000-triangle limit or a `--boundary` expansion exceeds the 20,000-atom
limit. Narrow `--boundary` or use `--hide-fixed` for the atom count, or raise
`--iso` or use `--no-iso` for the surface. Interactive exports allow the capped
view but report a warning.

Interactive exports use the current view and scene state, including selections,
and save to the working directory as `<input-stem>-view-001.png` (or
`cp2kkit-viewer-001.png` without an input file). They skip occupied names and
never overwrite. Large supersampled exports may take noticeable time and memory,
especially with smooth isosurfaces.

## Tests

```sh
cargo test --locked
cargo run --locked -- --smoke-test
```

The PNG integration tests run with `DISPLAY` empty. The smoke check requires a
display: it opens a window, submits three frames, and exits. It does not verify
visual appearance, interactive input, or SSH X11 forwarding performance.
