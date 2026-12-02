mod cp2k;
mod cube;
mod elements;
mod formats;
mod json;
mod molden;
mod png;
mod render;
mod scene;
mod toolbar;

use crate::cube::{
    ColorMap, ColorRange, DEFAULT_ISO_OPACITY, IsoMesh, IsoPalette, IsoSettings, IsoSign,
    IsoStyle, LengthUnit, MAX_ISO_TRIANGLES, format_iso_value,
};
use crate::elements::DisplayMode;
use crate::render::{
    Canvas, DEFAULT_HEIGHT, DEFAULT_WIDTH, DrawStats, RenderOptions, STATUS_BAR_HEIGHT, Theme, View,
    clear_button_rect, pick_atom,
};
use crate::scene::{
    BondConfig, Boundary, DisplayFrame, MAX_DISPLAY_ATOMS, Point, Scene, VibrationMode, angle_deg,
    dihedral_deg, distance, has_periodic_wrap_jump,
};
use crate::toolbar::{DisplayMenuState, OpenMenu, TOOLBAR_HEIGHT, Toolbar, ToolbarAction};
use minifb::{Key, KeyRepeat, MouseButton, MouseMode, ScaleMode, Window, WindowOptions};
use std::error::Error;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// minifb's X11 backend ignores Expose events; periodically re-blitting the cached
// pixels keeps static windows intact on non-composited X11 servers without redrawing.
const IDLE_PRESENT_INTERVAL: Duration = Duration::from_millis(500);
const TRAJECTORY_FRAME_INTERVAL: Duration = Duration::from_millis(160);
const CLICK_DRAG_THRESHOLD_PX: f32 = 4.0;

#[derive(Debug, PartialEq)]
struct CliOptions {
    input_path: Option<PathBuf>,
    cell_path: Option<PathBuf>,
    cube_path: Option<PathBuf>,
    cube_length_unit: Option<LengthUnit>,
    color_cube_path: Option<PathBuf>,
    flip_color_sign: bool,
    colormap: ColorMap,
    color_range: ColorRange,
    colorbar_label: Option<String>,
    iso_palette: IsoPalette,
    iso_value: Option<f32>,
    iso_sign: Option<IsoSign>,
    show_iso: Option<bool>,
    show_spins: bool,
    smoke_test: bool,
    theme: Theme,
    mode: DisplayMode,
    boundary: Option<Boundary>,
    bond_cfg: BondConfig,
    fixed_spec: Option<String>,
    show_cell: bool,
    show_fixed: bool,
    show_arrows: Option<bool>,
    show_help: bool,
    show_version: bool,
    render_png: Option<PathBuf>,
    width: Option<usize>,
    height: Option<usize>,
    supersample: usize,
    transparent: bool,
    view_axis: Option<usize>,
    rot_deg: Option<[f32; 3]>,
    zoom: Option<f32>,
    frame_one_based: Option<usize>,
    mode_one_based: Option<usize>,
    phase_deg: Option<f32>,
    iso_style: Option<IsoStyle>,
    iso_opacity: Option<f32>,
    show_colorbar: bool,
    show_axes: bool,
    overwrite: bool,
}

const MAX_EXPORT_DIMENSION: usize = 8192;
const MAX_RENDER_PIXELS: usize = 36_000_000;
const COLORBAR_LABEL_ERROR: &str = "--colorbar-label requires 1..=48 printable ASCII characters on one line";

fn checked_render_size((w, h): (usize, usize), ss: usize) -> Result<(usize, usize), String> {
    if !(1..=MAX_EXPORT_DIMENSION).contains(&w) || !(1..=MAX_EXPORT_DIMENSION).contains(&h) {
        return Err("PNG width and height must be in 1..=8192".into());
    }
    if !matches!(ss, 1 | 2 | 4) {
        return Err("--supersample must be 1, 2, or 4".into());
    }
    let (rw, rh) = (w * ss, h * ss);
    if !rw.checked_mul(rh).is_some_and(|n| n <= MAX_RENDER_PIXELS) {
        return Err("Supersampled PNG exceeds 36,000,000 render pixels; reduce dimensions or --supersample".into());
    }
    Ok((rw, rh))
}

fn finite_float(option: &str, value: &str) -> Result<f32, String> {
    value.parse::<f32>().ok().filter(|v| v.is_finite())
        .ok_or_else(|| format!("{option} requires a finite number, got {value:?}"))
}

fn parse_color_range(value: &str) -> Result<ColorRange, String> {
    let (min, max) = value.split_once(':').ok_or("--color-range requires MIN:MAX")?;
    let min = finite_float("--color-range", min.trim())?;
    let max = finite_float("--color-range", max.trim())?;
    if min >= max {
        return Err("--color-range requires MIN < MAX".into());
    }
    Ok(ColorRange::Explicit(min, max))
}

fn positive_integer(option: &str, value: &str, max: usize) -> Result<usize, String> {
    value.parse::<usize>().ok().filter(|v| (1..=max).contains(v))
        .ok_or_else(|| format!("{option} requires an integer in 1..={max}, got {value:?}"))
}

fn parse_rotation(value: &str) -> Result<[f32; 3], String> {
    let mut components = value.split(',');
    let [Some(rx), Some(ry), Some(rz), None] = std::array::from_fn(|_| components.next()) else {
        return Err("--rot requires three comma-separated angles in degrees: RX,RY,RZ".into());
    };
    Ok([
        finite_float("--rot", rx.trim())?,
        finite_float("--rot", ry.trim())?,
        finite_float("--rot", rz.trim())?,
    ])
}

fn parse_args<I>(args: I) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = OsString>,
{
    let mut opts = CliOptions {
        input_path: None,
        cell_path: None,
        cube_path: None,
        cube_length_unit: None,
        color_cube_path: None,
        flip_color_sign: false,
        colormap: ColorMap::Rainbow,
        color_range: ColorRange::Auto,
        colorbar_label: None,
        iso_palette: IsoPalette::Vesta,
        iso_value: None,
        iso_sign: None,
        show_iso: None,
        show_spins: true,
        smoke_test: false,
        theme: Theme::Light,
        mode: DisplayMode::BallAndStick,
        boundary: None,
        bond_cfg: BondConfig::default(),
        fixed_spec: None,
        show_cell: true,
        show_fixed: true,
        show_arrows: None,
        show_help: false,
        show_version: false,
        render_png: None,
        width: None,
        height: None,
        supersample: 1,
        transparent: false,
        view_axis: None,
        rot_deg: None,
        zoom: None,
        frame_one_based: None,
        mode_one_based: None,
        phase_deg: None,
        iso_style: None,
        iso_opacity: None,
        show_colorbar: true,
        show_axes: true,
        overwrite: false,
    };
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let s = arg.to_string_lossy();
        if arg == "-h" || arg == "--help" {
            opts.show_help = true;
            return Ok(opts);
        } else if arg == "-V" || arg == "--version" {
            opts.show_version = true;
            return Ok(opts);
        } else if arg == "--smoke-test" {
            opts.smoke_test = true;
        } else if arg == "--render-png" {
            let path = iter.next().filter(|p| !p.is_empty()).ok_or("--render-png requires a non-empty path")?;
            opts.render_png = Some(PathBuf::from(path));
        } else if arg == "--transparent" {
            opts.transparent = true;
        } else if arg == "--no-colorbar" {
            opts.show_colorbar = false;
        } else if arg == "--no-axes" {
            opts.show_axes = false;
        } else if arg == "--overwrite" {
            opts.overwrite = true;
        } else if let Some(rotation) = s.strip_prefix("--rot=") {
            opts.rot_deg = Some(parse_rotation(rotation)?);
        } else if matches!(s.as_ref(), "--width" | "--height" | "--supersample" | "--view-axis"
            | "--rot" | "--zoom" | "--frame" | "--mode-index" | "--phase" | "--iso-style" | "--iso-opacity") {
            let value = iter.next().ok_or_else(|| format!("missing value after {s}"))?;
            let value = value.to_string_lossy();
            match s.as_ref() {
                "--width" => opts.width = Some(positive_integer(&s, &value, MAX_EXPORT_DIMENSION)?),
                "--height" => opts.height = Some(positive_integer(&s, &value, MAX_EXPORT_DIMENSION)?),
                "--supersample" => {
                    opts.supersample = match value.parse::<usize>() {
                        Ok(n @ (1 | 2 | 4)) => n,
                        _ => return Err("--supersample must be 1, 2, or 4".into()),
                    };
                }
                "--view-axis" => opts.view_axis = Some(match value.to_ascii_lowercase().as_str() {
                    "x" => 0,
                    "y" => 1,
                    "z" => 2,
                    _ => return Err("--view-axis must be x, y, or z".into()),
                }),
                "--rot" => opts.rot_deg = Some(parse_rotation(&value)?),
                "--zoom" => {
                    let zoom = finite_float(&s, &value)?;
                    if zoom <= 0.0 {
                        return Err("--zoom must be positive".into());
                    }
                    opts.zoom = Some(zoom);
                }
                "--frame" => opts.frame_one_based = Some(positive_integer(&s, &value, usize::MAX)?),
                "--mode-index" => opts.mode_one_based = Some(positive_integer(&s, &value, usize::MAX)?),
                "--phase" => opts.phase_deg = Some(finite_float(&s, &value)?),
                "--iso-style" => opts.iso_style = Some(IsoStyle::parse(&value)?),
                "--iso-opacity" => {
                    let opacity = finite_float(&s, &value)?;
                    if !(0.15..=0.96).contains(&opacity) {
                        return Err("--iso-opacity must be in 0.15..=0.96".into());
                    }
                    opts.iso_opacity = Some(opacity);
                }
                _ => unreachable!(),
            }
        } else if arg == "--dark" {
            opts.theme = Theme::Dark;
        } else if arg == "--light" {
            opts.theme = Theme::Light;
        } else if arg == "--no-cell" {
            opts.show_cell = false;
        } else if arg == "--hide-fixed" {
            opts.show_fixed = false;
        } else if arg == "--arrows" {
            opts.show_arrows = Some(true);
        } else if arg == "--no-arrows" {
            opts.show_arrows = Some(false);
        } else if arg == "--mode" {
            let val = iter.next().ok_or_else(|| {
                "missing value after --mode (expected ball, space, or atoms)".to_string()
            })?;
            opts.mode = match val.to_str() {
                Some("ball") => DisplayMode::BallAndStick,
                Some("space") => DisplayMode::SpaceFilling,
                Some("atoms") => DisplayMode::AtomsOnly,
                _ => {
                    return Err(
                        "invalid --mode value (expected ball, space, or atoms)".to_string(),
                    );
                }
            };
        } else if arg == "--boundary" {
            let val = iter.next().ok_or_else(|| {
                "missing value after --boundary (expected XMIN:XMAX,YMIN:YMAX,ZMIN:ZMAX)".to_string()
            })?;
            opts.boundary = Some(Boundary::parse(&val.to_string_lossy())?);
        } else if let Some(spec) = s.strip_prefix("--boundary=") {
            opts.boundary = Some(Boundary::parse(spec)?);
        } else if arg == "--bond-scale" {
            let val = iter
                .next()
                .ok_or_else(|| "missing value after --bond-scale".to_string())?;
            let scale: f32 = val
                .to_string_lossy()
                .parse()
                .map_err(|_| format!("invalid --bond-scale value {:?}", val))?;
            if !scale.is_finite() || !(0.2..=2.5).contains(&scale) {
                return Err("--bond-scale must be between 0.2 and 2.5".to_string());
            }
            opts.bond_cfg.tolerance = scale;
        } else if arg == "--bond-pair" {
            let val = iter
                .next()
                .ok_or_else(|| "missing value after --bond-pair".to_string())?;
            opts.bond_cfg
                .overrides
                .push(BondConfig::parse_pair_override(&val.to_string_lossy())?);
        } else if arg == "--no-bond" {
            let val = iter
                .next()
                .ok_or_else(|| "missing value after --no-bond".to_string())?;
            opts.bond_cfg
                .overrides
                .push(BondConfig::parse_no_bond(&val.to_string_lossy())?);
        } else if arg == "--cell" {
            let val = iter.next().ok_or_else(|| {
                "missing value after --cell (expected .inp, .restart, or .extxyz)".to_string()
            })?;
            opts.cell_path = Some(PathBuf::from(val));
        } else if arg == "--cube" {
            let val = iter
                .next()
                .ok_or_else(|| "missing value after --cube (expected .cube file)".to_string())?;
            opts.cube_path = Some(PathBuf::from(val));
        } else if arg == "--cube-length-unit" {
            let val = iter.next().ok_or_else(|| "missing value after --cube-length-unit".to_string())?;
            opts.cube_length_unit = Some(LengthUnit::parse(&val.to_string_lossy())?);
        } else if arg == "--color-cube" {
            let val = iter
                .next()
                .ok_or_else(|| "missing value after --color-cube (expected .cube file)".to_string())?;
            opts.color_cube_path = Some(PathBuf::from(val));
        } else if arg == "--color-range" || s.starts_with("--color-range=") {
            if opts.color_range == ColorRange::Symmetric {
                return Err("--color-range and --color-symmetric are mutually exclusive".into());
            }
            opts.color_range = if let Some(spec) = s.strip_prefix("--color-range=") {
                parse_color_range(spec)?
            } else {
                let val = iter.next().ok_or("missing MIN:MAX after --color-range")?;
                parse_color_range(&val.to_string_lossy())?
            };
        } else if arg == "--color-symmetric" {
            if matches!(opts.color_range, ColorRange::Explicit(..)) {
                return Err("--color-range and --color-symmetric are mutually exclusive".into());
            }
            opts.color_range = ColorRange::Symmetric;
        } else if arg == "--colorbar-label" {
            let label = iter.next().ok_or("missing TEXT after --colorbar-label")?;
            let label = label.into_string().map_err(|_| COLORBAR_LABEL_ERROR)?;
            if label.is_empty() || label.len() > 48 || !label.bytes().all(|b| (b' '..=b'~').contains(&b)) {
                return Err(COLORBAR_LABEL_ERROR.into());
            }
            opts.colorbar_label = Some(label);
        } else if arg == "--iso-palette" {
            let val = iter.next().ok_or("missing value after --iso-palette (expected vesta, mo-rb, or mo-gp)")?;
            opts.iso_palette = IsoPalette::parse(&val.to_string_lossy())?;
        } else if arg == "--flip-color-sign" {
            opts.flip_color_sign = true;
        } else if arg == "--colormap" {
            let val = iter.next().ok_or_else(|| {
                "missing value after --colormap (expected rainbow, rwb, coolwarm, viridis, plasma, or inferno)"
                    .to_string()
            })?;
            opts.colormap = ColorMap::parse(&val.to_string_lossy())?;
        } else if arg == "--no-spins" {
            opts.show_spins = false;
        } else if arg == "--iso" {
            let val = iter
                .next()
                .ok_or_else(|| "missing value after --iso (expected positive float)".to_string())?;
            let iso: f32 = val
                .to_string_lossy()
                .parse()
                .map_err(|_| format!("invalid --iso value {:?}", val))?;
            if !iso.is_finite() || iso <= 0.0 {
                return Err("--iso must be a finite positive number".to_string());
            }
            opts.iso_value = Some(iso);
        } else if arg == "--iso-sign" {
            let val = iter.next().ok_or_else(|| {
                "missing value after --iso-sign (expected pos, both, or neg)".to_string()
            })?;
            opts.iso_sign = Some(IsoSign::parse(&val.to_string_lossy())?);
        } else if arg == "--no-iso" {
            opts.show_iso = Some(false);
        } else if arg == "--fixed" {
            let val = iter
                .next()
                .ok_or_else(|| "missing value after --fixed (e.g. 1-180)".to_string())?;
            opts.fixed_spec = Some(val.to_string_lossy().into_owned());
        } else if s.starts_with('-') {
            return Err(format!("unknown option: {s}"));
        } else if opts.input_path.is_none() {
            opts.input_path = Some(PathBuf::from(arg));
        } else {
            return Err("expected at most one structure/scene file path".to_string());
        }
    }
    if opts.cube_length_unit.is_some() && opts.cube_path.is_none() && opts.input_path.is_none() {
        return Err("--cube-length-unit requires a primary CUBE path".to_string());
    }
    if opts.render_png.is_some() && opts.smoke_test {
        return Err("--render-png cannot be combined with --smoke-test".into());
    }
    checked_render_size((opts.width.unwrap_or(DEFAULT_WIDTH), opts.height.unwrap_or(DEFAULT_HEIGHT)), opts.supersample)?;
    Ok(opts)
}

fn usage_text() -> &'static str {
    "usage: cp2kkit-viewer [FILE.inp|restart|poscar|vasp|gjf|com|cif|pdb|mol|molden|cube|xyz|extxyz|json] \
[--cell FILE] [--cube FILE] [--cube-length-unit bohr|angstrom] [--color-cube FILE] [--colormap rainbow|rwb|coolwarm|viridis|plasma|inferno] \
[--color-range MIN:MAX | --color-symmetric] [--colorbar-label TEXT] [--iso-palette vesta|mo-rb|mo-gp] \
[--flip-color-sign] [--iso VAL] [--iso-sign pos|both|neg] [--no-iso] [--no-spins] [--mode ball|space|atoms] \
[--light|--dark] [--boundary X0:X1,Y0:Y1,Z0:Z1] [--no-cell] [--bond-scale F] [--bond-pair A-B=MIN:MAX] \
[--no-bond A-B] [--fixed 1-180] [--hide-fixed] [--arrows|--no-arrows] [--smoke-test] [-V|--version] [-h|--help]\n\n\
Isosurface colors:\n\
  --color-range MIN:MAX  Fix the mapped display range (also --color-range=MIN:MAX)\n\
  --color-symmetric      Center the mapped percentile range at zero; excludes --color-range\n\
  --colorbar-label TEXT  Replace the colorbar title (1..=48 printable ASCII characters)\n\
  --iso-palette vesta|mo-rb|mo-gp  Set unmapped lobe colors (default: vesta)\n\n\
PNG export (no X11 window with --render-png):\n\
  --render-png PATH    Render a PNG and exit; cannot be combined with --smoke-test\n\
  --width W --height H Output dimensions, each 1..=8192 (headless default: 1280x860)\n\
  --supersample N      Render at 1x (default), 2x, or 4x; at most 36,000,000 render pixels\n\
  --transparent        Export an RGBA PNG with a transparent background\n\
  --overwrite          Replace a regular output file; never replace input files or symlinks\n\
  --view-axis x|y|z    Align the initial camera\n\
  --rot RX,RY,RZ       Rotate after alignment, in degrees (also --rot=RX,RY,RZ)\n\
  --zoom F             Multiply the fitted camera scale by a positive factor\n\
  --frame N            Select a trajectory frame (one-based)\n\
  --mode-index N       Select a vibration mode (one-based)\n\
  --phase DEG          Set the vibration phase in degrees\n\
  --iso-style smooth|solid|wireframe\n\
  --iso-opacity F      Set smooth isosurface opacity (0.15..=0.96)\n\
  --no-colorbar        Omit the mapped isosurface color scale\n\
  --no-axes            Omit the orientation axes"
}

fn version_text() -> String {
    let name = option_env!("CARGO_PKG_NAME").unwrap_or("cp2kkit-viewer");
    let version = option_env!("CARGO_PKG_VERSION").unwrap_or("0.2.2");
    format!("{name} {version}")
}

fn window_title(
    scene: &Scene,
    frame_idx: usize,
    displayed_atoms: usize,
    mode: DisplayMode,
    theme: Theme,
) -> String {
    let frame = &scene.frames[frame_idx];
    let frame_tag = if scene.frames.len() > 1 {
        format!(" | Frame {}/{}", frame_idx + 1, scene.frames.len())
    } else {
        String::new()
    };
    let count_tag = if displayed_atoms != frame.atoms.len() {
        format!("{}/{} atoms", displayed_atoms, frame.atoms.len())
    } else {
        format!("{} atoms", frame.atoms.len())
    };
    format!(
        "cp2kkit viewer | {} [{} | {} | PBC: {}]{} | {} | {}",
        scene.title,
        frame.formula(),
        count_tag,
        frame.pbc_label(),
        frame_tag,
        mode.label(),
        theme.label(),
    )
}

fn atom_tag(symbol: &str, source_index: usize) -> String {
    format!("{symbol}{source_index}")
}

fn clear_measurement(selected: &mut Vec<usize>) -> bool {
    if selected.is_empty() {
        false
    } else {
        selected.clear();
        true
    }
}

fn fixed_status_label(has_fixed_atoms: bool, show_fixed: bool, mark_fixed: bool) -> Option<&'static str> {
    if !has_fixed_atoms {
        None
    } else if !show_fixed {
        Some("Fixed atoms hidden")
    } else if mark_fixed {
        Some("Fixed marks on")
    } else {
        Some("Fixed marks off")
    }
}

fn format_status_bar(
    display: &DisplayFrame,
    selected: &[usize],
    active_mode: Option<&VibrationMode>,
    amplitude: f32,
    iso: Option<IsoSettings>,
    iso_truncated: bool,
    bonds_truncated: bool,
    has_fixed_atoms: bool,
    show_fixed: bool,
    mark_fixed: bool,
) -> (String, String, bool) {
    let mut right_tags: Vec<String> = Vec::new();
    let mode_text = active_mode.map(|m| {
        let tag = if m.synthetic {
            "SYNTH"
        } else if m.frequency_cm_1 < 0.0 {
            "IMAG"
        } else {
            "MODE"
        };
        format!(
            "{} #{}: {:.1} cm^-1 ({:.1}x)",
            tag, m.mode_id, m.frequency_cm_1, amplitude
        )
    });
    let iso_text = iso.map(|s| {
        if s.visible {
            format!("ISO {} {}", s.sign.label(), format_iso_value(s.value))
        } else {
            "ISO hidden".to_string()
        }
    });

    let (primary, highlight) = match selected {
        [i] => {
            if let Some(a) = display.atoms.get(*i) {
                let role = if a.fixed {
                    match a.fixed_components.as_deref() {
                        Some(comp) if comp != "XYZ" => format!("Fixed {comp}"),
                        _ => "Fixed".to_string(),
                    }
                } else {
                    "Active".to_string()
                };
                let mag = match a.magnetization {
                    Some(m) => format!("  M={m:+.1}"),
                    None => String::new(),
                };
                let shift = if a.shift != [0, 0, 0] {
                    format!("  T({},{},{})", a.shift[0], a.shift[1], a.shift[2])
                } else {
                    String::new()
                };
                (
                    format!(
                        "{}  ({:.2}, {:.2}, {:.2}) \u{00C5}  [{role}]{mag}{shift}",
                        atom_tag(&a.symbol, a.source_index),
                        a.position[0],
                        a.position[1],
                        a.position[2],
                    ),
                    true,
                )
            } else {
                ("Click 1-3 atoms to measure".to_string(), false)
            }
        }
        [i, j] => {
            if let (Some(a), Some(b)) = (display.atoms.get(*i), display.atoms.get(*j)) {
                let d = distance(a.position, b.position);
                (
                    format!(
                        "{}\u{2013}{}  {:.3} \u{00C5}",
                        atom_tag(&a.symbol, a.source_index),
                        atom_tag(&b.symbol, b.source_index),
                        d
                    ),
                    true,
                )
            } else {
                ("Click 1-3 atoms to measure".to_string(), false)
            }
        }
        [i, j, k] => {
            if let (Some(a), Some(b), Some(c)) = (
                display.atoms.get(*i),
                display.atoms.get(*j),
                display.atoms.get(*k),
            ) {
                let ta = atom_tag(&a.symbol, a.source_index);
                let tb = atom_tag(&b.symbol, b.source_index);
                let tc = atom_tag(&c.symbol, c.source_index);
                let d12 = distance(a.position, b.position);
                let d23 = distance(b.position, c.position);
                let ang = angle_deg(a.position, b.position, c.position)
                    .map(|v| format!("{v:.2}\u{00B0}"))
                    .unwrap_or_else(|| "N/A".to_string());
                (
                    format!(
                        "{ta}\u{2013}{tb}\u{2013}{tc}  {ang}  |  {ta}\u{2013}{tb}  {d12:.3} \u{00C5}  |  {tb}\u{2013}{tc}  {d23:.3} \u{00C5}"
                    ),
                    true,
                )
            } else {
                ("Click 1-3 atoms to measure".to_string(), false)
            }
        }
        [i, j, k, l] => {
            if let (Some(a), Some(b), Some(c), Some(d)) = (
                display.atoms.get(*i),
                display.atoms.get(*j),
                display.atoms.get(*k),
                display.atoms.get(*l),
            ) {
                let ta = atom_tag(&a.symbol, a.source_index);
                let tb = atom_tag(&b.symbol, b.source_index);
                let tc = atom_tag(&c.symbol, c.source_index);
                let td = atom_tag(&d.symbol, d.source_index);
                let d_bc = distance(b.position, c.position);
                let phi = dihedral_deg(a.position, b.position, c.position, d.position)
                    .map(|v| format!("{v:.2}\u{00B0}"))
                    .unwrap_or_else(|| "N/A".to_string());
                (
                    format!(
                        "{ta}\u{2013}{tb}\u{2013}{tc}\u{2013}{td}  {phi}  |  {tb}\u{2013}{tc}  {d_bc:.3} \u{00C5}"
                    ),
                    true,
                )
            } else {
                ("Click 1-4 atoms to measure".to_string(), false)
            }
        }
        _ => {
            if let Some(ref mt) = mode_text {
                (mt.clone(), true)
            } else if let Some(ref it) = iso_text {
                (it.clone(), true)
            } else {
                ("Click 1-4 atoms to measure".to_string(), false)
            }
        }
    };

    if !selected.is_empty()
        && let Some(mt) = mode_text
    {
        right_tags.push(mt);
    }
    if (!selected.is_empty() || active_mode.is_some())
        && let Some(it) = iso_text
    {
        right_tags.push(it);
    }
    if display.truncated {
        right_tags.push("Capped".to_string());
    }
    if bonds_truncated {
        right_tags.push("Bonds capped".to_string());
    }
    if iso.is_some_and(|s| s.visible) && iso_truncated {
        right_tags.push("Iso capped".to_string());
    }
    if let Some(fixed_tag) = fixed_status_label(has_fixed_atoms, show_fixed, mark_fixed) {
        right_tags.push(fixed_tag.to_string());
    }
    (primary, right_tags.join("  |  "), highlight)
}

fn viewport_height(canvas_height: usize) -> usize {
    canvas_height
        .saturating_sub(TOOLBAR_HEIGHT + STATUS_BAR_HEIGHT)
        .max(1)
}

fn update_selection(selected: &mut Vec<usize>, hit: Option<usize>) -> bool {
    match hit {
        None => {
            if selected.is_empty() {
                false
            } else {
                selected.clear();
                true
            }
        }
        Some(idx) => {
            if let Some(pos) = selected.iter().position(|&x| x == idx) {
                selected.remove(pos);
            } else if selected.len() >= 4 {
                selected.clear();
                selected.push(idx);
            } else {
                selected.push(idx);
            }
            true
        }
    }
}

fn cube_iso_visible(iso_settings: Option<IsoSettings>, cube_aligned: bool) -> bool {
    cube_aligned && iso_settings.is_some_and(|s| s.visible)
}

fn visible_iso_mesh(
    iso_settings: Option<IsoSettings>,
    iso_mesh: &IsoMesh,
    cube_aligned: bool,
) -> Option<&IsoMesh> {
    cube_iso_visible(iso_settings, cube_aligned).then_some(iso_mesh)
}

fn display_images_changed(prev: &DisplayFrame, next: &DisplayFrame) -> bool {
    prev.atoms.len() != next.atoms.len()
        || prev.atoms.iter().zip(&next.atoms).any(|(a, b)| {
            a.shift != b.shift || a.position != b.position
        })
}

fn frame_switch_needs_refit(
    prev: &DisplayFrame,
    next: &DisplayFrame,
    prev_bounds: (Point, f32),
    next_bounds: (Point, f32),
    view: &View,
    viewport: (usize, usize),
) -> bool {
    if prev.boundary.is_some() || next.boundary.is_some() {
        return false;
    }
    let (next_center, next_radius) = next_bounds;
    if view.bounds_fit_viewport(next_center, next_radius, viewport.0, viewport.1) {
        return false;
    }
    let wrap_mode_changed = prev.periodic_cube_wrapped != next.periodic_cube_wrapped;
    let atom_shift_jumped = prev.atoms.len() != next.atoms.len()
        || prev
            .atoms
            .iter()
            .zip(&next.atoms)
            .any(|(a, b)| a.shift != b.shift && distance(a.position, b.position) > 0.05);
    if wrap_mode_changed && atom_shift_jumped {
        return true;
    }
    if !has_periodic_wrap_jump(prev, next) {
        return false;
    }
    let (prev_center, prev_radius) = prev_bounds;
    distance(prev_center, next_center) > 0.5 * prev_radius.max(next_radius)
}

fn format_interactive_export_messages(
    path: &Path,
    iso_capped: bool,
    atoms_truncated: bool,
    bonds_truncated: bool,
    iso_omitted_notice: Option<&str>,
) -> (String, Vec<String>, String) {
    let mut warnings = Vec::new();
    if iso_capped {
        warnings.push(format!("Warning: PNG export includes an isosurface truncated at the {MAX_ISO_TRIANGLES}-triangle limit"));
    }
    if atoms_truncated {
        warnings.push(format!("Warning: PNG export includes an atom display truncated at the {MAX_DISPLAY_ATOMS}-atom limit"));
    }
    if bonds_truncated {
        warnings.push("Warning: PNG export has a capped bond display; bond display may be incomplete".to_string());
    }
    let mut tags = Vec::new();
    if iso_capped || atoms_truncated || bonds_truncated {
        tags.push("truncated");
    }
    if let Some(reason) = iso_omitted_notice {
        warnings.push(format!("Warning: PNG export omitted isosurface ({reason})"));
        tags.push("isosurface omitted: frame mismatch");
    }
    let suffix = if tags.is_empty() {
        String::new()
    } else {
        format!(" ({})", tags.join(", "))
    };
    let stdout_line = format!("Wrote {}{suffix}", path.display());
    let file_name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    let status_notice = format!("Wrote {file_name}{suffix}");
    (stdout_line, warnings, status_notice)
}

fn active_bond_cfg(opts: &CliOptions, mode: DisplayMode) -> Option<&BondConfig> {
    (mode == DisplayMode::BallAndStick).then_some(&opts.bond_cfg)
}

fn rebuild_for_frame(
    scene: &mut Scene,
    frame_idx: usize,
    boundary: Option<Boundary>,
    bond_cfg: Option<&BondConfig>,
    show_fixed: bool,
    iso_settings: Option<IsoSettings>,
    was_aligned: bool,
) -> (DisplayFrame, Option<IsoMesh>, bool, Option<String>) {
    let prev_periodic = scene.cube.as_ref().is_some_and(|c| c.periodic);
    let (cube_aligned, mismatch_notice) = match scene.sync_cube_for_frame(frame_idx) {
        Ok(()) => (true, None),
        Err(_) => (
            false,
            Some(format!(
                "CUBE hidden on frame {}/{}: atoms do not align with attached grid",
                frame_idx + 1,
                scene.frames.len()
            )),
        ),
    };
    let now_periodic = scene.cube.as_ref().is_some_and(|c| c.periodic);
    let iso_visible = cube_iso_visible(iso_settings, cube_aligned);
    let new_iso = if iso_visible && (!was_aligned || now_periodic != prev_periodic) {
        match (&scene.cube, iso_settings) {
            (Some(cube), Some(settings)) => {
                Some(cube.extract_isosurface(settings, boundary, scene.color_cube.as_ref()))
            }
            _ => None,
        }
    } else {
        None
    };
    let display = scene.build_display_with_bonds(frame_idx, boundary, bond_cfg, show_fixed, iso_visible);
    (display, new_iso, cube_aligned, mismatch_notice)
}

fn apply_cli_camera(view: &mut View, opts: &CliOptions) {
    if let Some(axis) = opts.view_axis {
        view.align_axis(axis);
    }
    if let Some([rx, ry, rz]) = opts.rot_deg {
        view.step_rotate(0, rx);
        view.step_rotate(1, ry);
        view.step_rotate(2, rz);
    }
    if let Some(zoom) = opts.zoom {
        view.multiply_scale(zoom);
    }
}

fn render_offscreen_png(
    display: &DisplayFrame,
    view: &View,
    source_viewport: (usize, usize),
    export_size: (usize, usize),
    supersample: usize,
    mut opts: RenderOptions<'_>,
) -> Result<(Vec<u8>, DrawStats), String> {
    let (w, h) = export_size;
    let (rw, rh) = checked_render_size(export_size, supersample)?;
    let mut export_view = *view;
    let mut factor = supersample as f32;
    if export_size != source_viewport {
        factor *= w.min(h) as f32 / source_viewport.0.min(source_viewport.1).max(1) as f32;
    }
    export_view.scale *= factor;
    export_view.pan_x *= factor;
    export_view.pan_y *= factor;
    opts.top_inset = 0;
    opts.bottom_inset = 0;
    opts.render_scale = supersample as f32;
    let (pixels, draw_stats) = {
        let mut canvas = Canvas::with_size(rw, rh);
        let draw_stats = canvas.draw(display, &export_view, &opts);
        let pixels = if opts.transparent {
            canvas.to_rgba_bytes(supersample)
        } else {
            canvas.to_rgb_bytes(supersample)
        };
        (pixels, draw_stats)
    };
    let encoded = if opts.transparent {
        png::encode_png_rgba(w as u32, h as u32, &pixels)?
    } else {
        png::encode_png_rgb(w as u32, h as u32, &pixels)?
    };
    Ok((encoded, draw_stats))
}

fn main() -> Result<(), Box<dyn Error>> {
    let opts = parse_args(std::env::args_os().skip(1))
        .map_err(|msg| format!("{msg}\n{}", usage_text()))?;
    if opts.show_help {
        println!("{}", usage_text());
        return Ok(());
    }
    if opts.show_version {
        println!("{}", version_text());
        return Ok(());
    }

    let mut protected_inputs: Vec<PathBuf> = [&opts.input_path, &opts.cell_path, &opts.cube_path, &opts.color_cube_path]
        .into_iter().flatten().cloned().collect();
    if let Some(path) = &opts.render_png {
        png::validate_export_target(path, opts.overwrite, &protected_inputs)?;
    }

    let mut scene = match &opts.input_path {
        Some(path) if opts.cube_path.is_none() && opts.cube_length_unit.is_some() => {
            cube::load_cube_file(path, opts.cube_length_unit)?
        }
        Some(path) => Scene::from_file(path)?,
        None => Scene::synthetic_demo(),
    };
    if let Some(cell_path) = &opts.cell_path {
        scene.attach_reference_cell(cell_path)?;
    }
    let mut frame_idx = opts.frame_one_based.unwrap_or(1) - 1;
    if frame_idx >= scene.frames.len() {
        return Err(format!("--frame {} is out of range ({} frames)", frame_idx + 1, scene.frames.len()).into());
    }
    if let Some(cube_path) = &opts.cube_path {
        scene.attach_cube_for_frame(cube_path, opts.cube_length_unit, frame_idx)?;
    }
    if let Some(color_cube_path) = &opts.color_cube_path {
        scene.attach_color_cube_for_frame(color_cube_path, frame_idx)?;
    }
    protected_inputs.extend(scene.source_paths.iter().cloned());
    if let Some(path) = &opts.render_png {
        png::validate_export_target(path, opts.overwrite, &protected_inputs)?;
    }
    if let Some(spec) = &opts.fixed_spec {
        scene.apply_fixed_spec(spec)?;
    }

    let mut iso_settings: Option<IsoSettings> = scene.cube.as_ref().map(|c| {
        let mut s = c.default_iso_settings();
        if let Some(v) = opts.iso_value {
            s.value = v;
        }
        if let Some(sign) = opts.iso_sign {
            s.sign = sign;
        }
        if let Some(vis) = opts.show_iso {
            s.visible = vis;
        }
        if let Some(style) = opts.iso_style {
            s.style = style;
        }
        if let Some(opacity) = opts.iso_opacity {
            s.opacity = opacity;
        }
        s.flip_color_sign = opts.flip_color_sign;
        s.colormap = opts.colormap;
        s.color_range = opts.color_range;
        s.palette = opts.iso_palette;
        s
    });

    let mut mode_idx = opts.mode_one_based.unwrap_or(1) - 1;
    if let Some(mode) = opts.mode_one_based {
        if scene.modes.is_empty() {
            return Err("--mode-index requires a scene with vibration modes".into());
        }
        if mode_idx >= scene.modes.len() {
            return Err(format!("--mode-index {mode} is out of range ({} modes)", scene.modes.len()).into());
        }
    }
    let mut phase = opts.phase_deg.unwrap_or(0.0).to_radians();
    let mut display_mode = opts.mode;
    let mut theme = opts.theme;
    let mut show_cell = opts.show_cell;
    let mut show_fixed = opts.show_fixed;
    let mut dim_fixed = true;
    let mut show_spins = opts.show_spins;
    let mut amplitude = 1.0_f32;
    let mut show_arrows = opts.show_arrows.unwrap_or(!scene.modes.is_empty());
    let has_cell = scene.frames[frame_idx].cell.is_some();
    let has_spins = scene.frames[frame_idx]
        .atoms
        .iter()
        .any(|a| a.magnetization.is_some_and(|m| m.abs() > 1e-4));
    let initial_boundary = if has_cell { opts.boundary } else { None };
    let initial_iso_toolbar = scene
        .cube
        .as_ref()
        .zip(iso_settings)
        .map(|(c, s)| (s.value, c.suggested_presets()));
    let mut toolbar = Toolbar::new(
        has_cell,
        initial_boundary,
        scene.modes.len(),
        initial_iso_toolbar,
        scene.color_cube.is_some(),
        has_spins,
    );
    let mut cube_aligned = true;
    let mut cube_mismatch_notice: Option<String> = None;
    let mut display = scene.build_display_with_bonds(
        frame_idx,
        toolbar.active_boundary(),
        active_bond_cfg(&opts, display_mode),
        show_fixed,
        cube_iso_visible(iso_settings, cube_aligned),
    );
    let mut iso_mesh: IsoMesh = match (&scene.cube, iso_settings) {
        (Some(cube), Some(settings)) => {
            cube.extract_isosurface(settings, toolbar.active_boundary(), scene.color_cube.as_ref())
        }
        _ => IsoMesh::default(),
    };
    let mut selected: Vec<usize> = Vec::new();

    if let Some(path) = &opts.render_png {
        let visible_iso = visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned);
        if visible_iso.is_some_and(|mesh| mesh.truncated) {
            return Err(format!(
                "Refusing headless PNG export: isosurface was truncated at the {MAX_ISO_TRIANGLES}-triangle limit (raise --iso, narrow --boundary, or pass --no-iso)"
            ).into());
        }
        if display.truncated {
            return Err(format!(
                "Refusing headless PNG export: displayed atoms were truncated at the {MAX_DISPLAY_ATOMS}-atom limit (narrow --boundary or pass --hide-fixed)"
            ).into());
        }
        let size = (opts.width.unwrap_or(DEFAULT_WIDTH), opts.height.unwrap_or(DEFAULT_HEIGHT));
        let mut view = View::fit_frame_with_iso(&display, visible_iso, size.0, size.1, show_cell);
        apply_cli_camera(&mut view, &opts);
        let ropts = RenderOptions {
            transparent: opts.transparent,
            render_scale: 1.0,
            show_axes: opts.show_axes,
            show_colorbar: opts.show_colorbar,
            mode: display_mode,
            theme,
            top_inset: 0,
            bottom_inset: 0,
            show_cell,
            dim_fixed,
            show_spins,
            active_mode: scene.modes.get(mode_idx),
            phase_offset: phase.sin(),
            amplitude,
            show_arrows,
            iso_mesh: visible_iso,
            iso_style: iso_settings.map_or(IsoStyle::Smooth, |s| s.style),
            iso_opacity: iso_settings.map_or(DEFAULT_ISO_OPACITY, |s| s.opacity),
            iso_flip_sign: iso_settings.is_some_and(|s| s.flip_color_sign),
            iso_colormap: iso_settings.map_or(ColorMap::Rainbow, |s| s.colormap),
            colorbar_label: opts.colorbar_label.as_deref(),
            selected: &selected,
        };
        let (bytes, draw_stats) = render_offscreen_png(&display, &view, size, size, opts.supersample, ropts)?;
        png::write_png_safely(path, &bytes, opts.overwrite, &protected_inputs)?;
        if draw_stats.bonds_truncated {
            eprintln!("Warning: bond display was capped; bond display may be incomplete");
        }
        println!("Wrote {} ({}x{}, {}, ss={})", path.display(), size.0, size.1,
            if opts.transparent { "RGBA" } else { "RGB" }, opts.supersample);
        return Ok(());
    }

    let title = window_title(
        &scene,
        frame_idx,
        display.atoms.len(),
        display_mode,
        theme,
    );
    let window_options = WindowOptions {
        resize: true,
        scale_mode: ScaleMode::UpperLeft,
        ..WindowOptions::default()
    };
    let mut window = Window::new(&title, DEFAULT_WIDTH, DEFAULT_HEIGHT, window_options)?;
    window.set_target_fps(30);

    let (init_w, init_h) = window.get_size();
    let mut canvas = Canvas::with_size(init_w.max(1), init_h.max(1));
    let mut view = View::fit_frame_with_iso(
        &display,
        visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned),
        canvas.width(),
        viewport_height(canvas.height()),
        show_cell,
    );
    apply_cli_camera(&mut view, &opts);
    let mut export_notice: Option<(String, Instant)> = None;
    let mut left_mouse: Option<(f32, f32)> = None;
    let mut press_origin: Option<(f32, f32)> = None;
    let mut dragged_rot = false;
    let mut pan_mouse: Option<(f32, f32)> = None;
    let mut was_left_down = false;
    let mut was_pan_down = false;
    let mut dragging_3d_rot = false;
    let mut dragging_3d_pan = false;
    let mut clear_hovered = false;
    let mut clear_pressed = false;
    let mut playing = opts.smoke_test;
    let mut redraw = true;
    let mut present = true;
    let mut last = Instant::now();
    let mut last_present = last;
    let mut last_frame_step = last;
    let mut was_active = window.is_active();
    let mut frames = 0usize;

    while window.is_open() {
        let now = Instant::now();
        let mut title_dirty = false;
        let mut export_requested = None;
        if export_notice.as_ref().is_some_and(|(_, until)| now >= *until) {
            export_notice = None;
            redraw = true;
        }

        let (win_w, win_h) = window.get_size();
        if win_w > 0 && win_h > 0 && canvas.resize(win_w, win_h) {
            redraw = true;
            present = true;
        }

        if playing {
            if !scene.modes.is_empty() {
                let dt = (now - last).as_secs_f32();
                if dt > 0.0 {
                    phase = (phase + dt * std::f32::consts::TAU).rem_euclid(std::f32::consts::TAU);
                    redraw = true;
                }
            } else if scene.frames.len() > 1
                && now.saturating_duration_since(last_frame_step) >= TRAJECTORY_FRAME_INTERVAL
            {
                frame_idx = (frame_idx + 1) % scene.frames.len();
                let prev_bounds = display.bounds_with_iso(
                    show_cell,
                    visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned),
                );
                let (next_display, next_iso, aligned, notice) = rebuild_for_frame(
                    &mut scene,
                    frame_idx,
                    toolbar.active_boundary(),
                    active_bond_cfg(&opts, display_mode),
                    show_fixed,
                    iso_settings,
                    cube_aligned,
                );
                if let Some(mesh) = next_iso {
                    iso_mesh = mesh;
                }
                cube_aligned = aligned;
                cube_mismatch_notice = notice;
                let next_iso_vis = visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned);
                let next_bounds = next_display.bounds_with_iso(show_cell, next_iso_vis);
                let refit = frame_switch_needs_refit(
                    &display,
                    &next_display,
                    prev_bounds,
                    next_bounds,
                    &view,
                    (canvas.width(), viewport_height(canvas.height())),
                );
                display = next_display;
                selected.clear();
                if refit {
                    view.refit_preserving_orientation_with_iso(
                        &display,
                        next_iso_vis,
                        canvas.width(),
                        viewport_height(canvas.height()),
                        show_cell,
                    );
                }
                last_frame_step = now;
                redraw = true;
                title_dirty = true;
            }
        }
        last = now;

        let shift_held = window.is_key_down(Key::LeftShift) || window.is_key_down(Key::RightShift);
        let mut pending_action: Option<ToolbarAction> = None;
        if toolbar.is_editing() {
            let pressed_keys = window.get_keys_pressed(KeyRepeat::Yes);
            if !pressed_keys.is_empty() {
                let (d, act) = toolbar.handle_keys(&pressed_keys);
                redraw |= d;
                pending_action = act;
            }
        } else {
            if window.is_key_pressed(Key::Escape, KeyRepeat::No) {
                if toolbar.open_menu() != OpenMenu::None {
                    let (d, act) = toolbar.close_menus();
                    redraw |= d;
                    pending_action = act;
                } else {
                    break;
                }
            }
            if window.is_key_pressed(Key::P, KeyRepeat::No) {
                pending_action = Some(ToolbarAction::ExportPng { transparent: shift_held || opts.transparent });
            }
            if window.is_key_pressed(Key::Space, KeyRepeat::No) {
                pending_action = Some(ToolbarAction::TogglePlay);
            }
            if scene.frames.len() > 1 {
                let step = if window.is_key_pressed(Key::Right, KeyRepeat::Yes) {
                    Some(1)
                } else if window.is_key_pressed(Key::Left, KeyRepeat::Yes) {
                    Some(scene.frames.len() - 1)
                } else {
                    None
                };
                if let Some(step) = step {
                    playing = false;
                    frame_idx = (frame_idx + step) % scene.frames.len();
                    let prev_bounds = display.bounds_with_iso(
                        show_cell,
                        visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned),
                    );
                    let (next_display, next_iso, aligned, notice) = rebuild_for_frame(
                        &mut scene,
                        frame_idx,
                        toolbar.active_boundary(),
                        active_bond_cfg(&opts, display_mode),
                        show_fixed,
                        iso_settings,
                        cube_aligned,
                    );
                    if let Some(mesh) = next_iso {
                        iso_mesh = mesh;
                    }
                    cube_aligned = aligned;
                    cube_mismatch_notice = notice;
                    let next_iso_vis = visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned);
                    let next_bounds = next_display.bounds_with_iso(show_cell, next_iso_vis);
                    let refit = frame_switch_needs_refit(
                        &display,
                        &next_display,
                        prev_bounds,
                        next_bounds,
                        &view,
                        (canvas.width(), viewport_height(canvas.height())),
                    );
                    display = next_display;
                    selected.clear();
                    if refit {
                        view.refit_preserving_orientation_with_iso(
                            &display,
                            next_iso_vis,
                            canvas.width(),
                            viewport_height(canvas.height()),
                            show_cell,
                        );
                    }
                    redraw = true;
                    title_dirty = true;
                }
            } else if scene.modes.len() > 1 {
                if window.is_key_pressed(Key::Right, KeyRepeat::Yes) {
                    pending_action = Some(ToolbarAction::StepMode(1));
                } else if window.is_key_pressed(Key::Left, KeyRepeat::Yes) {
                    pending_action = Some(ToolbarAction::StepMode(-1));
                }
            }
            if window.is_key_pressed(Key::U, KeyRepeat::No) && has_cell {
                pending_action = Some(ToolbarAction::ToggleCell);
            }
            if window.is_key_pressed(Key::H, KeyRepeat::No) {
                pending_action = Some(ToolbarAction::ToggleShowFixed);
            }
            if window.is_key_pressed(Key::B, KeyRepeat::No) {
                pending_action = Some(ToolbarAction::CycleDisplayMode);
            }
            if window.is_key_pressed(Key::T, KeyRepeat::No) {
                theme = theme.toggle();
                redraw = true;
                title_dirty = true;
            }
            if window.is_key_pressed(Key::F, KeyRepeat::No) {
                pending_action = Some(ToolbarAction::ToggleMarkFixed);
            }
            if window.is_key_pressed(Key::A, KeyRepeat::No) && !scene.modes.is_empty() {
                show_arrows = !show_arrows;
                redraw = true;
            }
            if window.is_key_pressed(Key::M, KeyRepeat::No) && !scene.modes.is_empty() {
                pending_action = Some(ToolbarAction::FocusMoving);
            }
            if window.is_key_pressed(Key::I, KeyRepeat::No) && iso_settings.is_some() {
                pending_action = Some(ToolbarAction::ToggleIso);
            }
            if window.is_key_pressed(Key::O, KeyRepeat::No) && iso_settings.is_some() {
                pending_action = Some(ToolbarAction::CycleIsoStyle);
            }
            if window.is_key_pressed(Key::K, KeyRepeat::No) && scene.color_cube.is_some() {
                pending_action = Some(ToolbarAction::CycleColorMap);
            }
            if window.is_key_pressed(Key::S, KeyRepeat::No) && has_spins {
                pending_action = Some(ToolbarAction::ToggleSpins);
            }
            if window.is_key_pressed(Key::LeftBracket, KeyRepeat::Yes) && !scene.modes.is_empty() {
                amplitude = (amplitude * 0.85).clamp(0.1, 6.0);
                redraw = true;
            }
            if window.is_key_pressed(Key::RightBracket, KeyRepeat::Yes) && !scene.modes.is_empty()
            {
                amplitude = (amplitude / 0.85).clamp(0.1, 6.0);
                redraw = true;
            }
            if window.is_key_pressed(Key::C, KeyRepeat::No) {
                redraw |= clear_measurement(&mut selected);
            }
            if window.is_key_pressed(Key::R, KeyRepeat::No) {
                view = View::fit_frame_with_iso(
                    &display,
                    visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned),
                    canvas.width(),
                    viewport_height(canvas.height()),
                    show_cell,
                );
                redraw = true;
            }
            if window.is_key_pressed(Key::Key1, KeyRepeat::No) {
                redraw |= view.align_axis(0);
            }
            if window.is_key_pressed(Key::Key2, KeyRepeat::No) {
                redraw |= view.align_axis(1);
            }
            if window.is_key_pressed(Key::Key3, KeyRepeat::No) {
                redraw |= view.align_axis(2);
            }
            if window.is_key_pressed(Key::Q, KeyRepeat::Yes) {
                redraw |= view.roll(-0.08);
            }
            if window.is_key_pressed(Key::E, KeyRepeat::Yes) {
                redraw |= view.roll(0.08);
            }
        }

        let hover_pos = window.get_mouse_pos(MouseMode::Discard);
        redraw |= toolbar.update_hover(hover_pos);
        let clear_rect = clear_button_rect(canvas.width(), canvas.height());
        let next_clear_hover = !selected.is_empty()
            && hover_pos.is_some_and(|(mx, my)| clear_rect.contains(mx, my));
        if next_clear_hover != clear_hovered {
            clear_hovered = next_clear_hover;
            redraw = true;
        }

        let ctrl_held =
            window.is_key_down(Key::LeftCtrl) || window.is_key_down(Key::RightCtrl);
        let left_down = window.get_mouse_down(MouseButton::Left);
        let pan_down = window.get_mouse_down(MouseButton::Right)
            || window.get_mouse_down(MouseButton::Middle)
            || (left_down && shift_held);
        let rot_down = left_down && !shift_held;

        if !window.is_active() {
            left_mouse = None;
            press_origin = None;
            dragged_rot = false;
            pan_mouse = None;
            dragging_3d_rot = false;
            dragging_3d_pan = false;
            if clear_pressed {
                clear_pressed = false;
                redraw = true;
            }
            redraw |= toolbar.release_press();
        } else {
            if rot_down && !was_left_down {
                if let Some((mx, my)) = hover_pos {
                    if toolbar.contains_point(mx, my) {
                        let (ui_dirty, action) = toolbar.click(mx, my);
                        redraw |= ui_dirty;
                        if action.is_some() {
                            pending_action = action;
                        }
                        dragging_3d_rot = false;
                        left_mouse = None;
                        press_origin = None;
                    } else if my >= (canvas.height().saturating_sub(STATUS_BAR_HEIGHT)) as f32 {
                        let (d, act) = toolbar.close_menus();
                        redraw |= d;
                        if act.is_some() {
                            pending_action = act;
                        }
                        if !selected.is_empty() && clear_rect.contains(mx, my) {
                            clear_pressed = true;
                            redraw |= clear_measurement(&mut selected);
                            clear_hovered = false;
                        }
                        dragging_3d_rot = false;
                        left_mouse = None;
                        press_origin = None;
                    } else {
                        let had_menu = toolbar.open_menu() != OpenMenu::None;
                        let (d, act) = toolbar.close_menus();
                        redraw |= d;
                        if act.is_some() {
                            pending_action = act;
                        }
                        if !had_menu {
                            dragging_3d_rot = true;
                            dragged_rot = false;
                            press_origin = Some((mx, my));
                            left_mouse = Some((mx, my));
                        }
                    }
                }
            } else if rot_down && dragging_3d_rot {
                let next = window.get_mouse_pos(MouseMode::Pass);
                if let (Some((old_x, old_y)), Some((x, y))) = (left_mouse, next) {
                    if let Some((ox, oy)) = press_origin
                        && (x - ox).hypot(y - oy) >= CLICK_DRAG_THRESHOLD_PX
                    {
                        dragged_rot = true;
                    }
                    if dragged_rot {
                        if ctrl_held {
                            redraw |= view.roll((x - old_x) * 0.008);
                        } else {
                            redraw |= view.rotate(x - old_x, y - old_y);
                        }
                    }
                }
                left_mouse = next;
            } else if !rot_down {
                if clear_pressed {
                    clear_pressed = false;
                    redraw = true;
                }
                if was_left_down && dragging_3d_rot && !dragged_rot
                    && let Some((mx, my)) = press_origin
                {
                    let ropts = RenderOptions {
                        transparent: false,
                        render_scale: 1.0,
                        show_axes: true,
                        show_colorbar: true,
                        mode: display_mode,
                        theme,
                        top_inset: TOOLBAR_HEIGHT,
                        bottom_inset: STATUS_BAR_HEIGHT,
                        show_cell,
                        dim_fixed,
                        show_spins,
                        active_mode: scene.modes.get(mode_idx),
                        phase_offset: if scene.modes.is_empty() { 0.0 } else { phase.sin() },
                        amplitude,
                        show_arrows,
                        iso_mesh: None,
                        iso_style: IsoStyle::Smooth,
                        iso_opacity: DEFAULT_ISO_OPACITY,
                        iso_flip_sign: false,
                        iso_colormap: ColorMap::Rainbow,
                        colorbar_label: None,
                        selected: &selected,
                    };
                    let hit = pick_atom(
                        &display,
                        &view,
                        canvas.width(),
                        canvas.height(),
                        &ropts,
                        mx,
                        my,
                    );
                    redraw |= update_selection(&mut selected, hit);
                }
                dragging_3d_rot = false;
                dragged_rot = false;
                press_origin = None;
                left_mouse = None;
                redraw |= toolbar.release_press();
            }

            if pan_down && !was_pan_down {
                if let Some((mx, my)) = hover_pos
                    && !toolbar.contains_point(mx, my)
                    && my < (canvas.height().saturating_sub(STATUS_BAR_HEIGHT)) as f32
                {
                    let (d, act) = toolbar.close_menus();
                    redraw |= d;
                    if act.is_some() {
                        pending_action = act;
                    }
                    dragging_3d_pan = true;
                    pan_mouse = Some((mx, my));
                }
            } else if pan_down && dragging_3d_pan {
                let next = window.get_mouse_pos(MouseMode::Pass);
                if let (Some((old_x, old_y)), Some((x, y))) = (pan_mouse, next) {
                    redraw |= view.pan(x - old_x, y - old_y, canvas.width(), canvas.height());
                }
                pan_mouse = next;
            } else if !pan_down {
                dragging_3d_pan = false;
                pan_mouse = None;
            }
        }
        was_left_down = rot_down;
        was_pan_down = pan_down;

        if let Some(act) = pending_action {
            let was_visible = cube_iso_visible(iso_settings, cube_aligned);
            match act {
                ToolbarAction::ExportPng { transparent } => {
                    export_requested = Some(transparent);
                    redraw = true;
                }
                ToolbarAction::AlignAxis(axis) => {
                    redraw |= view.align_axis(axis);
                }
                ToolbarAction::StepRotate { axis, degrees } => {
                    redraw |= view.step_rotate(axis, degrees);
                }
                ToolbarAction::SetBoundary(bnd) => {
                    display = scene.build_display_with_bonds(
                        frame_idx,
                        bnd,
                        active_bond_cfg(&opts, display_mode),
                        show_fixed,
                        cube_iso_visible(iso_settings, cube_aligned),
                    );
                    selected.clear();
                    if cube_aligned
                        && let (Some(cube), Some(settings)) = (&scene.cube, iso_settings)
                    {
                        iso_mesh =
                            cube.extract_isosurface(settings, bnd, scene.color_cube.as_ref());
                    }
                    view.refit_preserving_orientation_with_iso(
                        &display,
                        visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned),
                        canvas.width(),
                        viewport_height(canvas.height()),
                        show_cell,
                    );
                    redraw = true;
                    title_dirty = true;
                }
                ToolbarAction::ToggleCell => {
                    show_cell = !show_cell;
                    view.refit_preserving_orientation_with_iso(
                        &display,
                        visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned),
                        canvas.width(),
                        viewport_height(canvas.height()),
                        show_cell,
                    );
                    redraw = true;
                }
                ToolbarAction::ToggleShowFixed => {
                    show_fixed = !show_fixed;
                    display = scene.build_display_with_bonds(
                        frame_idx,
                        toolbar.active_boundary(),
                        active_bond_cfg(&opts, display_mode),
                        show_fixed,
                        cube_iso_visible(iso_settings, cube_aligned),
                    );
                    selected.clear();
                    view.refit_preserving_orientation_with_iso(
                        &display,
                        visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned),
                        canvas.width(),
                        viewport_height(canvas.height()),
                        show_cell,
                    );
                    redraw = true;
                    title_dirty = true;
                }
                ToolbarAction::ToggleMarkFixed => {
                    dim_fixed = !dim_fixed;
                    redraw = true;
                }
                ToolbarAction::CycleDisplayMode => {
                    let had_bonds = display_mode == DisplayMode::BallAndStick;
                    display_mode = display_mode.next();
                    let wants_bonds = display_mode == DisplayMode::BallAndStick;
                    if had_bonds != wants_bonds {
                        display = scene.build_display_with_bonds(
                            frame_idx,
                            toolbar.active_boundary(),
                            active_bond_cfg(&opts, display_mode),
                            show_fixed,
                            cube_iso_visible(iso_settings, cube_aligned),
                        );
                    }
                    redraw = true;
                    title_dirty = true;
                }
                ToolbarAction::ToggleTheme => {
                    theme = theme.toggle();
                    redraw = true;
                    title_dirty = true;
                }
                ToolbarAction::ResetView => {
                    view = View::fit_frame_with_iso(
                        &display,
                        visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned),
                        canvas.width(),
                        viewport_height(canvas.height()),
                        show_cell,
                    );
                    redraw = true;
                }
                ToolbarAction::StepMode(delta) => {
                    if !scene.modes.is_empty() {
                        let len = scene.modes.len() as isize;
                        mode_idx = ((mode_idx as isize + delta).rem_euclid(len)) as usize;
                        toolbar.ensure_mode_visible(mode_idx);
                        if !playing {
                            phase = 0.0;
                        }
                        redraw = true;
                    }
                }
                ToolbarAction::SelectMode(idx) => {
                    if !scene.modes.is_empty() {
                        mode_idx = idx.min(scene.modes.len() - 1);
                        toolbar.ensure_mode_visible(mode_idx);
                        if !playing {
                            phase = 0.0;
                        }
                        redraw = true;
                    }
                }
                ToolbarAction::TogglePlay => {
                    playing = !playing;
                    last_frame_step = now;
                    redraw = true;
                }
                ToolbarAction::ScaleAmplitude(factor) => {
                    if !scene.modes.is_empty() && factor.is_finite() && factor > 0.0 {
                        amplitude = (amplitude * factor).clamp(0.1, 6.0);
                        redraw = true;
                    }
                }
                ToolbarAction::FocusMoving => {
                    if let Some(m) = scene.modes.get(mode_idx)
                        && let Some((center, radius)) = display.moving_bounds(m)
                    {
                        view.refit_to_bounds(
                            center,
                            radius,
                            canvas.width(),
                            viewport_height(canvas.height()),
                        );
                        redraw = true;
                    }
                }
                ToolbarAction::ToggleArrows => {
                    show_arrows = !show_arrows;
                    redraw = true;
                }
                ToolbarAction::ToggleIso => {
                    if let (Some(cube), Some(settings)) = (&scene.cube, &mut iso_settings) {
                        settings.visible = !settings.visible;
                        if cube_aligned {
                            iso_mesh = cube.extract_isosurface(
                                *settings,
                                toolbar.active_boundary(),
                                scene.color_cube.as_ref(),
                            );
                        } else if let Some(notice) = &cube_mismatch_notice {
                            export_notice = Some((notice.clone(), now + Duration::from_secs(5)));
                        }
                        redraw = true;
                    }
                }
                ToolbarAction::CycleIsoStyle => {
                    if let Some(settings) = &mut iso_settings {
                        settings.style = settings.style.next();
                        redraw = true;
                    }
                }
                ToolbarAction::AdjustIsoOpacity(delta) => {
                    if let Some(settings) = &mut iso_settings {
                        settings.opacity = (settings.opacity + delta).clamp(0.20, 0.95);
                        settings.style = IsoStyle::Smooth;
                        settings.visible = true;
                        if !was_visible
                            && cube_iso_visible(Some(*settings), cube_aligned)
                            && let Some(cube) = &scene.cube
                        {
                            iso_mesh = cube.extract_isosurface(
                                *settings,
                                toolbar.active_boundary(),
                                scene.color_cube.as_ref(),
                            );
                        } else if !cube_aligned && let Some(notice) = &cube_mismatch_notice {
                            export_notice = Some((notice.clone(), now + Duration::from_secs(5)));
                        }
                        redraw = true;
                    }
                }
                ToolbarAction::ToggleFlipColorSign => {
                    if let (Some(cube), Some(settings)) = (&scene.cube, &mut iso_settings) {
                        settings.flip_color_sign = !settings.flip_color_sign;
                        settings.visible = true;
                        if cube_aligned {
                            iso_mesh = cube.extract_isosurface(
                                *settings,
                                toolbar.active_boundary(),
                                scene.color_cube.as_ref(),
                            );
                        } else if let Some(notice) = &cube_mismatch_notice {
                            export_notice = Some((notice.clone(), now + Duration::from_secs(5)));
                        }
                        redraw = true;
                    }
                }
                ToolbarAction::CycleColorMap => {
                    if let Some(settings) = &mut iso_settings {
                        settings.colormap = settings.colormap.next();
                        redraw = true;
                    }
                }
                ToolbarAction::ToggleSpins => {
                    show_spins = !show_spins;
                    redraw = true;
                }
                ToolbarAction::SetIsoSign(sign) => {
                    if let (Some(cube), Some(settings)) = (&scene.cube, &mut iso_settings) {
                        settings.sign = sign;
                        settings.visible = true;
                        if cube_aligned {
                            iso_mesh = cube.extract_isosurface(
                                *settings,
                                toolbar.active_boundary(),
                                scene.color_cube.as_ref(),
                            );
                        } else if let Some(notice) = &cube_mismatch_notice {
                            export_notice = Some((notice.clone(), now + Duration::from_secs(5)));
                        }
                        redraw = true;
                    }
                }
                ToolbarAction::SetIsoValue(val) => {
                    if val.is_finite()
                        && val > 0.0
                        && let (Some(cube), Some(settings)) = (&scene.cube, &mut iso_settings)
                    {
                        settings.value = val;
                        settings.visible = true;
                        toolbar.sync_iso_value(val);
                        if cube_aligned {
                            iso_mesh = cube.extract_isosurface(
                                *settings,
                                toolbar.active_boundary(),
                                scene.color_cube.as_ref(),
                            );
                        } else if let Some(notice) = &cube_mismatch_notice {
                            export_notice = Some((notice.clone(), now + Duration::from_secs(5)));
                        }
                        redraw = true;
                    }
                }
                ToolbarAction::ScaleIsoValue(factor) => {
                    if factor.is_finite()
                        && factor > 0.0
                        && let (Some(cube), Some(settings)) = (&scene.cube, &mut iso_settings)
                    {
                        let next = (settings.value * factor).clamp(1e-7, 1e4);
                        settings.value = next;
                        settings.visible = true;
                        toolbar.sync_iso_value(next);
                        if cube_aligned {
                            iso_mesh = cube.extract_isosurface(
                                *settings,
                                toolbar.active_boundary(),
                                scene.color_cube.as_ref(),
                            );
                        } else if let Some(notice) = &cube_mismatch_notice {
                            export_notice = Some((notice.clone(), now + Duration::from_secs(5)));
                        }
                        redraw = true;
                    }
                }
            }
            // With no explicit boundary, changing visibility can switch the atom and bond images.
            let now_visible = cube_iso_visible(iso_settings, cube_aligned);
            if was_visible != now_visible
                && toolbar.active_boundary().is_none()
                && scene.cube.as_ref().is_some_and(|c| c.periodic)
            {
                let next_display = scene.build_display_with_bonds(
                    frame_idx, None, active_bond_cfg(&opts, display_mode), show_fixed, now_visible,
                );
                let images_changed = display_images_changed(&display, &next_display);
                display = next_display;
                if images_changed {
                    selected.clear();
                    view.refit_preserving_orientation_with_iso(
                        &display,
                        visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned),
                        canvas.width(),
                        viewport_height(canvas.height()),
                        show_cell,
                    );
                }
            }
        }

        if let Some((_, dy)) = window.get_scroll_wheel() {
            if toolbar.open_menu() == OpenMenu::Modes
                && hover_pos.is_some_and(|(mx, my)| toolbar.contains_point(mx, my))
            {
                redraw |= toolbar.scroll_modes(dy);
            } else {
                redraw |= view.zoom(dy);
            }
        }

        if title_dirty {
            window.set_title(&window_title(
                &scene,
                frame_idx,
                display.atoms.len(),
                display_mode,
                theme,
            ));
        }

        let active = window.is_active();
        if (active && !was_active)
            || now.saturating_duration_since(last_present) >= IDLE_PRESENT_INTERVAL
        {
            present = true;
        }
        was_active = active;

        if redraw {
            let active_mode = scene.modes.get(mode_idx);
            let ropts = RenderOptions {
                transparent: false,
                render_scale: 1.0,
                show_axes: opts.show_axes,
                show_colorbar: opts.show_colorbar,
                mode: display_mode,
                theme,
                top_inset: TOOLBAR_HEIGHT,
                bottom_inset: STATUS_BAR_HEIGHT,
                show_cell,
                dim_fixed,
                show_spins,
                active_mode,
                phase_offset: if active_mode.is_some() { phase.sin() } else { 0.0 },
                amplitude,
                show_arrows,
                iso_mesh: visible_iso_mesh(iso_settings, &iso_mesh, cube_aligned),
                iso_style: iso_settings.map_or(IsoStyle::Smooth, |s| s.style),
                iso_opacity: iso_settings.map_or(DEFAULT_ISO_OPACITY, |s| s.opacity),
                iso_flip_sign: iso_settings.is_some_and(|s| s.flip_color_sign),
                iso_colormap: iso_settings.map_or(ColorMap::Rainbow, |s| s.colormap),
                colorbar_label: opts.colorbar_label.as_deref(),
                selected: &selected,
            };
            if let Some(transparent) = export_requested {
                let result = (|| -> Result<(PathBuf, DrawStats), String> {
                    let cwd = std::env::current_dir().map_err(|e| format!("Cannot get current directory: {e}"))?;
                    let path = png::next_non_clobbering_export_path(opts.input_path.as_deref(), &cwd)?;
                    png::validate_export_target(&path, false, &protected_inputs)?;
                    let viewport = (canvas.width(), viewport_height(canvas.height()));
                    let size = (opts.width.unwrap_or(viewport.0), opts.height.unwrap_or(viewport.1));
                    let (bytes, draw_stats) = render_offscreen_png(&display, &view, viewport, size, opts.supersample,
                        RenderOptions { transparent, ..ropts })?;
                    png::write_png_safely(&path, &bytes, false, &protected_inputs)?;
                    Ok((path, draw_stats))
                })();
                let notice = match result {
                    Ok((path, draw_stats)) => {
                        let iso_capped = ropts.iso_mesh.is_some_and(|mesh| mesh.truncated);
                        let iso_omitted_notice = (!cube_aligned && iso_settings.is_some_and(|s| s.visible))
                            .then_some(cube_mismatch_notice.as_deref().unwrap_or(
                                "attached CUBE does not align with current frame",
                            ));
                        let (stdout_line, warnings, status_notice) = format_interactive_export_messages(
                            &path, iso_capped, display.truncated, draw_stats.bonds_truncated, iso_omitted_notice,
                        );
                        println!("{stdout_line}");
                        for warning in warnings {
                            eprintln!("{warning}");
                        }
                        status_notice
                    }
                    Err(error) => {
                        eprintln!("PNG export failed: {error}");
                        format!("PNG export failed: {error}")
                    }
                };
                export_notice = Some((notice, Instant::now() + Duration::from_secs(5)));
            }
            let draw_stats = canvas.draw(&display, &view, &ropts);
            let has_fixed_atoms = scene.frames[frame_idx].atoms.iter().any(|a| a.fixed);
            let (primary, secondary, highlight) = format_status_bar(
                &display,
                &selected,
                active_mode,
                amplitude,
                iso_settings.filter(|_| cube_aligned),
                cube_aligned && iso_mesh.truncated,
                draw_stats.bonds_truncated,
                has_fixed_atoms,
                show_fixed,
                dim_fixed,
            );
            let (primary, secondary, highlight) = match (&export_notice, &cube_mismatch_notice) {
                (Some((notice, _)), _) => (notice.as_str(), "", true),
                (None, Some(notice)) if selected.is_empty() => {
                    (notice.as_str(), secondary.as_str(), true)
                }
                (None, Some(notice)) => (primary.as_str(), notice.as_str(), highlight),
                (None, None) => (primary.as_str(), secondary.as_str(), highlight),
            };
            canvas.draw_status_bar(
                primary,
                secondary,
                theme,
                highlight,
                !selected.is_empty(),
                clear_hovered,
                clear_pressed,
            );
            toolbar.draw(
                &mut canvas,
                DisplayMenuState {
                    show_cell,
                    show_fixed,
                    mark_fixed: dim_fixed,
                    mode: display_mode,
                    theme,
                    arrows_on: show_arrows,
                    spins_on: show_spins,
                    playing,
                    amplitude,
                    mode_idx,
                    modes: &scene.modes,
                    iso: iso_settings,
                    cube_range: scene.cube.as_ref().map(|c| (c.min_val, c.max_val)),
                },
            );
            redraw = false;
            present = true;
        }

        if present || opts.smoke_test {
            window.update_with_buffer(&canvas.pixels, canvas.width(), canvas.height())?;
            present = false;
            last_present = now;
            frames += 1;
            if opts.smoke_test && frames == 3 {
                break;
            }
        } else {
            window.update();
        }
    }

    if opts.smoke_test && frames != 3 {
        return Err("window closed before three frames were submitted".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elements::{ELEMENTS, FALLBACK_STYLE, lookup, style_or_fallback};
    use crate::render::clip_line_to_viewport;
    use crate::scene::parse_index_spec;
    use std::collections::HashSet;

    #[test]
    fn interactive_export_reports_truncation_and_omission_independently() {
        let path = Path::new("exports/figure.png");
        let reason = "CUBE hidden on frame 2/3: atoms do not align with attached grid";
        for iso_capped in [false, true] {
            for atoms_truncated in [false, true] {
                for bonds_truncated in [false, true] {
                    for omitted in [None, Some(reason)] {
                        let (stdout, warnings, status) = format_interactive_export_messages(
                            path, iso_capped, atoms_truncated, bonds_truncated, omitted,
                        );
                        let truncated = iso_capped || atoms_truncated || bonds_truncated;
                        let suffix = match (truncated, omitted.is_some()) {
                            (false, false) => "",
                            (true, false) => " (truncated)",
                            (false, true) => " (isosurface omitted: frame mismatch)",
                            (true, true) => " (truncated, isosurface omitted: frame mismatch)",
                        };
                        assert_eq!(stdout, format!("Wrote exports/figure.png{suffix}"));
                        assert_eq!(status, format!("Wrote figure.png{suffix}"));
                        let expected: Vec<_> = [
                            iso_capped.then(|| format!("Warning: PNG export includes an isosurface truncated at the {MAX_ISO_TRIANGLES}-triangle limit")),
                            atoms_truncated.then(|| format!("Warning: PNG export includes an atom display truncated at the {MAX_DISPLAY_ATOMS}-atom limit")),
                            bonds_truncated.then(|| "Warning: PNG export has a capped bond display; bond display may be incomplete".to_string()),
                            omitted.map(|reason| format!("Warning: PNG export omitted isosurface ({reason})")),
                        ].into_iter().flatten().collect();
                        assert_eq!(warnings, expected);
                    }
                }
            }
        }
    }

    #[test]
    fn rendered_periodic_bond_truncation_tracks_vibration_phase_and_display_mode() {
        let json = r#"{
            "schema": "cp2kkit-viewer-scene-v1",
            "title": "sheared vib",
            "atoms": [
                {"symbol": "H", "position": [0.25, 1.0, 1.0]},
                {"symbol": "H", "position": [-0.45, 1.0, 1.0]}
            ],
            "cell": [[2.5, 0.0, 0.0], [2500.0, 2.5, 0.0], [0.0, 0.0, 6.0]],
            "pbc": [true, true, true],
            "modes": [{
                "mode_id": 1,
                "frequency_cm_1": 500.0,
                "displacements": [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
            }]
        }"#;
        let mut scene = Scene::from_json_str("sheared.json", json).unwrap();
        let cube = b"Sheared vib\nAngstrom units\n2 0 0 0\n\
            -2 1.25 0 0\n-2 1250 1.25 0\n-2 0 0 3\n1 1 0.25 1 1\n1 1 2.05 1 1\n0 0 0 0 0 0 0 0\n";
        scene.cube = crate::cube::parse_cube_bytes("sheared.cube", cube, None).unwrap().cube;
        scene.sync_cube_for_frame(0).unwrap();

        let opts = parse_args(std::iter::empty::<OsString>()).unwrap();
        let disp = scene.build_display_with_bonds(
            0, None, active_bond_cfg(&opts, DisplayMode::BallAndStick), true, true,
        );
        assert!(disp.periodic_cube_wrapped && !disp.bonds_truncated);
        assert_eq!(disp.bonds.len(), 1);

        let mut canvas = Canvas::with_size(256, 192);
        let view = View::fit_frame(&disp, canvas.width(), viewport_height(canvas.height()), false);
        let draw = |c: &mut Canvas, mode, phase_offset, frame: &DisplayFrame| {
            c.draw(
                frame,
                &view,
                &RenderOptions {
                    transparent: true,
                    render_scale: 1.0,
                    show_axes: false,
                    show_colorbar: false,
                    mode,
                    theme: Theme::Light,
                    top_inset: 0,
                    bottom_inset: 0,
                    show_cell: false,
                    dim_fixed: true,
                    show_spins: false,
                    active_mode: scene.modes.first(),
                    phase_offset,
                    amplitude: 1.0,
                    show_arrows: false,
                    iso_mesh: None,
                    iso_style: IsoStyle::Smooth,
                    iso_opacity: DEFAULT_ISO_OPACITY,
                    iso_flip_sign: false,
                    iso_colormap: ColorMap::Rainbow,
                    colorbar_label: None,
                    selected: &[],
                },
            )
        };

        let s_phase0 = draw(&mut canvas, DisplayMode::BallAndStick, 0.0, &disp);
        assert!(!s_phase0.bonds_truncated);
        let (_, sec0, _) = format_status_bar(
            &disp, &[], scene.modes.first(), 1.0, None, false, s_phase0.bonds_truncated, false, true, true,
        );
        assert!(!sec0.contains("Bonds capped"), "{sec0}");

        let s_phase90 = draw(&mut canvas, DisplayMode::BallAndStick, 1.0, &disp);
        assert!(s_phase90.bonds_truncated);
        let (_, sec90, _) = format_status_bar(
            &disp, &[], scene.modes.first(), 1.0, None, false, s_phase90.bonds_truncated, false, true, true,
        );
        assert!(sec90.contains("Bonds capped"), "{sec90}");

        for mode in [DisplayMode::AtomsOnly, DisplayMode::SpaceFilling] {
            let stats = draw(&mut canvas, mode, 1.0, &disp);
            assert!(!stats.bonds_truncated);
        }

        let mut search_capped = disp.clone();
        search_capped.bonds_truncated = true;
        assert!(draw(&mut canvas, DisplayMode::BallAndStick, 0.0, &search_capped).bonds_truncated);
        assert!(!draw(&mut canvas, DisplayMode::AtomsOnly, 0.0, &search_capped).bonds_truncated);
    }

    #[test]
    fn rebuild_perceives_bonds_only_in_ball_and_stick_mode() {
        let opts = parse_args(["--bond-pair", "H-H=0.4:2"].into_iter().map(OsString::from)).unwrap();
        let mut scene = Scene::from_xyz_str("pair.xyz", "2\nHydrogen pair\nH 0 0 0\nH 1.5 0 0\n").unwrap();
        let cfg = &opts.bond_cfg;
        for (mode, expected_cfg, expected_bonds) in [
            (DisplayMode::BallAndStick, Some(cfg), 1),
            (DisplayMode::AtomsOnly, None, 0),
            (DisplayMode::SpaceFilling, None, 0),
        ] {
            let active_cfg = active_bond_cfg(&opts, mode);
            assert_eq!(active_cfg, expected_cfg);
            let (display, _, _, _) = rebuild_for_frame(&mut scene, 0, None, active_cfg, true, None, true);
            assert_eq!(display.atoms.len(), 2);
            assert_eq!(display.bonds.len(), expected_bonds);
            assert!(!display.bonds_truncated);
        }
    }

    #[test]
    fn rebuild_wraps_periodic_atoms_only_for_visible_aligned_iso() {
        let header = "1\nLattice=\"2 0 0 0 2 0 0 0 2\" pbc=\"T T T\"\n";
        let xyz = format!("{header}H 10.25 0.5 0.75\n{header}H 11.0 0.5 0.75\n");
        let mut scene = Scene::from_xyz_str("trajectory.extxyz", &xyz).unwrap();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp2kkit-diff-angstrom.cube");
        scene.attach_cube_for_frame(&path, None, 0).unwrap();
        let mut settings = scene.cube.as_ref().unwrap().default_iso_settings();
        let cfg = BondConfig::default();

        settings.visible = false;
        assert!(!cube_iso_visible(None, true));
        assert!(!cube_iso_visible(Some(settings), true));
        let (raw, mesh, aligned, notice) = rebuild_for_frame(&mut scene, 0, None, Some(&cfg), true, Some(settings), false);
        assert!(aligned && notice.is_none() && mesh.is_none());
        assert_eq!(raw.atoms[0].position, [10.25, 0.5, 0.75]);

        settings.visible = true;
        assert!(cube_iso_visible(Some(settings), true));
        assert!(!cube_iso_visible(Some(settings), false));
        let (wrapped, mesh, aligned, notice) = rebuild_for_frame(&mut scene, 0, None, Some(&cfg), true, Some(settings), false);
        assert!(aligned && notice.is_none() && mesh.is_some());
        assert_eq!(wrapped.atoms[0].position, [0.25, 0.5, 0.75]);

        let (mismatch, mesh, aligned, notice) = rebuild_for_frame(&mut scene, 1, None, Some(&cfg), true, Some(settings), true);
        assert!(!aligned && mesh.is_none());
        assert!(notice.unwrap().contains("frame 2/2"));
        assert_eq!(mismatch.atoms[0].position, [11.0, 0.5, 0.75]);
    }

    #[test]
    fn trajectory_refits_only_when_periodic_cube_wrapping_moves_atoms() {
        let opts = parse_args(["--no-cell", "--no-iso"].into_iter().map(OsString::from)).unwrap();
        let header = "1\nLattice=\"2 0 0 0 2 0 0 0 2\" pbc=\"T T T\"\n";
        let xyz = format!("{header}H 100.25 0.5 0.75\n{header}H 100.50 0.5 0.75\n");
        let mut scene = Scene::from_xyz_str("trajectory.extxyz", &xyz).unwrap();
        let rebuild = |scene: &mut Scene, idx, settings, was_aligned| {
            rebuild_for_frame(scene, idx, None, active_bond_cfg(&opts, opts.mode), opts.show_fixed, settings, was_aligned)
        };
        let (first, _, aligned, _) = rebuild(&mut scene, 0, None, false);
        let (second, _, _, _) = rebuild(&mut scene, 1, None, aligned);
        let mut canvas = Canvas::with_size(256, 192);
        let (width, height) = (canvas.width(), viewport_height(canvas.height()));
        let default_view = View::fit_frame(&first, width, height, false);
        let needs_refit = |prev: &DisplayFrame,
                           next: &DisplayFrame,
                           prev_iso: Option<&IsoMesh>,
                           next_iso: Option<&IsoMesh>,
                           view: &View| {
            frame_switch_needs_refit(
                prev,
                next,
                prev.bounds_with_iso(false, prev_iso),
                next.bounds_with_iso(false, next_iso),
                view,
                (width, height),
            )
        };
        assert!(!needs_refit(&first, &second, None, None, &default_view));

        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp2kkit-diff-angstrom.cube");
        scene.attach_cube_for_frame(&path, None, 0).unwrap();
        let mut settings = scene.cube.as_ref().unwrap().default_iso_settings();
        settings.visible = opts.show_iso.unwrap();
        let (first, _, aligned, _) = rebuild(&mut scene, 0, Some(settings), false);
        let (second, _, _, _) = rebuild(&mut scene, 1, Some(settings), aligned);
        assert!(!needs_refit(&first, &second, None, None, &default_view));

        settings.visible = true;
        let (mut display, mesh, mut aligned, _) = rebuild(&mut scene, 0, Some(settings), false);
        let mut mesh = mesh.unwrap();
        assert!(aligned && display.periodic_cube_wrapped);
        assert_eq!(display.atoms[0].shift, [-50, 0, 0]);
        let mut view = View::fit_frame_with_iso(&display, Some(&mesh), width, height, opts.show_cell);
        view.rotate(35.0, -20.0);
        let rot = view.rot;
        for idx in [1, 0] {
            let prev_iso = visible_iso_mesh(Some(settings), &mesh, aligned);
            let prev_bounds = display.bounds_with_iso(opts.show_cell, prev_iso);
            let (next, next_mesh, next_aligned, notice) = rebuild(&mut scene, idx, Some(settings), aligned);
            assert_eq!(notice.is_some(), idx == 1);
            if let Some(next_mesh) = next_mesh {
                mesh = next_mesh;
            }
            aligned = next_aligned;
            let iso = visible_iso_mesh(Some(settings), &mesh, aligned);
            let next_bounds = next.bounds_with_iso(opts.show_cell, iso);
            assert!(frame_switch_needs_refit(&display, &next, prev_bounds, next_bounds, &view, (width, height)));
            display = next;
            let ropts = RenderOptions {
                transparent: true,
                render_scale: 1.0,
                show_axes: false,
                show_colorbar: false,
                mode: opts.mode,
                theme: opts.theme,
                top_inset: TOOLBAR_HEIGHT,
                bottom_inset: STATUS_BAR_HEIGHT,
                show_cell: opts.show_cell,
                dim_fixed: true,
                show_spins: false,
                active_mode: None,
                phase_offset: 0.0,
                amplitude: 1.0,
                show_arrows: false,
                iso_mesh: iso,
                iso_style: settings.style,
                iso_opacity: settings.opacity,
                iso_flip_sign: settings.flip_color_sign,
                iso_colormap: settings.colormap,
                colorbar_label: None,
                selected: &[],
            };
            canvas.draw(&display, &view, &ropts);
            assert!(!canvas.to_rgba_bytes(1).as_chunks::<4>().0.iter().any(|p| p[3] == 255));
            view.refit_preserving_orientation_with_iso(&display, iso, width, height, opts.show_cell);
            assert_eq!(view.rot, rot);
            canvas.draw(&display, &view, &ropts);
            assert!(canvas.to_rgba_bytes(1).as_chunks::<4>().0.iter().any(|p| p[3] == 255));
        }

        scene.frames[0].atoms[0].position[0] = 100.75;
        let (first, _, aligned, _) = rebuild(&mut scene, 0, Some(settings), aligned);
        let (second, _, second_aligned, _) = rebuild(&mut scene, 1, Some(settings), aligned);
        assert!(!aligned && !second_aligned);
        let first_view = View::fit_frame(&first, width, height, false);
        assert!(!needs_refit(&first, &second, None, None, &first_view));

        scene.frames[0].atoms[0].position[0] = 0.25;
        scene.frames[1].atoms[0].position[0] = 0.50;
        let (first, _, aligned, _) = rebuild(&mut scene, 0, Some(settings), false);
        let (second, _, _, _) = rebuild(&mut scene, 1, Some(settings), aligned);
        assert!(first.periodic_cube_wrapped && !second.periodic_cube_wrapped);
        let in_cell_view = View::fit_frame_with_iso(&first, Some(&mesh), width, height, false);
        assert!(!needs_refit(&first, &second, Some(&mesh), None, &in_cell_view));

        // Aligned frames on opposite sides of x=0 both wrap into opposite sides of a 4 A cell.
        let o_xyz = concat!(
            "1\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T T\"\nO -0.004 2.0 2.0\n",
            "1\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T T\"\nO 0.004 2.0 2.0\n",
            "1\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T T\"\nO 0.002 2.0 2.0\n",
        );
        let mut o_scene = Scene::from_xyz_str("cross.extxyz", o_xyz).unwrap();
        let o_cube = b"O origin\nAngstrom units\n1 0 0 0\n\
            -2 2 0 0\n-2 0 2 0\n-2 0 0 2\n8 8 0 2 2\n0 0 0 0 0 0 0 0\n";
        o_scene.cube = crate::cube::parse_cube_bytes("o.cube", o_cube, None).unwrap().cube;
        o_scene.sync_cube_for_frame(0).unwrap();
        let mut o_settings = o_scene.cube.as_ref().unwrap().default_iso_settings();
        o_settings.value = 0.5;
        let (mut o_disp, o_mesh, mut o_aligned, _) =
            rebuild(&mut o_scene, 0, Some(o_settings), false);
        let mut o_mesh = o_mesh.unwrap();
        assert!(o_aligned && o_disp.periodic_cube_wrapped);
        let mut o_view = View::fit_frame_with_iso(&o_disp, Some(&o_mesh), width, height, false);
        o_view.rotate(35.0, -20.0);
        let o_rot = o_view.rot;
        for idx in [1, 0] {
            let prev_bounds = o_disp.bounds_with_iso(false, Some(&o_mesh));
            let (next, next_mesh, next_aligned, notice) =
                rebuild(&mut o_scene, idx, Some(o_settings), o_aligned);
            assert!(notice.is_none() && next_aligned && next.periodic_cube_wrapped);
            if let Some(m) = next_mesh {
                o_mesh = m;
            }
            o_aligned = next_aligned;
            let next_bounds = next.bounds_with_iso(false, Some(&o_mesh));
            assert!(frame_switch_needs_refit(&o_disp, &next, prev_bounds, next_bounds, &o_view, (width, height)));
            o_disp = next;
            let ropts = RenderOptions {
                transparent: true,
                render_scale: 1.0,
                show_axes: false,
                show_colorbar: false,
                mode: opts.mode,
                theme: opts.theme,
                top_inset: TOOLBAR_HEIGHT,
                bottom_inset: STATUS_BAR_HEIGHT,
                show_cell: false,
                dim_fixed: true,
                show_spins: false,
                active_mode: None,
                phase_offset: 0.0,
                amplitude: 1.0,
                show_arrows: false,
                iso_mesh: Some(&o_mesh),
                iso_style: o_settings.style,
                iso_opacity: o_settings.opacity,
                iso_flip_sign: o_settings.flip_color_sign,
                iso_colormap: o_settings.colormap,
                colorbar_label: None,
                selected: &[],
            };
            canvas.draw(&o_disp, &o_view, &ropts);
            assert!(!canvas.to_rgba_bytes(1).as_chunks::<4>().0.iter().any(|p| p[3] == 255));
            o_view.refit_preserving_orientation_with_iso(&o_disp, Some(&o_mesh), width, height, false);
            assert_eq!(o_view.rot, o_rot);
            canvas.draw(&o_disp, &o_view, &ropts);
            assert!(canvas.to_rgba_bytes(1).as_chunks::<4>().0.iter().any(|p| p[3] == 255));
        }
        let (same_side_a, _, a_aligned, _) = rebuild(&mut o_scene, 1, Some(o_settings), o_aligned);
        let (same_side_b, _, _, _) = rebuild(&mut o_scene, 2, Some(o_settings), a_aligned);
        assert!(!needs_refit(&same_side_a, &same_side_b, Some(&o_mesh), Some(&o_mesh), &o_view));

        // Pre-wrapped trajectory where both frames already lie inside [0, 4) (shift == [0; 3]).
        let pre_xyz = concat!(
            "1\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T T\"\nO 3.996 2.0 2.0\n",
            "1\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T T\"\nO 0.004 2.0 2.0\n",
        );
        let mut pre_scene = Scene::from_xyz_str("prewrapped.extxyz", pre_xyz).unwrap();
        pre_scene.cube = o_scene.cube.clone();
        pre_scene.sync_cube_for_frame(0).unwrap();
        let (mut pre_disp, pre_mesh, mut pre_aligned, _) =
            rebuild(&mut pre_scene, 0, Some(o_settings), false);
        let mut pre_mesh = pre_mesh.unwrap();
        assert_eq!(pre_disp.atoms[0].shift, [0; 3]);
        let mut pre_view = View::fit_frame_with_iso(&pre_disp, Some(&pre_mesh), width, height, false);
        pre_view.rotate(35.0, -20.0);
        let pre_rot = pre_view.rot;
        for idx in [1, 0] {
            let prev_bounds = pre_disp.bounds_with_iso(false, Some(&pre_mesh));
            let (next, next_mesh, next_aligned, notice) =
                rebuild(&mut pre_scene, idx, Some(o_settings), pre_aligned);
            assert!(notice.is_none() && next_aligned && next.atoms[0].shift == [0; 3]);
            if let Some(m) = next_mesh {
                pre_mesh = m;
            }
            pre_aligned = next_aligned;
            let next_bounds = next.bounds_with_iso(false, Some(&pre_mesh));
            assert!(frame_switch_needs_refit(&pre_disp, &next, prev_bounds, next_bounds, &pre_view, (width, height)));
            pre_disp = next;
            let ropts = RenderOptions {
                transparent: true,
                render_scale: 1.0,
                show_axes: false,
                show_colorbar: false,
                mode: opts.mode,
                theme: opts.theme,
                top_inset: TOOLBAR_HEIGHT,
                bottom_inset: STATUS_BAR_HEIGHT,
                show_cell: false,
                dim_fixed: true,
                show_spins: false,
                active_mode: None,
                phase_offset: 0.0,
                amplitude: 1.0,
                show_arrows: false,
                iso_mesh: Some(&pre_mesh),
                iso_style: o_settings.style,
                iso_opacity: o_settings.opacity,
                iso_flip_sign: o_settings.flip_color_sign,
                iso_colormap: o_settings.colormap,
                colorbar_label: None,
                selected: &[],
            };
            canvas.draw(&pre_disp, &pre_view, &ropts);
            assert!(!canvas.to_rgba_bytes(1).as_chunks::<4>().0.iter().any(|p| p[3] == 255));
            pre_view.refit_preserving_orientation_with_iso(&pre_disp, Some(&pre_mesh), width, height, false);
            assert_eq!(pre_view.rot, pre_rot);
            canvas.draw(&pre_disp, &pre_view, &ropts);
            assert!(canvas.to_rgba_bytes(1).as_chunks::<4>().0.iter().any(|p| p[3] == 255));
        }

        // Without CUBE, a single pre-wrapped atom crossing the boundary refits, whereas a
        // multi-atom slab where bulk atoms keep the scene centered does not reset the camera.
        pre_scene.cube = None;
        let (no_cube_a, _, _, _) = rebuild(&mut pre_scene, 0, None, false);
        let (no_cube_b, _, _, _) = rebuild(&mut pre_scene, 1, None, false);
        let no_cube_view = View::fit_frame(&no_cube_a, width, height, false);
        assert!(needs_refit(&no_cube_a, &no_cube_b, None, None, &no_cube_view));

        let slab_xyz = concat!(
            "4\nLattice=\"10 0 0 0 10 0 0 0 10\" pbc=\"T T T\"\n\
             O 0.5 0.5 0.5\nO 9.5 9.5 9.5\nO 5.0 5.0 5.0\nH 0.1 5.0 5.0\n",
            "4\nLattice=\"10 0 0 0 10 0 0 0 10\" pbc=\"T T T\"\n\
             O 0.5 0.5 0.5\nO 9.5 9.5 9.5\nO 5.0 5.0 5.0\nH 9.9 5.0 5.0\n",
        );
        let mut slab = Scene::from_xyz_str("slab.extxyz", slab_xyz).unwrap();
        let (slab_a, _, _, _) = rebuild(&mut slab, 0, None, false);
        let (slab_b, _, _, _) = rebuild(&mut slab, 1, None, false);
        let slab_view = View::fit_frame(&slab_a, width, height, false);
        assert!(has_periodic_wrap_jump(&slab_a, &slab_b));
        assert!(!needs_refit(&slab_a, &slab_b, None, None, &slab_view));

        // Partial PBC T T F sheared cell: jumping across a sheared periodic face refits in both directions.
        let sheared_2d_xyz = concat!(
            "1\nLattice=\"4 0 0 60 4 0 0 0 12\" pbc=\"T T F\"\nO 31.0 2.0 2.0\n",
            "1\nLattice=\"4 0 0 60 4 0 0 0 12\" pbc=\"T T F\"\nO 34.92 2.2 2.0\n",
        );
        let mut sheared_2d = Scene::from_xyz_str("sheared2d.extxyz", sheared_2d_xyz).unwrap();
        let (mut disp_2d, _, _, _) = rebuild(&mut sheared_2d, 0, None, false);
        let mut view_2d = View::fit_frame(&disp_2d, width, height, false);
        view_2d.rotate(35.0, -20.0);
        let rot_2d = view_2d.rot;
        for idx in [1, 0] {
            let prev_bounds = disp_2d.bounds_with_iso(false, None);
            let (next, _, _, _) = rebuild(&mut sheared_2d, idx, None, false);
            let next_bounds = next.bounds_with_iso(false, None);
            assert!(frame_switch_needs_refit(&disp_2d, &next, prev_bounds, next_bounds, &view_2d, (width, height)));
            disp_2d = next;
            let ropts = RenderOptions {
                transparent: true,
                render_scale: 1.0,
                show_axes: false,
                show_colorbar: false,
                mode: opts.mode,
                theme: opts.theme,
                top_inset: TOOLBAR_HEIGHT,
                bottom_inset: STATUS_BAR_HEIGHT,
                show_cell: false,
                dim_fixed: true,
                show_spins: false,
                active_mode: None,
                phase_offset: 0.0,
                amplitude: 1.0,
                show_arrows: false,
                iso_mesh: None,
                iso_style: o_settings.style,
                iso_opacity: o_settings.opacity,
                iso_flip_sign: o_settings.flip_color_sign,
                iso_colormap: o_settings.colormap,
                colorbar_label: None,
                selected: &[],
            };
            canvas.draw(&disp_2d, &view_2d, &ropts);
            assert!(!canvas.to_rgba_bytes(1).as_chunks::<4>().0.iter().any(|p| p[3] == 255));
            view_2d.refit_preserving_orientation_with_iso(&disp_2d, None, width, height, false);
            assert_eq!(view_2d.rot, rot_2d);
            canvas.draw(&disp_2d, &view_2d, &ropts);
            assert!(canvas.to_rgba_bytes(1).as_chunks::<4>().0.iter().any(|p| p[3] == 255));
        }

        // Same-cell step with user --zoom 0.5 on 1280x860 viewport preserves user zoom when next frame stays in viewport.
        let zoom_opts = parse_args(["--no-cell", "--zoom", "0.5"].into_iter().map(OsString::from)).unwrap();
        let zoom_xyz = concat!(
            "1\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T T\"\nO 40.9 2.0 2.0\n",
            "1\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T T\"\nO 43.1 2.0 2.0\n",
        );
        let mut zoom_scene = Scene::from_xyz_str("zoom.extxyz", zoom_xyz).unwrap();
        let (za, _, _, _) = rebuild(&mut zoom_scene, 0, None, false);
        let (zb, _, _, _) = rebuild(&mut zoom_scene, 1, None, false);
        let mut big_canvas = Canvas::with_size(DEFAULT_WIDTH, DEFAULT_HEIGHT);
        let (big_w, big_h) = (big_canvas.width(), viewport_height(big_canvas.height()));
        let mut zview = View::fit_frame(&za, big_w, big_h, zoom_opts.show_cell);
        apply_cli_camera(&mut zview, &zoom_opts);
        let expected_scale = zview.scale;
        assert!(!frame_switch_needs_refit(
            &za,
            &zb,
            za.bounds_with_iso(false, None),
            zb.bounds_with_iso(false, None),
            &zview,
            (big_w, big_h),
        ));
        assert_eq!(zview.scale, expected_scale);
        let zropts = RenderOptions {
            transparent: true,
            render_scale: 1.0,
            show_axes: false,
            show_colorbar: false,
            mode: zoom_opts.mode,
            theme: zoom_opts.theme,
            top_inset: TOOLBAR_HEIGHT,
            bottom_inset: STATUS_BAR_HEIGHT,
            show_cell: false,
            dim_fixed: true,
            show_spins: false,
            active_mode: None,
            phase_offset: 0.0,
            amplitude: 1.0,
            show_arrows: false,
            iso_mesh: None,
            iso_style: o_settings.style,
            iso_opacity: o_settings.opacity,
            iso_flip_sign: o_settings.flip_color_sign,
            iso_colormap: o_settings.colormap,
            colorbar_label: None,
            selected: &[],
        };
        big_canvas.draw(&zb, &zview, &zropts);
        assert!(big_canvas.to_rgba_bytes(1).as_chunks::<4>().0.iter().any(|p| p[3] == 255));
    }

    #[test]
    fn showing_periodic_iso_refits_shifted_atom_images_without_changing_rotation() {
        let opts = parse_args(["--no-iso", "--no-cell"].into_iter().map(OsString::from)).unwrap();
        let header = "1\nLattice=\"2 0 0 0 2 0 0 0 2\" pbc=\"T T T\"\n";
        let xyz = format!("{header}H 100.25 0.5 0.75\n{header}H 0.25 0.5 0.75\n");
        let mut scene = Scene::from_xyz_str("trajectory.extxyz", &xyz).unwrap();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp2kkit-diff-angstrom.cube");
        scene.attach_cube_for_frame(&path, None, 0).unwrap();
        let cube = scene.cube.as_ref().unwrap();
        assert!(cube.periodic && !opts.show_cell);
        let mut settings = cube.default_iso_settings();
        settings.visible = opts.show_iso.unwrap();
        let display = |frame, settings| {
            scene.build_display_with_bonds(
                frame, None, active_bond_cfg(&opts, opts.mode), opts.show_fixed, cube_iso_visible(Some(settings), true),
            )
        };
        let raw = display(0, settings);
        let in_cell_raw = display(1, settings);
        let mut canvas = Canvas::with_size(256, 192);
        let (width, height) = (canvas.width(), canvas.height());
        let mut view = View::fit_frame(&raw, width, height, opts.show_cell);
        view.rotate(35.0, -20.0);
        let before_toggle = view;
        assert!(view.center[0] > 2.0);

        settings.visible = true;
        let wrapped = display(0, settings);
        assert!(display_images_changed(&raw, &wrapped));
        assert!(!display_images_changed(&in_cell_raw, &display(1, settings)));
        let mesh = cube.extract_isosurface(settings, None, None);
        let iso = visible_iso_mesh(Some(settings), &mesh, true);
        view.refit_preserving_orientation_with_iso(&wrapped, iso, width, height, opts.show_cell);
        assert_eq!(view.rot, before_toggle.rot);
        assert!(view.center.iter().all(|x| (0.0..=2.0).contains(x)), "{:?}", view.center);

        let ropts = RenderOptions {
            transparent: true,
            render_scale: 1.0,
            show_axes: false,
            show_colorbar: false,
            mode: opts.mode,
            theme: opts.theme,
            top_inset: 0,
            bottom_inset: 0,
            show_cell: opts.show_cell,
            dim_fixed: true,
            show_spins: false,
            active_mode: None,
            phase_offset: 0.0,
            amplitude: 1.0,
            show_arrows: false,
            iso_mesh: iso,
            iso_style: settings.style,
            iso_opacity: settings.opacity,
            iso_flip_sign: settings.flip_color_sign,
            iso_colormap: settings.colormap,
            colorbar_label: None,
            selected: &[],
        };
        canvas.draw(&wrapped, &before_toggle, &ropts);
        assert!(!canvas.to_rgba_bytes(1).as_chunks::<4>().0.iter().any(|pixel| pixel[3] == 255));
        canvas.draw(&wrapped, &view, &ropts);
        assert!(canvas.to_rgba_bytes(1).as_chunks::<4>().0.iter().any(|pixel| pixel[3] == 255));
    }

    #[test]
    fn parses_png_and_initial_scene_options() {
        let parse = |args: &[&str]| parse_args(args.iter().copied().map(OsString::from));
        let opts = parse(&[
            "--render-png", "figure.png", "--width", "1920", "--height", "1200",
            "--supersample", "2", "--transparent", "--view-axis", "Y", "--rot", "30,-45,15",
            "--zoom", "1.25", "--frame", "2", "--mode-index", "3", "--phase", "-90",
            "--iso-style", "WiReFrAmE", "--iso-opacity", "0.75", "--no-colorbar", "--no-axes",
            "--overwrite",
        ]).unwrap();
        assert_eq!(opts.render_png, Some(PathBuf::from("figure.png")));
        assert_eq!((opts.width, opts.height, opts.supersample), (Some(1920), Some(1200), 2));
        assert!(opts.transparent && opts.overwrite && !opts.show_colorbar && !opts.show_axes);
        assert_eq!((opts.view_axis, opts.rot_deg, opts.zoom), (Some(1), Some([30.0, -45.0, 15.0]), Some(1.25)));
        assert_eq!((opts.frame_one_based, opts.mode_one_based, opts.phase_deg), (Some(2), Some(3), Some(-90.0)));
        assert_eq!((opts.iso_style, opts.iso_opacity), (Some(IsoStyle::Wireframe), Some(0.75)));
        assert_eq!(parse(&["--rot=-30,0,2"]).unwrap().rot_deg, Some([-30.0, 0.0, 2.0]));
        assert_eq!(parse(&["--iso-style", "sOLId"]).unwrap().iso_style, Some(IsoStyle::Solid));
        assert_eq!(parse(&["--iso-style", "smooth"]).unwrap().iso_style, Some(IsoStyle::Smooth));
        let defaults = parse(&[]).unwrap();
        assert!(defaults.render_png.is_none() && !defaults.transparent && !defaults.overwrite);
        assert!(defaults.show_axes && defaults.show_colorbar);
        assert_eq!(defaults.supersample, 1);
    }

    #[test]
    fn rejects_invalid_png_and_initial_scene_options() {
        let invalid: &[&[&str]] = &[
            &["--render-png"], &["--render-png", ""], &["--render-png", "x.png", "--smoke-test"],
            &["--width", "0"], &["--height", "8193"], &["--width", "1.2"],
            &["--width", "8192", "--height", "8192"], &["--width", "8192", "--supersample", "4"],
            &["--supersample", "3"], &["--view-axis", "w"], &["--rot", "0,1"], &["--rot=0,1,2,3"],
            &["--rot=NaN,0,0"], &["--rot=0,inf,0"], &["--zoom", "-1"], &["--zoom", "0"],
            &["--zoom", "NaN"], &["--zoom", "inf"], &["--frame", "0"], &["--mode-index", "0"],
            &["--phase", "inf"], &["--phase", "NaN"], &["--iso-style", "glass"],
            &["--iso-opacity", "NaN"], &["--iso-opacity", "0.149"], &["--iso-opacity", "0.961"],
        ];
        for args in invalid {
            assert!(parse_args(args.iter().copied().map(OsString::from)).is_err(), "accepted {args:?}");
        }
    }

    #[test]
    fn display_menu_appends_both_png_exports_after_optional_rows() {
        for (modes, spins) in [(0, false), (2, true)] {
            let mut toolbar = Toolbar::new(false, None, modes, None, false, spins);
            let first_export = 6 + usize::from(modes > 0) + usize::from(spins);
            for (row, transparent) in [(first_export, false), (first_export + 1, true)] {
                assert_eq!(toolbar.click(50.0, 20.0).1, None);
                assert_eq!(toolbar.open_menu(), OpenMenu::Display);
                let y = (TOOLBAR_HEIGHT + 18 + row * 28) as f32;
                assert!(toolbar.contains_point(50.0, y));
                assert_eq!(toolbar.click(50.0, y).1, Some(ToolbarAction::ExportPng { transparent }));
                assert_eq!(toolbar.open_menu(), OpenMenu::None);
            }
        }
    }

    #[test]
    fn cordero_2008_radii_and_vesta_palette_are_consistent() {
        assert_eq!(ELEMENTS.len(), 118);
        let symbols: HashSet<&str> = ELEMENTS.iter().map(|e| e.symbol).collect();
        assert_eq!(symbols.len(), 118);

        // Z = 1..=96 have Cordero (2008) radii; Z = 97..=118 are explicitly None.
        for (idx, el) in ELEMENTS.iter().enumerate() {
            if idx < 96 {
                assert!(el.covalent_radius.is_some(), "{} should have radius", el.symbol);
            } else {
                assert!(el.covalent_radius.is_none(), "{} should be None", el.symbol);
            }
        }

        assert_eq!(lookup("H").unwrap().covalent_radius, Some(0.31));
        assert_eq!(lookup("C").unwrap().covalent_radius, Some(0.76));
        assert_eq!(lookup("O").unwrap().covalent_radius, Some(0.66));
        assert_eq!(lookup("Mn").unwrap().covalent_radius, Some(1.50));
        assert_eq!(lookup("Fe").unwrap().covalent_radius, Some(1.42));
        assert_eq!(lookup("Co").unwrap().covalent_radius, Some(1.38));
        assert_eq!(lookup("Ga").unwrap().covalent_radius, Some(1.22));
        assert_eq!(lookup("Cm").unwrap().covalent_radius, Some(1.69));
        assert_eq!(lookup("Bk").unwrap().covalent_radius, None);
        assert!(lookup("Xx").is_none());
        assert_eq!(style_or_fallback("Xx"), FALLBACK_STYLE);
    }

    #[test]
    fn boundary_slicing_replicates_periodic_images_and_slices_vacuum_slab() {
        // Orthorhombic slab cell: a=4, b=4, c=20; atom 1 near z=0.1, atom 2 at z=0.25, atom 3 at z=0.7.
        let extxyz = concat!(
            "3\n",
            "Lattice=\"4.0 0.0 0.0 0.0 4.0 0.0 0.0 0.0 20.0\" pbc=\"T T T\"\n",
            "Ga 0.0 0.0 2.0\n",
            "O  1.8 0.0 2.0\n",
            "O  2.0 2.0 14.0\n",
        );
        let scene = Scene::from_xyz_str("slab.extxyz", extxyz).unwrap();
        let cfg = BondConfig::default();

        // Raw display keeps all 3 atoms.
        let raw = scene.frames[0].build_display(None, &cfg, true);
        assert_eq!(raw.atoms.len(), 3);

        // Slice z in [-0.1, 0.4] and pad x,y slightly: excludes z=0.7 atom and replicates x=0,y=0 corner!
        let bnd = Boundary::parse("-0.1:1.1,-0.1:1.1,-0.1:0.4").unwrap();
        let sliced = scene.frames[0].build_display(Some(bnd), &cfg, true);
        assert!(sliced.atoms.iter().all(|a| a.source_index != 3));
        // Atom 1 at (0,0,0.1) replicates across x and y (4 copies);
        // Atom 2 at (0.45,0,0.1) replicates across y=0 and y=1 (2 copies) -> 6 atoms total.
        assert_eq!(sliced.atoms.len(), 6);
        assert_eq!(
            sliced.atoms.iter().filter(|a| a.source_index == 1).count(),
            4
        );
        assert_eq!(
            sliced.atoms.iter().filter(|a| a.source_index == 2).count(),
            2
        );
        // Cross-boundary Ga-O bonds connect cleanly across the padded x boundary (d=1.8 and d=2.2 A).
        assert!(sliced.bonds.len() >= 4);

        // Bounds & camera refit with active boundary focus on the sliced slab rather than the 20 A vacuum box.
        let (raw_center, raw_radius) = raw.bounds(true);
        let (sliced_center, sliced_radius) = sliced.bounds(true);
        assert!((raw_center[2] - 10.0).abs() < 1e-3);
        assert!((sliced_center[2] - 2.0).abs() < 1e-3);
        assert!(sliced_radius < raw_radius * 0.6);

        let mut view = View::fit_frame(&raw, 1280, viewport_height(860), true);
        view.rotate(35.0, -20.0);
        let saved_rot = view.rot;
        let old_scale = view.scale;
        view.refit_preserving_orientation(&sliced, 1280, viewport_height(860), true);
        assert_eq!(view.rot, saved_rot);
        assert!((view.center[2] - 2.0).abs() < 1e-3);
        assert!(view.scale > old_scale * 1.5);
    }

    #[test]
    fn bond_pair_overrides_and_no_bond_rules_work() {
        let xyz = "3\nGa-O-Ga\nGa 0 0 0\nO 1.85 0 0\nGa 2.75 0 0\n";
        let scene = Scene::from_xyz_str("ga2o.xyz", xyz).unwrap();

        // Default Cordero(2008) 1.2x: Ga-O (2.256) bonded AND Ga-Ga (2.928) bonded at 2.75 A.
        let default_disp = scene.frames[0].build_display(None, &BondConfig::default(), true);
        assert_eq!(default_disp.bonds.len(), 3); // (0,1), (1,2), and (0,2) Ga-Ga

        // Suppressing Ga-Ga leaves only the two Ga-O bonds.
        let mut cfg = BondConfig::default();
        cfg.overrides.push(BondConfig::parse_no_bond("Ga-Ga").unwrap());
        let filtered = scene.frames[0].build_display(None, &cfg, true);
        assert_eq!(filtered.bonds.len(), 2);

        // Narrowing Ga-O max to 1.5 keeps only the short 0.90 A bond; max 0.8 removes all bonds.
        cfg.overrides
            .push(BondConfig::parse_pair_override("O-Ga=0.5:1.5").unwrap());
        let short_only = scene.frames[0].build_display(None, &cfg, true);
        assert_eq!(short_only.bonds.len(), 1);

        cfg.overrides
            .push(BondConfig::parse_pair_override("O-Ga=0.5:0.8").unwrap());
        let none = scene.frames[0].build_display(None, &cfg, true);
        assert_eq!(none.bonds.len(), 0);
    }

    #[test]
    fn fixed_index_spec_and_json_vibration_scene_loading_work() {
        let flags = parse_index_spec("1-3,5", 6).unwrap();
        assert_eq!(flags, vec![true, true, true, false, true, false]);
        assert!(parse_index_spec("0-2", 6).is_err());
        assert!(parse_index_spec("4-2", 6).is_err());
        assert!(parse_index_spec("7", 6).is_err());

        let json_doc = r#"{
            "schema": "cp2kkit-viewer-scene-v1",
            "title": "adsorbate-vib",
            "atoms": [
                {"symbol": "Ga", "position": [0.0, 0.0, 0.0], "fixed": true},
                {"symbol": "O",  "position": [0.0, 0.0, 1.9], "fixed": false},
                {"symbol": "H",  "position": [0.0, 0.96, 1.9], "fixed": false}
            ],
            "cell": [[6.0, 0.0, 0.0], [0.0, 6.0, 0.0], [0.0, 0.0, 14.0]],
            "pbc": [true, true, true],
            "modes": [
                {
                    "mode_id": 1,
                    "frequency_cm_1": -85.4,
                    "displacements": [
                        {"atom_index": 2, "vector": [0.0, 0.0, 0.25]},
                        {"atom_index": 3, "vector": [0.1, 0.2, 0.3]}
                    ]
                }
            ]
        }"#;
        let scene = Scene::from_json_str("fallback", json_doc).unwrap();
        assert_eq!(scene.title, "adsorbate-vib");
        assert!(scene.frames[0].atoms[0].fixed);
        assert!(!scene.frames[0].atoms[1].fixed);
        assert_eq!(scene.modes.len(), 1);
        assert_eq!(scene.modes[0].mode_id, 1);
        assert!((scene.modes[0].frequency_cm_1 - (-85.4)).abs() < 1e-4);
        assert_eq!(scene.modes[0].displacements[0], [0.0, 0.0, 0.0]);
        assert_eq!(scene.modes[0].displacements[1], [0.0, 0.0, 0.25]);

        // Showing vs hiding fixed atoms filters atoms and removes bonds to hidden substrate.
        let disp = scene.frames[0].build_display(None, &BondConfig::default(), true);
        assert_eq!(disp.atoms.len(), 3);
        let active_only = scene.frames[0].build_display(None, &BondConfig::default(), false);
        assert_eq!(active_only.atoms.len(), 2);
        assert!(active_only.atoms.iter().all(|a| !a.fixed));

        // Render with cell box on vs off produces distinct frames.
        let mut canvas = Canvas::with_size(800, 600);
        let view = View::fit_frame(&disp, 800, viewport_height(600), true);
        let ropts_cell = RenderOptions {
            transparent: false,
            render_scale: 1.0,
            show_axes: true,
            show_colorbar: true,
            mode: DisplayMode::BallAndStick,
            theme: Theme::Light,
            top_inset: TOOLBAR_HEIGHT,
            bottom_inset: STATUS_BAR_HEIGHT,
            show_cell: true,
            dim_fixed: true,
            show_spins: true,
            active_mode: scene.modes.first(),
            phase_offset: 0.5,
            amplitude: 1.0,
            show_arrows: true,
            iso_mesh: None,
            iso_style: IsoStyle::Smooth,
            iso_opacity: DEFAULT_ISO_OPACITY,
            iso_flip_sign: false,
            iso_colormap: ColorMap::Rainbow,
            colorbar_label: None,
            selected: &[0, 1, 2],
        };
        canvas.draw(&disp, &view, &ropts_cell);
        let with_cell = canvas.pixels.clone();
        let ropts_no_cell = RenderOptions {
            show_cell: false,
            ..ropts_cell
        };
        canvas.draw(&disp, &view, &ropts_no_cell);
        assert_ne!(canvas.pixels, with_cell);

        let (primary, secondary, highlight) = format_status_bar(
            &disp,
            &[0, 1, 2],
            scene.modes.first(),
            1.0,
            None,
            false,
            false,
            true,
            true,
            true,
        );
        assert!(primary.contains("90.00\u{00B0}"));
        assert!(primary.contains("Ga1\u{2013}O2\u{2013}H3"));
        assert!(secondary.contains("IMAG #1"));
        assert!(secondary.contains("Fixed marks on"));
        assert!(highlight);
        canvas.draw_status_bar(&primary, &secondary, Theme::Light, highlight, true, false, false);

        // Verify all 3 fixed-atom status states + omission when structure has no fixed atoms.
        assert_eq!(fixed_status_label(true, true, true), Some("Fixed marks on"));
        assert_eq!(fixed_status_label(true, true, false), Some("Fixed marks off"));
        assert_eq!(fixed_status_label(true, false, true), Some("Fixed atoms hidden"));
        assert_eq!(fixed_status_label(true, false, false), Some("Fixed atoms hidden"));
        assert_eq!(fixed_status_label(false, true, true), None);
        assert_eq!(fixed_status_label(false, false, false), None);

        // Verify hiding fixed atoms preserves mark_fixed choice and restores it when shown again.
        let mut show_fixed = true;
        let mut mark_fixed = false;
        let (_, sec_off, _) =
            format_status_bar(&disp, &[], None, 1.0, None, false, false, true, show_fixed, mark_fixed);
        assert_eq!(sec_off, "Fixed marks off");
        show_fixed = false; // hide fixed atoms
        let hidden_disp = scene.frames[0].build_display(None, &BondConfig::default(), show_fixed);
        assert_eq!(hidden_disp.atoms.len(), 2);
        let (_, sec_hidden, _) = format_status_bar(
            &hidden_disp,
            &[],
            None,
            1.0,
            None,
            false,
            false,
            true,
            show_fixed,
            mark_fixed,
        );
        assert_eq!(sec_hidden, "Fixed atoms hidden");
        show_fixed = true; // restore fixed atoms -> mark_fixed=false preserved
        let restored_disp = scene.frames[0].build_display(None, &BondConfig::default(), show_fixed);
        assert_eq!(restored_disp.atoms.len(), 3);
        let (_, sec_restored_off, _) = format_status_bar(
            &restored_disp,
            &[],
            None,
            1.0,
            None,
            false,
            false,
            true,
            show_fixed,
            mark_fixed,
        );
        assert_eq!(sec_restored_off, "Fixed marks off");
        mark_fixed = true; // turn marks back on, hide, then restore -> mark_fixed=true preserved
        show_fixed = false;
        let (_, sec_hidden_again, _) = format_status_bar(
            &hidden_disp,
            &[],
            None,
            1.0,
            None,
            false,
            false,
            true,
            show_fixed,
            mark_fixed,
        );
        assert_eq!(sec_hidden_again, "Fixed atoms hidden");
        show_fixed = true;
        let (_, sec_restored_on, _) = format_status_bar(
            &restored_disp,
            &[],
            None,
            1.0,
            None,
            false,
            false,
            true,
            show_fixed,
            mark_fixed,
        );
        assert_eq!(sec_restored_on, "Fixed marks on");

        // No fixed atoms in scene -> omit fixed status completely.
        let (_, sec_no_fixed, _) =
            format_status_bar(&disp, &[], None, 1.0, None, false, false, false, true, true);
        assert!(sec_no_fixed.is_empty());
    }

    #[test]
    fn picking_and_measurement_return_expected_atoms_distance_and_angle() {
        use crate::elements::display_radius;
        use crate::render::{
            angle_arc_world_points, dihedral_arc_world_geometry, has_glyph, place_angle_label,
            place_dihedral_label, place_distance_label, text_width,
        };

        // Confirm font renders Å, °, ×, en-dash, %, *, and Clear (C) glyphs.
        for ch in [
            '\u{00C5}', '\u{00B0}', '\u{00D7}', '\u{2013}', '%', '*', 'C', 'l', 'e', 'a', 'r', '(',
            ')',
        ] {
            assert!(has_glyph(ch), "missing glyph for {ch:?}");
        }

        // H182-O181-H183 water geometry with d(O-H) = 0.977 A and angle = 107.92 deg.
        let half_rad = (107.92_f32 * 0.5).to_radians();
        let d_oh = 0.977_f32;
        let hx = d_oh * half_rad.sin();
        let hy = d_oh * half_rad.cos();
        let xyz = format!(
            "3\nwater\nO 0.0 0.0 0.0\nH {hx:.6} {hy:.6} 0.0\nH {neg_hx:.6} {hy:.6} 0.0\n",
            neg_hx = -hx
        );
        let scene = Scene::from_xyz_str("water.xyz", &xyz).unwrap();
        let mut disp = scene.frames[0].build_display(None, &BondConfig::default(), true);
        // Simulate 1-based slab indices: O181, H182, H183.
        disp.atoms[0].source_index = 181;
        disp.atoms[1].source_index = 182;
        disp.atoms[2].source_index = 183;

        let w = 1280;
        let h = 860;
        let mut view = View::fit_frame(&disp, w, viewport_height(h), true);
        view.align_axis(2);
        let ropts = RenderOptions {
            transparent: false,
            render_scale: 1.0,
            show_axes: true,
            show_colorbar: true,
            mode: DisplayMode::BallAndStick,
            theme: Theme::Light,
            top_inset: TOOLBAR_HEIGHT,
            bottom_inset: STATUS_BAR_HEIGHT,
            show_cell: true,
            dim_fixed: true,
            show_spins: true,
            active_mode: None,
            phase_offset: 0.0,
            amplitude: 1.0,
            show_arrows: false,
            iso_mesh: None,
            iso_style: IsoStyle::Smooth,
            iso_opacity: DEFAULT_ISO_OPACITY,
            iso_flip_sign: false,
            iso_colormap: ColorMap::Rainbow,
            colorbar_label: None,
            selected: &[],
        };
        let p_o = view.project(disp.atoms[0].position, w, h, TOOLBAR_HEIGHT, STATUS_BAR_HEIGHT);
        assert_eq!(pick_atom(&disp, &view, w, h, &ropts, p_o[0], p_o[1]), Some(0));

        // 2-atom distance measurement status bar & unobstructed label
        let (p2, _, hi2) = format_status_bar(&disp, &[1, 0], None, 1.0, None, false, false, false, true, true);
        assert!(hi2);
        assert_eq!(p2, "H182\u{2013}O181  0.977 \u{00C5}");

        let p_h1 = view.project(disp.atoms[1].position, w, h, TOOLBAR_HEIGHT, STATUS_BAR_HEIGHT);
        let r_h = view.scale * display_radius(disp.atoms[1].covalent_radius, DisplayMode::BallAndStick);
        let r_o = view.scale * display_radius(disp.atoms[0].covalent_radius, DisplayMode::BallAndStick);
        let dist_place = place_distance_label(
            p_h1,
            p_o,
            r_h,
            r_o,
            "0.977 \u{00C5}",
            &[],
            w,
            h,
            TOOLBAR_HEIGHT,
            STATUS_BAR_HEIGHT,
        );
        assert!(!dist_place.rect.intersects_circle(p_h1[0], p_h1[1], r_h));
        assert!(!dist_place.rect.intersects_circle(p_o[0], p_o[1], r_o));

        // 3-atom angle measurement (H182-O181-H183) status bar format & non-overlap with fixed status + Clear (C)
        let (p3, s3, hi3) =
            format_status_bar(&disp, &[1, 0, 2], None, 1.0, None, false, false, true, false, true);
        assert!(hi3);
        assert_eq!(
            p3,
            "H182\u{2013}O181\u{2013}H183  107.92\u{00B0}  |  H182\u{2013}O181  0.977 \u{00C5}  |  O181\u{2013}H183  0.977 \u{00C5}"
        );
        assert_eq!(s3, "Fixed atoms hidden");
        let btn = clear_button_rect(w, h);
        let right_edge = btn.x - 12;
        let sw = text_width(&s3, 1);
        let sx = right_edge - sw;
        let avail_primary = right_edge - 12 - (sw + 16);
        let scale = if text_width(&p3, 2) <= avail_primary { 2 } else { 1 };
        assert!(
            12 + text_width(&p3, scale) + 16 < sx,
            "primary measurement text should not overlap fixed status"
        );
        assert!(sx + sw < btn.x, "fixed status should not overlap Clear (C)");

        // Verify across rotations and zooms that the single angle label follows the atoms,
        // never covers any of the 3 atoms, and remains strictly inside the 3D viewport.
        for &(rot_dx, rot_dy, zoom_step) in &[(0.0, 0.0, 0.0), (45.0, 25.0, 2.0), (-80.0, 60.0, -3.0)]
        {
            let mut v = view;
            v.rotate(rot_dx, rot_dy);
            v.zoom(zoom_step);
            let pa = v.project(disp.atoms[1].position, w, h, TOOLBAR_HEIGHT, STATUS_BAR_HEIGHT);
            let pb = v.project(disp.atoms[0].position, w, h, TOOLBAR_HEIGHT, STATUS_BAR_HEIGHT);
            let pc = v.project(disp.atoms[2].position, w, h, TOOLBAR_HEIGHT, STATUS_BAR_HEIGHT);
            let rb_world = display_radius(disp.atoms[0].covalent_radius, DisplayMode::BallAndStick);
            let ra = v.scale * display_radius(disp.atoms[1].covalent_radius, DisplayMode::BallAndStick);
            let rb = v.scale * rb_world;
            let rc = v.scale * display_radius(disp.atoms[2].covalent_radius, DisplayMode::BallAndStick);
            let (arc_pts, mid_w) = angle_arc_world_points(
                disp.atoms[1].position,
                disp.atoms[0].position,
                disp.atoms[2].position,
                rb_world,
            )
            .unwrap();
            assert!(arc_pts.len() >= 10);
            let mid_s = v.project(mid_w, w, h, TOOLBAR_HEIGHT, STATUS_BAR_HEIGHT);
            let placed = place_angle_label(
                pa,
                pb,
                pc,
                ra,
                rb,
                rc,
                Some(mid_s),
                "107.92\u{00B0}",
                &[],
                w,
                h,
                TOOLBAR_HEIGHT,
                STATUS_BAR_HEIGHT,
            );
            assert!(!placed.rect.intersects_circle(pa[0], pa[1], ra));
            assert!(!placed.rect.intersects_circle(pb[0], pb[1], rb));
            assert!(!placed.rect.intersects_circle(pc[0], pc[1], rc));
            assert!(placed.rect.x >= 4 && placed.rect.x + placed.rect.w <= w as i32 - 4);
            assert!(
                placed.rect.y >= TOOLBAR_HEIGHT as i32 + 4
                    && placed.rect.y + placed.rect.h <= h as i32 - STATUS_BAR_HEIGHT as i32 - 4
            );
        }

        // 4-atom dihedral measurement: cis (0°), gauche (+90° / -90°), trans (+180°), and collinear (None)
        assert!(
            (dihedral_deg([1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.5], [1.0, 0.0, 1.5])
                .unwrap()
                - 0.0)
                .abs()
                < 1e-4
        );
        assert!(
            (dihedral_deg([1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.5], [0.0, 1.0, 1.5])
                .unwrap()
                - 90.0)
                .abs()
                < 1e-4
        );
        assert!(
            (dihedral_deg([1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.5], [0.0, -1.0, 1.5])
                .unwrap()
                - (-90.0))
                .abs()
                < 1e-4
        );
        assert!(
            (dihedral_deg([1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.5], [-1.0, 0.0, 1.5])
                .unwrap()
                - 180.0)
                .abs()
                < 1e-4
        );
        assert!(dihedral_deg([0.0, 0.0, -1.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 2.0]).is_none());

        // 4-atom dihedral arc geometry, status bar, and unobstructed label placement
        let dih_xyz = "4\nh2o2\nH 1.0 0.0 0.0\nO 0.0 0.0 0.0\nO 0.0 0.0 1.5\nH 0.0 1.0 1.5\n";
        let dih_scene = Scene::from_xyz_str("h2o2.xyz", dih_xyz).unwrap();
        let dih_disp = dih_scene.frames[0].build_display(None, &BondConfig::default(), true);
        let (p4, _, hi4) =
            format_status_bar(&dih_disp, &[0, 1, 2, 3], None, 1.0, None, false, false, false, true, true);
        assert!(hi4);
        assert_eq!(
            p4,
            "H1\u{2013}O2\u{2013}O3\u{2013}H4  90.00\u{00B0}  |  O2\u{2013}O3  1.500 \u{00C5}"
        );

        let dv = View::fit_frame(&dih_disp, w, viewport_height(h), true);
        let (cw, _a0, _a1, dpts, mw) = dihedral_arc_world_geometry(
            dih_disp.atoms[0].position,
            dih_disp.atoms[1].position,
            dih_disp.atoms[2].position,
            dih_disp.atoms[3].position,
        )
        .unwrap();
        assert!(dpts.len() >= 16);
        let pts_s: [crate::scene::Point; 4] = std::array::from_fn(|k| {
            dv.project(dih_disp.atoms[k].position, w, h, TOOLBAR_HEIGHT, STATUS_BAR_HEIGHT)
        });
        let rads: [f32; 4] = std::array::from_fn(|k| {
            dv.scale * display_radius(dih_disp.atoms[k].covalent_radius, DisplayMode::BallAndStick)
        });
        let dplace = place_dihedral_label(
            pts_s,
            rads,
            dv.project(cw, w, h, TOOLBAR_HEIGHT, STATUS_BAR_HEIGHT),
            dv.project(mw, w, h, TOOLBAR_HEIGHT, STATUS_BAR_HEIGHT),
            "90.00\u{00B0}",
            &[],
            w,
            h,
            TOOLBAR_HEIGHT,
            STATUS_BAR_HEIGHT,
        );
        for k in 0..4 {
            assert!(!dplace.rect.intersects_circle(pts_s[k][0], pts_s[k][1], rads[k]));
        }
        assert!(dplace.rect.x >= 4 && dplace.rect.x + dplace.rect.w <= w as i32 - 4);
        assert!(
            dplace.rect.y >= TOOLBAR_HEIGHT as i32 + 4
                && dplace.rect.y + dplace.rect.h <= h as i32 - STATUS_BAR_HEIGHT as i32 - 4
        );

        // Verify Clear (C) button hit rect and shared clear_measurement logic.
        let btn = clear_button_rect(w, h);
        let (bx, by) = btn.center();
        assert!(btn.contains(bx, by));
        let mut selected = vec![0, 1, 2, 3];
        assert!(clear_measurement(&mut selected));
        assert!(selected.is_empty());
        assert!(!clear_measurement(&mut selected));
    }

    #[test]
    fn toolbar_controls_align_rotate_angle_and_collapsible_menus() {
        let mut tb = Toolbar::new(true, None, 12, None, false, false);
        assert_eq!(tb.angle_deg(), 15.0);
        assert_eq!(tb.angle_text(), "15");
        assert_eq!(tb.active_boundary(), None);
        assert_eq!(tb.open_menu(), OpenMenu::None);

        // X/Y/Z alignment buttons (base_x = 216 -> X: 250..284, Y: 290..324, Z: 330..364)
        assert_eq!(tb.click(265.0, 20.0).1, Some(ToolbarAction::AlignAxis(0)));
        assert_eq!(tb.click(305.0, 20.0).1, Some(ToolbarAction::AlignAxis(1)));
        assert_eq!(tb.click(345.0, 20.0).1, Some(ToolbarAction::AlignAxis(2)));

        // Edit angle to 90 (AngleInput: 750..818)
        assert_eq!(tb.click(770.0, 20.0).1, None);
        assert!(tb.is_editing());
        let (dirty, _) = tb.handle_keys(&[
            Key::Backspace,
            Key::Backspace,
            Key::Key9,
            Key::Key0,
            Key::Enter,
        ]);
        assert!(dirty);
        assert_eq!(tb.angle_deg(), 90.0);

        // Open Display dropdown menu (x=10..94) and toggle Cell box + Show fixed atoms
        assert_eq!(tb.click(50.0, 20.0).1, None);
        assert_eq!(tb.open_menu(), OpenMenu::Display);
        assert!(tb.contains_point(50.0, 65.0));
        assert_eq!(tb.click(50.0, 62.0).1, Some(ToolbarAction::ToggleCell));
        assert_eq!(tb.click(50.0, 90.0).1, Some(ToolbarAction::ToggleShowFixed));
        assert_eq!(tb.click(50.0, 118.0).1, Some(ToolbarAction::ToggleMarkFixed));

        // Open Boundary dropdown panel (x=100..194) and edit Z min=-0.1, Z max=0.4
        assert_eq!(tb.click(140.0, 20.0).1, None);
        assert_eq!(tb.open_menu(), OpenMenu::Boundary);
        // Z row is panel.y(44) + 42 + 2*32 = 150..176; min box x=136..224, max box x=252..340
        tb.click(160.0, 160.0);
        let (_, act_min) = tb.handle_keys(&[
            Key::Backspace,
            Key::Minus,
            Key::Key0,
            Key::Period,
            Key::Key1,
            Key::Enter,
        ]);
        assert!(matches!(act_min, Some(ToolbarAction::SetBoundary(Some(_)))));
        tb.click(280.0, 160.0);
        let (_, act_max) = tb.handle_keys(&[
            Key::Backspace,
            Key::Key0,
            Key::Period,
            Key::Key4,
            Key::Enter,
        ]);
        let Some(ToolbarAction::SetBoundary(Some(bnd))) = act_max else {
            panic!("expected SetBoundary(Some)");
        };
        assert!((bnd.min[2] - (-0.1)).abs() < 1e-4);
        assert!((bnd.max[2] - 0.4).abs() < 1e-4);

        // Open Modes dropdown panel (base_x+654 = 870..954)
        assert_eq!(tb.click(900.0, 20.0).1, None);
        assert_eq!(tb.open_menu(), OpenMenu::Modes);
        // Play (878..952, 52..78), Arrows (958..1032, 52..78), Focus (1038..1110, 52..78)
        assert_eq!(tb.click(900.0, 62.0).1, Some(ToolbarAction::TogglePlay));
        assert_eq!(tb.click(990.0, 62.0).1, Some(ToolbarAction::ToggleArrows));
        assert_eq!(tb.click(1060.0, 62.0).1, Some(ToolbarAction::FocusMoving));
        // Amp - / + (926..958, 1026..1058, y=84..108)
        assert_eq!(tb.click(940.0, 96.0).1, Some(ToolbarAction::ScaleAmplitude(0.85)));
        assert!(matches!(
            tb.click(1040.0, 96.0).1,
            Some(ToolbarAction::ScaleAmplitude(f)) if (f - (1.0 / 0.85)).abs() < 1e-5
        ));
        // Mode list row 2 (index 1: y = 44 + 75 + 24 = 143..165)
        assert_eq!(tb.click(940.0, 152.0).1, Some(ToolbarAction::SelectMode(1)));
        // Scroll modes down via wheel and ensure_mode_visible
        assert!(tb.scroll_modes(-2.0));
        assert_eq!(tb.mode_scroll(), 1);
        assert_eq!(tb.click(940.0, 152.0).1, Some(ToolbarAction::SelectMode(2)));
        tb.ensure_mode_visible(11);
        assert_eq!(tb.mode_scroll(), 3);

        // Mode step buttons (base_x+744 = 960..988, 994..1022)
        assert_eq!(tb.click(970.0, 20.0).1, Some(ToolbarAction::StepMode(-1)));
        assert_eq!(tb.click(1005.0, 20.0).1, Some(ToolbarAction::StepMode(1)));
        assert_eq!(tb.open_menu(), OpenMenu::Modes);
    }

    #[test]
    fn dynamic_resize_keeps_isotropic_aspect_ratio_and_right_handed_projection() {
        let scene = Scene::synthetic_demo();
        let disp = scene.frames[0].build_display(None, &BondConfig::default(), true);
        let mut canvas = Canvas::with_size(800, 600);
        assert!(canvas.resize(1600, 600));
        let mut view = View::fit_frame(&disp, 1600, viewport_height(600), true);
        view.align_axis(2);
        let o = view.project(view.center, 1600, 600, TOOLBAR_HEIGHT, STATUS_BAR_HEIGHT);
        let px = view.project(
            [view.center[0] + 1.0, view.center[1], view.center[2]],
            1600,
            600,
            TOOLBAR_HEIGHT,
            STATUS_BAR_HEIGHT,
        );
        let py = view.project(
            [view.center[0], view.center[1] + 1.0, view.center[2]],
            1600,
            600,
            TOOLBAR_HEIGHT,
            STATUS_BAR_HEIGHT,
        );
        let pz = view.project(
            [view.center[0], view.center[1], view.center[2] + 1.0],
            1600,
            600,
            TOOLBAR_HEIGHT,
            STATUS_BAR_HEIGHT,
        );
        assert!(((px[0] - o[0]).abs() - (py[1] - o[1]).abs()).abs() < 1e-4);

        let ex = [px[0] - o[0], -(px[1] - o[1]), px[2] - o[2]];
        let ey = [py[0] - o[0], -(py[1] - o[1]), py[2] - o[2]];
        let ez = [pz[0] - o[0], -(pz[1] - o[1]), pz[2] - o[2]];
        let det = ex[0] * (ey[1] * ez[2] - ey[2] * ez[1])
            - ex[1] * (ey[0] * ez[2] - ey[2] * ez[0])
            + ex[2] * (ey[0] * ez[1] - ey[1] * ez[0]);
        assert!(det > 0.0);
    }

    #[test]
    fn cli_parsing_and_viewport_clipping_handle_new_flags_and_bounds() {
        let parsed = parse_args(
            [
                "slab.extxyz",
                "--boundary",
                "-0.1:1.1,-0.1:1.1,-0.1:0.4",
                "--no-cell",
                "--bond-scale",
                "1.15",
                "--bond-pair",
                "Ga-O=1.5:2.35",
                "--no-bond",
                "Ga-Ga",
                "--fixed",
                "1-180",
                "--hide-fixed",
                "--arrows",
                "--dark",
            ]
            .into_iter()
            .map(OsString::from),
        )
        .unwrap();
        assert_eq!(parsed.input_path, Some(PathBuf::from("slab.extxyz")));
        assert!(parsed.boundary.is_some());
        assert!(!parsed.show_cell);
        assert!(!parsed.show_fixed);
        assert!((parsed.bond_cfg.tolerance - 1.15).abs() < 1e-5);
        assert_eq!(parsed.bond_cfg.overrides.len(), 2);
        assert_eq!(parsed.fixed_spec.as_deref(), Some("1-180"));
        assert_eq!(parsed.show_arrows, Some(true));
        assert_eq!(parsed.theme, Theme::Dark);

        // --boundary=VALUE and --cube-length-unit parsing and validation.
        let eq_boundary = parse_args(
            [
                "dens.cube",
                "--boundary=-0.1:1.1,-0.1:1.1,-0.1:0.4",
                "--cube-length-unit",
                "angstrom",
            ]
            .into_iter()
            .map(OsString::from),
        )
        .unwrap();
        assert_eq!(eq_boundary.boundary, parsed.boundary);
        assert_eq!(eq_boundary.cube_length_unit, Some(LengthUnit::Angstrom));

        let with_cube = parse_args(
            ["slab.inp", "--cube", "dens.cube", "--cube-length-unit", "bohr"]
                .into_iter()
                .map(OsString::from),
        )
        .unwrap();
        assert_eq!(with_cube.cube_length_unit, Some(LengthUnit::Bohr));
        assert!(
            parse_args(["--cube-length-unit", "bohr"].into_iter().map(OsString::from)).is_err()
        );
        assert!(
            parse_args(
                ["dens.cube", "--cube-length-unit", "pm"]
                    .into_iter()
                    .map(OsString::from)
            )
            .is_err()
        );

        assert!(clip_line_to_viewport([-100.0, -100.0, 0.0], [-10.0, -10.0, 0.0], 400, 300).is_none());
        assert!(clip_line_to_viewport([f32::NAN, 0.0, 0.0], [10.0, 10.0, 0.0], 400, 300).is_none());
    }

    #[test]
    fn cp2k_inp_and_restart_parsing_reads_cell_kinds_and_fixed_atoms() {
        let inp = r#"
# CP2K input with inline COORD, KIND mapping, and FIXED_ATOMS
&FORCE_EVAL
  &SUBSYS
    &CELL
      A [angstrom] 8.0 0.0 0.0
      B 1.0 7.0 0.0
      C 0.0 0.0 16.0
      PERIODIC XYZ
    &END CELL
    &COORD
      UNIT angstrom
      Ga_surf 0.0 0.0 1.0
      O_surf  1.8 0.0 1.0
      O_ads   1.8 0.0 3.2
      H       2.5 0.6 3.5
    &END COORD
    &KIND Ga_surf
      ELEMENT Ga
    &END KIND
    &KIND O_surf
      ELEMENT O
    &END KIND
    &KIND O_ads
      ELEMENT O
    &END KIND
  &END SUBSYS
&END FORCE_EVAL
&MOTION
  &CONSTRAINT
    &FIXED_ATOMS
      COMPONENTS_TO_FIX XYZ
      LIST 1..2
    &END FIXED_ATOMS
    &FIXED_ATOMS
      COMPONENTS_TO_FIX Z
      LIST 3
    &END FIXED_ATOMS
  &END CONSTRAINT
&END MOTION
"#;
        let scene = crate::cp2k::parse_cp2k_str("slab.inp", inp, None).unwrap();
        let frame = &scene.frames[0];
        assert_eq!(frame.atoms.len(), 4);
        assert_eq!(frame.atoms[0].symbol, "Ga");
        assert_eq!(frame.atoms[1].symbol, "O");
        assert_eq!(frame.atoms[2].symbol, "O");
        assert!(frame.atoms[0].fixed);
        assert_eq!(frame.atoms[0].fixed_components.as_deref(), Some("XYZ"));
        assert!(frame.atoms[1].fixed);
        assert!(frame.atoms[2].fixed);
        assert_eq!(frame.atoms[2].fixed_components.as_deref(), Some("Z"));
        assert!(!frame.atoms[3].fixed);
        assert!(frame.cell.is_some());
        assert_eq!(frame.pbc, Some([true, true, true]));

        // Single-atom status distinguishes partial-component fixed atom from full XYZ fixed atom.
        let disp = frame.build_display(None, &BondConfig::default(), true);
        let (p_full, s_full, _) =
            format_status_bar(&disp, &[0], None, 1.0, None, false, false, true, true, true);
        assert!(p_full.contains("[Fixed]"));
        assert_eq!(s_full, "Fixed marks on");
        let (p_part, _, _) =
            format_status_bar(&disp, &[2], None, 1.0, None, false, false, true, true, true);
        assert!(p_part.contains("[Fixed Z]"));

        // Reject unsupported preprocessor directives and out-of-range fixed indices.
        assert!(crate::cp2k::parse_cp2k_str("bad.inp", "@INCLUDE coords.inc\n", None).is_err());
        let bad_fixed = inp.replace("LIST 3", "LIST 9");
        assert!(crate::cp2k::parse_cp2k_str("bad.inp", &bad_fixed, None).is_err());
    }

    #[test]
    fn molden_vibrations_cell_merge_amplitude_scale_and_focus_moving_work() {
        let mol = r#" [Molden Format]
 [Atoms] AU
 Ga  1 31   0.000000   0.000000   0.000000
 Ga  2 31  10.000000   0.000000   0.000000
 O   3  8   0.000000   0.000000   3.779452
 H   4  1   0.000000   1.814137   3.779452
 [FREQ]
    -42.500000
   3650.250000
 [FR-COORD]
 Ga   0.000000   0.000000   0.000000
 Ga  10.000000   0.000000   0.000000
 O    0.000000   0.000000   3.779452
 H    0.000000   1.814137   3.779452
 [FR-NORM-COORD]
 vibration 1
   0.000000   0.000000   0.000000
   0.000000   0.000000   0.000000
   0.000000   0.000000   0.050000
   0.000000   0.100000   0.000000
 vibration 2
   0.000000   0.000000   0.000000
   0.000000   0.000000   0.000000
   0.000000   0.000000  -0.100000
   0.000000   0.950000   0.000000
"#;
        let mut scene = crate::molden::parse_molden_str("test.mol", mol).unwrap();
        assert_eq!(scene.frames[0].atoms.len(), 4);
        // Bohr -> Angstrom check (3.779452 bohr == 2.000 A)
        assert!((scene.frames[0].atoms[2].position[2] - 2.0).abs() < 1e-3);
        // Zero displacement must NOT guess fixed=true.
        assert!(scene.frames[0].atoms.iter().all(|a| !a.fixed));
        assert_eq!(scene.modes.len(), 2);
        assert!((scene.modes[0].frequency_cm_1 - (-42.5)).abs() < 1e-4);
        assert!((scene.modes[1].frequency_cm_1 - 3650.25).abs() < 1e-4);

        // Per-mode visual normalization brings both small (0.10) and large (0.95) max displacements to 0.35 A.
        assert!((scene.modes[0].max_displacement() * scene.modes[0].visual_unit_scale() - 0.35).abs() < 1e-5);
        assert!((scene.modes[1].max_displacement() * scene.modes[1].visual_unit_scale() - 0.35).abs() < 1e-5);

        // Focus moving bounds exclude the distant Ga at x = 10 bohr (~5.29 A) while including O/H + nearby Ga(0,0,0).
        let disp = scene.frames[0].build_display(None, &BondConfig::default(), true);
        let (_, full_r) = disp.bounds(false);
        let (mov_c, mov_r) = disp.moving_bounds(&scene.modes[0]).unwrap();
        assert!(mov_r < full_r);
        assert!(mov_c[0].abs() < 0.5);

        // Merge --cell from a companion CP2K .inp file (same 4 atoms + &CELL + &FIXED_ATOMS).
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let ref_inp = std::env::temp_dir().join(format!("cp2kkit_viewer_ref_{unique}.inp"));
        let bad_inp = std::env::temp_dir().join(format!("cp2kkit_viewer_bad_{unique}.inp"));
        std::fs::write(
            &ref_inp,
            "&FORCE_EVAL\n&SUBSYS\n&CELL\nA 10 0 0\nB 0 10 0\nC 0 0 20\nPERIODIC XYZ\n&END CELL\n\
             &COORD\nGa 0 0 0\nGa 5 0 0\nO 0 0 2\nH 0 1 2\n&END COORD\n&END SUBSYS\n&END FORCE_EVAL\n\
             &MOTION\n&CONSTRAINT\n&FIXED_ATOMS\nLIST 1..2\n&END FIXED_ATOMS\n&END CONSTRAINT\n&END MOTION\n",
        )
        .unwrap();
        std::fs::write(
            &bad_inp,
            "&FORCE_EVAL\n&SUBSYS\n&COORD\nGa 0 0 0\nO 5 0 0\nO 0 0 2\nH 0 1 2\n&END COORD\n&END SUBSYS\n&END FORCE_EVAL\n",
        )
        .unwrap();

        assert!(scene.attach_reference_cell(&bad_inp).is_err());
        scene.attach_reference_cell(&ref_inp).unwrap();
        let _ = std::fs::remove_file(&ref_inp);
        let _ = std::fs::remove_file(&bad_inp);

        assert!(scene.frames[0].cell.is_some());
        assert_eq!(scene.frames[0].pbc, Some([true, true, true]));
        assert!(scene.frames[0].atoms[0].fixed);
        assert!(scene.frames[0].atoms[1].fixed);
        assert!(!scene.frames[0].atoms[2].fixed);
        assert!(!scene.frames[0].atoms[3].fixed);

        // Reject Molden without header or mismatched vector lengths.
        assert!(crate::molden::parse_molden_str("nohdr.mol", "[FREQ]\n100.0\n").is_err());
        let bad_vec = mol.replace("vibration 2\n   0.000000   0.000000   0.000000\n", "vibration 2\n");
        assert!(crate::molden::parse_molden_str("badvec.mol", &bad_vec).is_err());

        // CLI --cell flag parses cleanly.
        let cli = parse_args(
            ["vib.mol", "--cell", "slab.inp"]
                .into_iter()
                .map(OsString::from),
        )
        .unwrap();
        assert_eq!(cli.input_path, Some(PathBuf::from("vib.mol")));
        assert_eq!(cli.cell_path, Some(PathBuf::from("slab.inp")));
    }

    #[test]
    fn extxyz_uses_declared_coordinate_columns_and_rejects_ambiguous_layouts() {
        let xyz = "1\nProperties=species:S:1:forces:R:3:pos:R:3\nH 10 20 30 1 2 3\n\
                   1\nProperties = \"pos:R:3:species:S:1\"\n4 5 6 H\n";
        let scene = Scene::from_xyz_str("reordered", xyz).unwrap();
        assert_eq!(scene.frames[0].atoms[0].position, [1.0, 2.0, 3.0]);
        assert_eq!(scene.frames[1].atoms[0].position, [4.0, 5.0, 6.0]);
        for props in ["species:S:1:force:R:3", "species:S:1:pos:R:2", "species:S:1:pos:R:3:pos:R:3"] {
            let xyz = format!("1\nProperties={props}\nH 1 2 3\n");
            assert!(Scene::from_xyz_str("bad extxyz", &xyz).is_err());
        }
        assert!(Scene::from_xyz_str("bad width", "1\nProperties=species:S:1:pos:R:3\nH 1 2 3 4\n").is_err());
    }

    #[test]
    fn cube_diff_units_open_mesh_and_color_grid_alignment() {
        // The Python integration test regenerates this fixture with the public cube-diff CLI.
        let text = include_str!("../tests/fixtures/cp2kkit-diff-angstrom.cube");
        let parse = |s: &str, unit| cube::parse_cube_bytes("geometry.cube", s.as_bytes(), unit);
        let scene = parse(text, None).unwrap();
        assert!(scene.frames[0].cell.is_none());
        assert!(scene.frames[0].pbc.is_none());
        assert_eq!(scene.frames[0].atoms[0].position, [0.25, 0.5, 0.75]);
        let primary = scene.cube.unwrap();
        assert_eq!(primary.step[0], [1.0, 0.0, 0.0]);
        assert!(!primary.periodic);
        assert!(parse(text, Some(LengthUnit::Bohr)).is_err());
        let generic = text.lines().skip(2).collect::<Vec<_>>().join("\n");
        let generic = format!("generic CUBE\nuntagged field\n{generic}");
        assert_eq!(parse(&generic, Some(LengthUnit::Angstrom)).unwrap().cube.unwrap().step, primary.step);
        assert!(parse(&generic.replacen("2 1 0 0", "-2 1 0 0", 1), None).is_err());

        let mut settings = primary.default_iso_settings();
        settings.value = 0.5;
        let mesh = primary.extract_isosurface(settings, None, None);
        assert!(!mesh.triangles.is_empty());
        assert!(mesh.triangles.iter().flat_map(|t| t.p).all(|p| p[0] == 0.5));
        let mut disjoint = primary.clone();
        disjoint.origin[0] = 10.0;
        assert!(!primary.same_sampling_grid(&disjoint));
        let mesh = primary.extract_isosurface(settings, None, Some(&disjoint));
        assert!(!mesh.has_color_map);
        let mesh = primary.extract_isosurface(settings, None, Some(&primary));
        assert!(mesh.has_color_map);
        assert!(mesh.triangles.iter().flat_map(|t| t.color_val).all(|v| (v - 0.5).abs() < 1e-6));
    }

    #[test]
    fn cube_parsing_isosurface_extraction_rendering_and_iso_menu_without_modes() {
        // Without vibration modes (mode_count = 0), Modes menu and < > must NOT be present,
        // while Iso menu appears at base_x + 654 when a cube is loaded.
        let presets = [0.0005, 0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1];
        let mut tb_no_modes = Toolbar::new(true, None, 0, Some((0.005, presets)), true, false);
        assert_eq!(tb_no_modes.open_menu(), OpenMenu::None);
        // Clicking base_x+654 (870) opens Iso (not Modes)
        assert_eq!(tb_no_modes.click(900.0, 20.0).1, None);
        assert_eq!(tb_no_modes.open_menu(), OpenMenu::Iso);
        // Clicking where < > would be when modes exist does NOT emit StepMode
        assert_eq!(tb_no_modes.click(970.0, 20.0).1, None);
        assert_eq!(tb_no_modes.click(1005.0, 20.0).1, None);
        // Structure with neither modes nor cube has nothing at 870..1020
        let mut tb_plain = Toolbar::new(true, None, 0, None, false, false);
        assert_eq!(tb_plain.click(900.0, 20.0).1, None);
        assert_eq!(tb_plain.open_menu(), OpenMenu::None);

        // Exercise Iso menu controls: toggle, style, sign, /2, x2, opacity, preset, custom scientific input
        assert_eq!(tb_no_modes.click(900.0, 20.0).1, None);
        assert_eq!(tb_no_modes.open_menu(), OpenMenu::Iso);
        // Panel x=870, y=44
        assert_eq!(tb_no_modes.click(920.0, 62.0).1, Some(ToolbarAction::ToggleIso));
        assert_eq!(tb_no_modes.click(1060.0, 62.0).1, Some(ToolbarAction::CycleIsoStyle));
        assert_eq!(
            tb_no_modes.click(950.0, 96.0).1,
            Some(ToolbarAction::SetIsoSign(IsoSign::Positive))
        );
        assert_eq!(
            tb_no_modes.click(1015.0, 96.0).1,
            Some(ToolbarAction::SetIsoSign(IsoSign::Both))
        );
        assert_eq!(
            tb_no_modes.click(1080.0, 96.0).1,
            Some(ToolbarAction::SetIsoSign(IsoSign::Negative))
        );
        assert_eq!(tb_no_modes.click(930.0, 128.0).1, Some(ToolbarAction::ScaleIsoValue(0.5)));
        assert_eq!(tb_no_modes.click(1090.0, 128.0).1, Some(ToolbarAction::ScaleIsoValue(2.0)));
        // Opacity - / + at x=952..988, 1074..1114, y=148..172
        assert_eq!(
            tb_no_modes.click(970.0, 158.0).1,
            Some(ToolbarAction::AdjustIsoOpacity(-0.10))
        );
        assert_eq!(
            tb_no_modes.click(1090.0, 158.0).1,
            Some(ToolbarAction::AdjustIsoOpacity(0.10))
        );
        // Preset 0 (0.0005) at x=878..934, y=200..224
        assert!(matches!(
            tb_no_modes.click(900.0, 210.0).1,
            Some(ToolbarAction::SetIsoValue(v)) if (v - 0.0005).abs() < 1e-6
        ));
        // Edit IsoInput box (x=952..1070, y=116..142) to "2e-3"
        tb_no_modes.click(1000.0, 128.0);
        assert!(tb_no_modes.is_editing());
        let (_, iso_act) = tb_no_modes.handle_keys(&[
            Key::Backspace,
            Key::Backspace,
            Key::Backspace,
            Key::Backspace,
            Key::Key2,
            Key::E,
            Key::Minus,
            Key::Key3,
            Key::Enter,
        ]);
        assert!(matches!(
            iso_act,
            Some(ToolbarAction::SetIsoValue(v)) if (v - 0.002).abs() < 1e-6
        ));

        // Build a synthetic signed 10x10x10 Gaussian-dipole CUBE including Fortran glued-minus numbers
        let n = 10usize;
        let mut cube_text = String::from(
            "Synthetic dipole CUBE\nTest signed field\n    2    0.000000    0.000000    0.000000\n",
        );
        cube_text.push_str("   10    1.000000    0.000000    0.000000\n");
        cube_text.push_str("   10    0.000000    1.000000    0.000000\n");
        cube_text.push_str("   10    0.000000    0.000000    1.000000\n");
        cube_text.push_str("    8    6.000000    3.500000    5.000000    5.000000\n");
        cube_text.push_str("    1    1.000000    6.500000    5.000000    5.000000\n");
        let mut col = 0usize;
        for ix in 0..n {
            for iy in 0..n {
                for iz in 0..n {
                    let dxp = ix as f32 - 3.5;
                    let dxn = ix as f32 - 6.5;
                    let dy = iy as f32 - 5.0;
                    let dz = iz as f32 - 5.0;
                    let v = 0.08 * (-(dxp * dxp + dy * dy + dz * dz) / 3.0).exp()
                        - 0.08 * (-(dxn * dxn + dy * dy + dz * dz) / 3.0).exp();
                    // Deliberately emit CP2K-style glued minus signs without separating space
                    if v < 0.0 {
                        cube_text.push_str(&format!("{v:.5E}"));
                    } else {
                        cube_text.push_str(&format!(" {v:.5E}"));
                    }
                    col += 1;
                    if col % 6 == 0 {
                        cube_text.push('\n');
                    }
                }
            }
        }
        cube_text.push('\n');

        let scene = crate::cube::parse_cube_bytes("dipole.cube", cube_text.as_bytes(), None).unwrap();
        assert_eq!(scene.frames[0].atoms.len(), 2);
        assert!(scene.modes.is_empty());
        let cube = scene.cube.as_ref().unwrap();
        assert_eq!(cube.dims, [10, 10, 10]);
        assert!(cube.is_signed());
        let defaults = cube.default_iso_settings();
        assert_eq!(defaults.sign, IsoSign::Both);
        assert!(defaults.visible);

        // Extract both positive and negative lobes and verify non-empty triangles of both signs.
        let mesh = cube.extract_isosurface(defaults, None, None);
        assert!(!mesh.triangles.is_empty());
        assert!(mesh.triangles.iter().any(|t| t.positive));
        assert!(mesh.triangles.iter().any(|t| !t.positive));

        // Rendering with isosurface ON differs visibly from OFF in both translucent and solid modes.
        let disp = scene.frames[0].build_display(None, &BondConfig::default(), true);
        let mut canvas = Canvas::with_size(640, 480);
        let view = View::fit_frame(&disp, 640, viewport_height(480), true);
        let base_ropts = RenderOptions {
            transparent: false,
            render_scale: 1.0,
            show_axes: true,
            show_colorbar: true,
            mode: DisplayMode::BallAndStick,
            theme: Theme::Light,
            top_inset: TOOLBAR_HEIGHT,
            bottom_inset: STATUS_BAR_HEIGHT,
            show_cell: true,
            dim_fixed: true,
            show_spins: true,
            active_mode: None,
            phase_offset: 0.0,
            amplitude: 1.0,
            show_arrows: false,
            iso_mesh: None,
            iso_style: IsoStyle::Smooth,
            iso_opacity: DEFAULT_ISO_OPACITY,
            iso_flip_sign: false,
            iso_colormap: ColorMap::Rainbow,
            colorbar_label: None,
            selected: &[],
        };
        canvas.draw(&disp, &view, &base_ropts);
        let without_iso = canvas.pixels.clone();

        canvas.draw(
            &disp,
            &view,
            &RenderOptions {
                iso_mesh: Some(&mesh),
                iso_style: IsoStyle::Smooth,
                iso_opacity: DEFAULT_ISO_OPACITY,
                ..base_ropts
            },
        );
        let with_smooth = canvas.pixels.clone();
        assert_ne!(without_iso, with_smooth);

        canvas.draw(
            &disp,
            &view,
            &RenderOptions {
                iso_mesh: Some(&mesh),
                iso_style: IsoStyle::Solid,
                iso_opacity: 1.0,
                ..base_ropts
            },
        );
        let with_solid = canvas.pixels.clone();
        assert_ne!(with_smooth, with_solid);

        canvas.draw(
            &disp,
            &view,
            &RenderOptions {
                iso_mesh: Some(&mesh),
                iso_style: IsoStyle::Wireframe,
                iso_opacity: 1.0,
                ..base_ropts
            },
        );
        assert_ne!(with_solid, canvas.pixels);

        // Status bar shows ISO status cleanly.
        let (p_iso, _, hi_iso) = format_status_bar(
            &disp,
            &[],
            None,
            1.0,
            Some(defaults),
            false,
            false,
            false,
            true,
            true,
        );
        assert!(hi_iso);
        assert!(p_iso.starts_with("ISO +/- "));

        // CLI --cube, --iso, --iso-sign parse cleanly.
        let cli = parse_args(
            [
                "slab.inp",
                "--cube",
                "delta.cube",
                "--iso",
                "0.002",
                "--iso-sign",
                "both",
            ]
            .into_iter()
            .map(OsString::from),
        )
        .unwrap();
        assert_eq!(cli.cube_path, Some(PathBuf::from("delta.cube")));
        assert_eq!(cli.iso_value, Some(0.002));
        assert_eq!(cli.iso_sign, Some(IsoSign::Both));
    }

    #[test]
    fn pdb_element_column_is_authoritative_and_atom_name_fallback_uses_alignment() {
        let atom = |name: &str| format!("ATOM      1 {name} UNK     1       0.000   0.000   0.000  1.00  0.00");
        let explicit = |name: &str, element: &str| format!("{:<76}{element:>2}", atom(name));
        for (record, expected) in [
            (explicit(" F  ", "FE"), "Fe"),
            (explicit(" C  ", "CL"), "Cl"),
            (explicit(" C  ", "CA"), "Ca"),
            (atom(" CA "), "C"),
            (atom(" HG "), "H"),
            (atom("CA  "), "Ca"),
            (atom("FE1 "), "Fe"),
            (atom(" ZN "), "Zn"),
            (atom("1HB "), "H"),
            (atom("HG11"), "H"),
            (atom("HE21"), "H"),
            (atom("HO2'"), "H"),
            (atom("HG  "), "Hg"),
            (atom("HG1 "), "Hg"),
            (atom("Hg11"), "Hg"),
            (explicit("HG11", "HG"), "Hg"),
            (explicit("HG11", "H"), "H"),
            (explicit(" Fe ", ""), "Fe"),
        ] {
            let scene = crate::formats::parse_pdb_str("atom.pdb", &record).unwrap();
            assert_eq!(scene.frames[0].atoms[0].symbol, expected, "{record}");
        }
        let err = crate::formats::parse_pdb_str("atom.pdb", &explicit(" C  ", "XX")).unwrap_err();
        assert!(err.contains("invalid explicit PDB element"), "{err}");
    }

    #[test]
    fn malformed_pdb_atom_columns_return_errors() {
        for (record, expected) in [
            ("ATOM      1  C   UNK", "truncated"),
            ("ATOM      1  C   UNK     1       0.000   0.00é   0.000  1.00  0.00", "non-ASCII"),
        ] {
            let err = crate::formats::parse_pdb_str("atom.pdb", record).unwrap_err();
            assert!(err.contains(expected), "{err}");
        }
    }

    #[test]
    fn poscar_gjf_cif_and_pdb_structure_formats_parse_strictly() {
        // 1. VASP5 POSCAR with Selective dynamics (full fixed F F F, partial fixed T T F, active T T T)
        let poscar = "\
Ga2O3 slab with water
1.0
  8.0  0.0  0.0
  0.0  8.0  0.0
  0.0  0.0 16.0
Ga O H
1 2 1
Selective dynamics
Direct
  0.00 0.00 0.10 F F F
  0.25 0.00 0.10 T T F
  0.25 0.00 0.25 T T T
  0.25 0.12 0.25 T T T
";
        let ps = crate::formats::parse_poscar_str("POSCAR", poscar).unwrap();
        let pf = &ps.frames[0];
        assert_eq!(pf.atoms.len(), 4);
        assert!(pf.cell.is_some());
        assert_eq!(pf.pbc, Some([true, true, true]));
        assert!(pf.atoms[0].fixed);
        assert_eq!(pf.atoms[0].fixed_components.as_deref(), Some("XYZ"));
        assert!(pf.atoms[1].fixed);
        assert_eq!(pf.atoms[1].fixed_components.as_deref(), Some("Z"));
        assert!(!pf.atoms[2].fixed);
        assert!((pf.atoms[2].position[0] - 2.0).abs() < 1e-4);
        assert!((pf.atoms[2].position[2] - 4.0).abs() < 1e-4);

        // Negative scale factor = target volume in A^3 (1000 A^3 on unit cube -> 10x10x10)
        let vol_poscar = "vol\n-1000.0\n1 0 0\n0 1 0\n0 0 1\nFe\n1\nDirect\n0.5 0.5 0.5\n";
        let vs = crate::formats::parse_poscar_str("CONTCAR", vol_poscar).unwrap();
        assert!((vs.frames[0].atoms[0].position[0] - 5.0).abs() < 1e-3);
        // Reject VASP4 without explicit species line
        let vasp4 = "bad\n1.0\n4 0 0\n0 4 0\n0 0 4\n1\nDirect\n0 0 0\n";
        assert!(crate::formats::parse_poscar_str("POSCAR", vasp4).is_err());

        // 2. Gaussian GJF with atomic numbers, freeze flag -1, and TV cell vectors
        let gjf = "\
%chk=test.chk
#p B3LYP/def2-TZVP opt

Title line

0 1
8  -1  0.0000  0.0000  0.0000
H   0  0.7570  0.5860  0.0000
1      -0.7570 0.5860  0.0000
Tv     10.0    0.0     0.0
Tv      0.0   10.0     0.0
Tv      0.0    0.0    10.0
";
        let gs = crate::formats::parse_gjf_str("water.gjf", gjf).unwrap();
        let gf = &gs.frames[0];
        assert_eq!(gf.atoms.len(), 3);
        assert_eq!(gf.atoms[0].symbol, "O");
        assert!(gf.atoms[0].fixed);
        assert!(!gf.atoms[1].fixed);
        assert_eq!(gf.atoms[2].symbol, "H");
        assert!(gf.cell.is_some());
        assert_eq!(gf.pbc, Some([true, true, true]));
        // Reject --Link1-- and geom=check
        assert!(crate::formats::parse_gjf_str("bad.gjf", "# opt\n\nt\n\n0 1\nH 0 0 0\n\n--Link1--\n").is_err());
        assert!(crate::formats::parse_gjf_str("bad.gjf", "# opt geom=check\n\nt\n\n0 1\n").is_err());

        // 3. CIF with explicit symmetry expansion (Fm-3m / rock-salt subset) and uncertainty suffix
        let cif = "\
data_nacl
_cell_length_a 5.640(2)
_cell_length_b 5.640(2)
_cell_length_c 5.640(2)
_cell_angle_alpha 90
_cell_angle_beta  90
_cell_angle_gamma 90
loop_
_space_group_symop_operation_xyz
'x, y, z'
'x+1/2, y+1/2, z'
'x+1/2, y, z+1/2'
'x, y+1/2, z+1/2'
loop_
_atom_site_label
_atom_site_type_symbol
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
_atom_site_occupancy
Na1 Na1+ 0.0 0.0 0.0 1.0
Cl1 Cl1- 0.5 0.0 0.0 1.0
";
        let cs = crate::formats::parse_cif_str("nacl.cif", cif).unwrap();
        let cf = &cs.frames[0];
        // 2 asymmetric sites * 4 F-centering ops = 8 atoms in conventional cell
        assert_eq!(cf.atoms.len(), 8);
        assert_eq!(cf.atoms.iter().filter(|a| a.symbol == "Na").count(), 4);
        assert_eq!(cf.atoms.iter().filter(|a| a.symbol == "Cl").count(), 4);
        assert!(cf.cell.is_some());
        // Reject partial occupancy and non-P1 CIF missing symmetry operations
        let bad_occ = cif.replace("1.0\nCl1", "0.5\nCl1");
        assert!(crate::formats::parse_cif_str("bad.cif", &bad_occ).is_err());
        let no_sym = "\
data_bad
_cell_length_a 5.0
_cell_length_b 5.0
_cell_length_c 5.0
_cell_angle_alpha 90
_cell_angle_beta 90
_cell_angle_gamma 90
_space_group_name_H-M_alt 'Fm-3m'
loop_
_atom_site_type_symbol
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
Na 0.0 0.0 0.0
";
        assert!(crate::formats::parse_cif_str("nosym.cif", no_sym).is_err());

        // 4. Multi-frame PDB trajectory with CRYST1
        let pdb = "\
CRYST1   10.000   10.000   10.000  90.00  90.00  90.00 P 1
MODEL        1
ATOM      1  O   WAT     1       5.000   5.000   5.000  1.00  0.00           O
ATOM      2  H1  WAT     1       5.757   5.586   5.000  1.00  0.00           H
ENDMDL
MODEL        2
ATOM      1  O   WAT     1       5.000   5.000   5.200  1.00  0.00           O
ATOM      2  H1  WAT     1       5.757   5.586   5.200  1.00  0.00           H
ENDMDL
";
        let pds = crate::formats::parse_pdb_str("traj.pdb", pdb).unwrap();
        assert_eq!(pds.frames.len(), 2);
        assert_eq!(pds.frames[0].atoms.len(), 2);
        assert!(pds.frames[0].cell.is_some());
        assert!((pds.frames[1].atoms[0].position[2] - 5.2).abs() < 1e-4);
    }

    #[test]
    fn dual_cube_esp_color_mapping_and_cp2k_magnetization_spin_arrows_work() {
        // 1. CP2K &KIND MAGNETIZATION parsing + collinear spin arrow rendering + status bar
        let mag_inp = r#"
&FORCE_EVAL
  &SUBSYS
    &CELL
      A 8.0 0.0 0.0
      B 0.0 8.0 0.0
      C 0.0 0.0 8.0
      PERIODIC XYZ
    &END CELL
    &COORD
      Fe_m1 2.0 4.0 4.0
      Fe_m2 6.0 4.0 4.0
      O     4.0 4.0 4.0
    &END COORD
    &KIND Fe_m1
      ELEMENT Fe
      MAGNETIZATION 4.0
    &END KIND
    &KIND Fe_m2
      ELEMENT Fe
      MAGNETIZATION -4.0
    &END KIND
    &KIND O
      ELEMENT O
    &END KIND
  &END SUBSYS
&END FORCE_EVAL
"#;
        let mag_scene = crate::cp2k::parse_cp2k_str("afm.inp", mag_inp, None).unwrap();
        let atoms = &mag_scene.frames[0].atoms;
        assert_eq!(atoms[0].magnetization, Some(4.0));
        assert_eq!(atoms[1].magnetization, Some(-4.0));
        assert_eq!(atoms[2].magnetization, None);
        let disp = mag_scene.frames[0].build_display(None, &BondConfig::default(), true);
        let (p_up, _, _) = format_status_bar(&disp, &[0], None, 1.0, None, false, false, false, true, true);
        assert!(p_up.contains("M=+4.0"));
        let (p_dn, _, _) = format_status_bar(&disp, &[1], None, 1.0, None, false, false, false, true, true);
        assert!(p_dn.contains("M=-4.0"));

        let mut canvas = Canvas::with_size(640, 480);
        let view = View::fit_frame(&disp, 640, viewport_height(480), true);
        let ropts_spins = RenderOptions {
            transparent: false,
            render_scale: 1.0,
            show_axes: true,
            show_colorbar: true,
            mode: DisplayMode::BallAndStick,
            theme: Theme::Light,
            top_inset: TOOLBAR_HEIGHT,
            bottom_inset: STATUS_BAR_HEIGHT,
            show_cell: true,
            dim_fixed: true,
            show_spins: true,
            active_mode: None,
            phase_offset: 0.0,
            amplitude: 1.0,
            show_arrows: false,
            iso_mesh: None,
            iso_style: IsoStyle::Smooth,
            iso_opacity: DEFAULT_ISO_OPACITY,
            iso_flip_sign: false,
            iso_colormap: ColorMap::Rainbow,
            colorbar_label: None,
            selected: &[],
        };
        canvas.draw(&disp, &view, &ropts_spins);
        let with_spins = canvas.pixels.clone();
        canvas.draw(
            &disp,
            &view,
            &RenderOptions {
                show_spins: false,
                ..ropts_spins
            },
        );
        assert_ne!(with_spins, canvas.pixels);

        // 2. Dual-CUBE ESP color mapping: positive density sphere colored by linear potential ramp along X
        let n = 10usize;
        let make_cube = |f: &dyn Fn(usize, usize, usize) -> f32| -> String {
            let mut s = String::from("test\ntest\n1 0 0 0\n10 1 0 0\n10 0 1 0\n10 0 0 1\n8 6 5 5 5\n");
            for ix in 0..n {
                for iy in 0..n {
                    for iz in 0..n {
                        s.push_str(&format!(" {:.5E}", f(ix, iy, iz)));
                    }
                    s.push('\n');
                }
            }
            s
        };
        let dens_txt = make_cube(&|ix, iy, iz| {
            let dx = ix as f32 - 5.0;
            let dy = iy as f32 - 5.0;
            let dz = iz as f32 - 5.0;
            0.10 * (-(dx * dx + dy * dy + dz * dz) / 4.0).exp()
        });
        let pot_txt = make_cube(&|ix, _iy, _iz| (ix as f32 - 5.0) * 0.05);
        let dens_scene = crate::cube::parse_cube_bytes("dens.cube", dens_txt.as_bytes(), None).unwrap();
        let pot_scene = crate::cube::parse_cube_bytes("pot.cube", pot_txt.as_bytes(), None).unwrap();
        let dens_cube = dens_scene.cube.as_ref().unwrap();
        let pot_cube = pot_scene.cube.as_ref().unwrap();

        let mut settings = dens_cube.default_iso_settings();
        settings.value = 0.02;
        let mesh_raw = dens_cube.extract_isosurface(settings, None, Some(pot_cube));
        assert!(mesh_raw.has_color_map);
        assert!(mesh_raw.color_min < 0.0 && mesh_raw.color_max > 0.0);

        settings.flip_color_sign = true;
        let mesh_flip = dens_cube.extract_isosurface(settings, None, Some(pot_cube));
        assert!(mesh_flip.has_color_map);

        let ddisp = dens_scene.frames[0].build_display(None, &BondConfig::default(), true);
        let dview = View::fit_frame(&ddisp, 640, viewport_height(480), true);
        canvas.draw(
            &ddisp,
            &dview,
            &RenderOptions {
                iso_mesh: Some(&mesh_raw),
                iso_flip_sign: false,
                ..ropts_spins
            },
        );
        let img_raw = canvas.pixels.clone();
        canvas.draw(
            &ddisp,
            &dview,
            &RenderOptions {
                iso_mesh: Some(&mesh_flip),
                iso_flip_sign: true,
                ..ropts_spins
            },
        );
        let img_flip = canvas.pixels.clone();
        assert_ne!(img_raw, img_flip);

        // Switching colormap produces distinct mapped pixels across all 6 colormaps.
        for cm in [
            ColorMap::Rwb,
            ColorMap::Coolwarm,
            ColorMap::Viridis,
            ColorMap::Plasma,
            ColorMap::Inferno,
        ] {
            canvas.draw(
                &ddisp,
                &dview,
                &RenderOptions {
                    iso_mesh: Some(&mesh_raw),
                    iso_colormap: cm,
                    ..ropts_spins
                },
            );
            assert_ne!(img_raw, canvas.pixels, "colormap {} should differ from Rainbow", cm.label());
        }

        // CLI flags --color-cube, --colormap, --flip-color-sign, --no-spins parse cleanly
        let cli = parse_args(
            [
                "dens.cube",
                "--color-cube",
                "v_hartree.cube",
                "--colormap",
                "viridis",
                "--flip-color-sign",
                "--no-spins",
            ]
            .into_iter()
            .map(OsString::from),
        )
        .unwrap();
        assert_eq!(cli.color_cube_path, Some(PathBuf::from("v_hartree.cube")));
        assert_eq!(cli.colormap, ColorMap::Viridis);
        assert!(cli.flip_color_sign);
        assert!(!cli.show_spins);
    }
}
