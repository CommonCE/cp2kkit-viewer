#[path = "support/png.rs"]
mod png;

use png::{Image, TempDir, decode};
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const SIZE: (usize, usize) = (256, 192);
const LIGHT: [u8; 3] = [0xfa, 0xfb, 0xfd];
const DARK: [u8; 3] = [0x18, 0x21, 0x2e];
const XYZ: &str = "3\nProperties=species:S:1:pos:R:3\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n";
const VIBRATION: &str = r#"{
  "schema": "cp2kkit-viewer-scene-v1",
  "atoms": [
    {"symbol":"O", "position":[0,0,0]},
    {"symbol":"H", "position":[0.96,0,0]},
    {"symbol":"H", "position":[-0.24,0.93,0]}
  ],
  "modes": [{"mode_id": 7, "frequency_cm_1": 333,
             "displacements": [{"atom_index":2, "vector":[0,0.4,0.2]}]}]
}"#;

fn run(dir: &Path, name: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cp2kkit-viewer"))
        .current_dir(dir)
        .env("DISPLAY", "")
        .args(["--render-png", name, "--width", "256", "--height", "192", "--no-axes"])
        .args(args)
        .output()
        .expect("launch headless viewer")
}

fn succeeded(result: Output) {
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(String::from_utf8_lossy(&result.stdout).starts_with("Wrote "));
}

fn failed(result: Output, message: &str) {
    assert!(!result.status.success(), "export unexpectedly succeeded");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains(message), "expected {message:?}, got {stderr}");
}

fn render(dir: &Path, name: &str, args: &[&str]) -> Image {
    succeeded(run(dir, name, args));
    let image = decode(&fs::read(dir.join(name)).unwrap());
    assert_eq!((image.width, image.height), SIZE);
    image
}

fn non_uniform(image: &Image) {
    assert!(image.pixels.chunks_exact(if image.color_type == 2 { 3 } else { 4 })
        .any(|p| p != image.pixel(0, 0)));
}

#[test]
fn demo_is_rgb_deterministic_and_uses_theme_background() {
    let temp = TempDir::new();
    let dir = temp.path();
    let light = render(dir, "light.png", &["--light"]);
    assert_eq!(light.color_type, 2);
    assert_eq!(light.pixel(0, 0), &LIGHT);
    non_uniform(&light);
    let dark = render(dir, "dark.png", &["--dark"]);
    assert_eq!(dark.color_type, 2);
    assert_eq!(dark.pixel(0, 0), &DARK);
    assert_ne!(light.pixels, dark.pixels);
    succeeded(run(dir, "repeat.png", &["--light"]));
    assert_eq!(fs::read(dir.join("light.png")).unwrap(), fs::read(dir.join("repeat.png")).unwrap());
}

#[test]
fn cameras_and_supersampling_change_pixels_but_not_size() {
    let temp = TempDir::new();
    let dir = temp.path();
    let x = render(dir, "x.png", &["--view-axis", "x"]);
    let z = render(dir, "z.png", &["--view-axis", "z"]);
    let rotated = render(dir, "rot.png", &["--view-axis", "z", "--rot", "30,-45,15"]);
    let ss = render(dir, "ss.png", &["--view-axis", "z", "--supersample", "2"]);
    assert_ne!(x.pixels, z.pixels);
    assert_ne!(rotated.pixels, z.pixels);
    assert_ne!(rotated.pixels, x.pixels);
    assert_ne!(ss.pixels, z.pixels);
    non_uniform(&ss);
}

#[test]
fn renders_cp2k_and_cube_inputs() {
    let temp = TempDir::new();
    let dir = temp.path();
    fs::write(dir.join("water.inp"), "&FORCE_EVAL\n&SUBSYS\n&CELL\nABC 8 8 8\nPERIODIC NONE\n&END CELL\n&COORD\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n&END COORD\n&END SUBSYS\n&END FORCE_EVAL\n").unwrap();
    non_uniform(&render(dir, "water.png", &["water.inp", "--no-cell"]));
    let cube = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp2kkit-diff-angstrom.cube");
    non_uniform(&render(dir, "density.png", &[cube.to_str().unwrap()]));
}

#[test]
fn selects_trajectory_frames_and_vibrational_phases() {
    let temp = TempDir::new();
    let dir = temp.path();
    let second = "3\nProperties=species:S:1:pos:R:3\nO 0 0 0\nH 1.2 0 0\nH -0.7 0.65 0\n";
    fs::write(dir.join("water.extxyz"), format!("{XYZ}{second}")).unwrap();
    let first = render(dir, "first.png", &["water.extxyz", "--frame", "1"]);
    let second = render(dir, "second.png", &["water.extxyz", "--frame", "2"]);
    assert_ne!(first.pixels, second.pixels);

    fs::write(dir.join("vibration.json"), VIBRATION).unwrap();
    let base = render(dir, "base.png", &["vibration.json", "--mode-index", "1", "--phase", "0"]);
    let peak = render(dir, "peak.png", &["vibration.json", "--mode-index", "1", "--phase", "90"]);
    assert_ne!(base.pixels, peak.pixels);
}

fn write_dipole(path: &Path) {
    write_field(path, |x, y, z| {
        let lobe = |dx: f64| (-(dx * dx + y * y + z * z)).exp();
        0.08 * (lobe(x + 2.5) - lobe(x - 2.5))
    });
}

fn write_field(path: &Path, field: impl Fn(f64, f64, f64) -> f64) {
    let mut cube = String::from("Synthetic field\nAngstrom units\n1 -6 -6 -6\n\
        -25 0.5 0 0\n-25 0 0.5 0\n-25 0 0 0.5\n8 8 0 0 0\n");
    for i in 0..25 {
        let x = i as f64 * 0.5 - 6.0;
        for j in 0..25 {
            let y = j as f64 * 0.5 - 6.0;
            for k in 0..25 {
                let z = k as f64 * 0.5 - 6.0;
                let value = field(x, y, z);
                write!(cube, " {value:.7e}").unwrap();
            }
            cube.push('\n');
        }
    }
    fs::write(path, cube).unwrap();
}

#[test]
fn transparent_isosurface_has_straight_color_without_theme_halos() {
    let temp = TempDir::new();
    let dir = temp.path();
    write_dipole(&dir.join("dipole.cube"));
    let base = ["dipole.cube", "--view-axis", "z", "--no-cell", "--iso", "0.025",
        "--iso-sign", "both", "--iso-style", "smooth", "--iso-opacity", "0.5", "--supersample", "2"];
    let mut light_alpha = None;
    for (theme, bg) in [("--light", LIGHT), ("--dark", DARK)] {
        let alpha = render(dir, &format!("{theme}-alpha.png"), &[&base[..], &[theme, "--transparent"]].concat());
        let opaque = render(dir, &format!("{theme}-rgb.png"), &[&base[..], &[theme]].concat());
        assert_eq!(alpha.color_type, 6);
        for (x, y) in [(0, 0), (SIZE.0 - 1, 0), (0, SIZE.1 - 1), (SIZE.0 - 1, SIZE.1 - 1)] {
            assert_eq!(alpha.pixel(x, y), &[0, 0, 0, 0]);
            assert_eq!(opaque.pixel(x, y), &bg);
        }
        assert!(alpha.pixels.as_chunks::<4>().0.iter().filter(|p| p[3] == 0).all(|&p| p == [0; 4]));
        assert_eq!(alpha.pixel(SIZE.0 / 2, SIZE.1 / 2)[3], 255);
        let mut yellow = 0;
        let mut cyan = 0;
        let mut translucent = 0;
        for y in 0..SIZE.1 {
            for x in 0..SIZE.0 {
                // Isolate lobe pixels from the central atom and its antialiased edge.
                if x.abs_diff(SIZE.0 / 2) < 30 {
                    continue;
                }
                let [r, g, b, a] = <[u8; 4]>::try_from(alpha.pixel(x, y)).unwrap();
                if !(16..=239).contains(&a) {
                    continue;
                }
                translucent += 1;
                yellow += usize::from(r.saturating_sub(b) > 45 && g.saturating_sub(b) > 40);
                cyan += usize::from(g.saturating_sub(r) > 40 && b.saturating_sub(r) > 45);
                // If the PNG had a baked-in theme color, this would apply that
                // background a second time and no longer match the RGB render.
                for ((&straight, backdrop), &actual) in [r, g, b].iter().zip(bg).zip(opaque.pixel(x, y)) {
                    let a = u32::from(a);
                    let blended = (u32::from(straight) * a + u32::from(backdrop) * (255 - a) + 127) / 255;
                    assert!(actual.abs_diff(blended as u8) <= 2, "halo at ({x}, {y}) in {theme}");
                }
            }
        }
        assert!(translucent > 100 && yellow > 30 && cyan > 30, "missing signed lobes in {theme}");
        let alphas: Vec<_> = alpha.pixels.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        if let Some(light) = &light_alpha {
            assert_eq!(&alphas, light, "theme must not affect coverage");
        } else {
            light_alpha = Some(alphas);
        }
    }
}

#[test]
fn mapped_ranges_change_surface_colors_and_accept_negative_min_in_both_forms() {
    let temp = TempDir::new();
    let dir = temp.path();
    write_dipole(&dir.join("dipole.cube"));
    write_field(&dir.join("esp.cube"), |x, _, _| 0.02 + 0.003 * x);
    let base = ["dipole.cube", "--view-axis", "z", "--no-cell", "--iso", "0.025",
        "--color-cube", "esp.cube", "--colormap", "rwb", "--no-colorbar"];
    let export = |name, extra: &[&str]| render(dir, name, &[&base[..], extra].concat());
    let auto = export("auto.png", &[]);
    let equal = export("equal.png", &["--color-range=-0.05:0.05"]);
    let separated = export("separated.png", &["--color-range", "-0.05:0.05"]);
    let symmetric = export("symmetric.png", &["--color-symmetric"]);
    let flipped = export("flipped.png", &["--color-range=-0.05:0.05", "--flip-color-sign"]);
    assert_eq!(equal.pixels, separated.pixels);
    assert_ne!(auto.pixels, equal.pixels);
    assert_ne!(auto.pixels, symmetric.pixels);
    assert_ne!(symmetric.pixels, equal.pixels);
    assert_ne!(flipped.pixels, equal.pixels);
}

#[test]
fn custom_colorbar_label_replaces_only_the_header() {
    let temp = TempDir::new();
    let dir = temp.path();
    write_dipole(&dir.join("dipole.cube"));
    let base = ["dipole.cube", "--view-axis", "z", "--no-cell", "--iso", "0.025",
        "--color-cube", "dipole.cube", "--colormap", "rwb", "--flip-color-sign"];
    let export = |name, extra: &[&str]| render(dir, name, &[&base[..], extra].concat());
    let original = export("default.png", &[]);
    let custom = export("labeled.png", &["--colorbar-label", "ESP (kcal/mol)"]);
    let title_y = SIZE.1 - 34 - 12;
    let row_len = SIZE.0 * 3;
    let title_start = title_y * row_len;
    let title_end = (title_y + 7) * row_len;
    assert_eq!(original.pixels[..title_start], custom.pixels[..title_start]);
    assert_ne!(original.pixels[title_start..title_end], custom.pixels[title_start..title_end]);
    assert_eq!(original.pixels[title_end..], custom.pixels[title_end..]);
    let no_bar = export("no-bar.png", &["--no-colorbar"]);
    let hidden = export("hidden-label.png", &["--no-colorbar", "--colorbar-label", "ESP (eV/e)"]);
    assert_eq!(no_bar.pixels, hidden.pixels);
    export("max-label.png", &["--colorbar-label", &"[ESP!]".repeat(8)]);
}

#[test]
fn mo_rb_draws_red_and_blue_lobes_in_each_style_and_theme() {
    let temp = TempDir::new();
    let dir = temp.path();
    write_dipole(&dir.join("dipole.cube"));
    let base = ["dipole.cube", "--view-axis", "z", "--no-cell", "--iso", "0.025", "--iso-sign", "both"];
    succeeded(run(dir, "default.png", &base));
    succeeded(run(dir, "vesta.png", &[&base[..], &["--iso-palette", "vesta"]].concat()));
    assert_eq!(fs::read(dir.join("default.png")).unwrap(), fs::read(dir.join("vesta.png")).unwrap());
    for theme in ["--light", "--dark"] {
        for style in ["smooth", "solid", "wireframe"] {
            let image = render(dir, &format!("{theme}-{style}.png"),
                &[&base[..], &[theme, "--iso-style", style, "--iso-palette", "mo-rb"]].concat());
            let mut red = 0;
            let mut blue = 0;
            for y in 0..SIZE.1 {
                for x in 0..SIZE.0 {
                    if x.abs_diff(SIZE.0 / 2) < 30 {
                        continue;
                    }
                    let [r, g, b] = <[u8; 3]>::try_from(image.pixel(x, y)).unwrap();
                    red += usize::from(r.saturating_sub(g.max(b)) > 30);
                    blue += usize::from(b.saturating_sub(r.max(g)) > 45);
                }
            }
            assert!(red > 15 && blue > 15, "missing red/blue lobes in {theme} {style}: {red}/{blue}");
        }
    }
}

#[test]
fn invalid_surface_color_options_fail_before_export() {
    let temp = TempDir::new();
    let dir = temp.path();
    for (args, error) in [
        (&["--color-range=-0.05:0.05", "--color-symmetric"][..], "mutually exclusive"),
        (&["--color-symmetric", "--color-range", "-0.05:0.05"], "mutually exclusive"),
        (&["--color-range", "1:1"], "MIN < MAX"),
        (&["--color-range=1:-1"], "MIN < MAX"),
        (&["--color-range=-inf:0.5"], "finite number"),
        (&["--color-range=0:NaN"], "finite number"),
        (&["--color-range=0"], "MIN:MAX"),
        (&["--color-range"], "missing MIN:MAX"),
        (&["--colorbar-label", ""], "1..=48 printable ASCII"),
        (&["--colorbar-label", "ESP\n(kcal/mol)"], "1..=48 printable ASCII"),
        (&["--colorbar-label", "ESP\t(kcal/mol)"], "1..=48 printable ASCII"),
        (&["--colorbar-label", "ESP µ"], "1..=48 printable ASCII"),
        (&["--iso-palette", "rwb"], "invalid --iso-palette"),
    ] {
        failed(run(dir, "bad.png", args), error);
    }
    failed(run(dir, "bad.png", &["--colorbar-label", &"X".repeat(49)]), "1..=48 printable ASCII");
    assert!(!dir.join("bad.png").exists());
}

#[test]
fn export_never_clobbers_cp2k_topology_coordinates() {
    let temp = TempDir::new();
    let dir = temp.path();
    fs::create_dir(dir.join("inputs")).unwrap();
    let atoms = dir.join("inputs/atoms.xyz");
    fs::write(&atoms, XYZ).unwrap();
    fs::write(dir.join("water.xyz"), XYZ).unwrap();
    fs::write(dir.join("inputs/topology.inp"), "\
&FORCE_EVAL
  &SUBSYS
    &CELL
      ABC 8 8 8
      PERIODIC NONE
    &END CELL
    &TOPOLOGY
      COORD_FILE_FORMAT XYZ
      COORD_FILE_NAME atoms.xyz
    &END TOPOLOGY
  &END SUBSYS
&END FORCE_EVAL
").unwrap();
    for args in [
        &["inputs/topology.inp", "--overwrite"][..],
        &["water.xyz", "--cell", "inputs/topology.inp", "--overwrite"][..],
    ] {
        failed(run(dir, "inputs/atoms.xyz", args), "input file");
        assert_eq!(fs::read(&atoms).unwrap(), XYZ.as_bytes());
    }
}

#[test]
fn headless_export_refuses_a_truncated_isosurface_unless_hidden() {
    let temp = TempDir::new();
    let dir = temp.path();
    let mut cube = String::from("Dense plane\nAngstrom units\n1 0 0 0\n\
        -176 0.1 0 0\n-176 0 0.1 0\n-2 0 0 1\n8 8 0 0 0\n");
    let row = "0 1 ".repeat(176);
    for _ in 0..176 {
        writeln!(cube, "{row}").unwrap();
    }
    fs::write(dir.join("plane.cube"), cube).unwrap();
    failed(run(dir, "capped.png", &["plane.cube", "--iso", "0.5"]),
        "isosurface was truncated at the 240000-triangle limit");
    assert!(!dir.join("capped.png").exists());
    non_uniform(&render(dir, "hidden.png", &["plane.cube", "--iso", "0.5", "--no-iso"]));
}

#[test]
fn headless_export_refuses_a_truncated_atom_display() {
    let temp = TempDir::new();
    let dir = temp.path();
    fs::write(dir.join("periodic.extxyz"), "\
3
Lattice=\"10 0 0 0 10 0 0 0 10\" pbc=\"T T T\" Properties=species:S:1:pos:R:3
O 2.5 2.5 2.5
O 5 5 5
O 7.5 7.5 7.5
").unwrap();
    failed(run(dir, "capped.png", &["periodic.extxyz", "--boundary", "0:20,0:20,0:20"]),
        "displayed atoms were truncated at the 20000-atom limit");
    assert!(!dir.join("capped.png").exists());
    non_uniform(&render(dir, "narrow.png", &["periodic.extxyz", "--boundary", "0:1,0:1,0:1"]));
}

#[test]
fn auto_fit_brings_an_off_center_isosurface_into_view() {
    let temp = TempDir::new();
    let dir = temp.path();
    let mut cube = String::from("Off-center plane\nAngstrom units\n1 20 -2 -1\n\
        -5 1 0 0\n-5 0 1 0\n-2 0 0 1\n8 8 0 0 0\n");
    cube.push_str(&"0 1\n".repeat(25));
    fs::write(dir.join("offset.cube"), cube).unwrap();
    let args = ["offset.cube", "--view-axis", "z", "--iso", "0.5", "--iso-style", "smooth",
        "--iso-opacity", "0.5", "--transparent"];
    let visible = render(dir, "visible.png", &args);
    let hidden = render(dir, "hidden.png", &[&args[..], &["--no-iso"]].concat());
    assert_ne!(visible.pixels, hidden.pixels);
    // Require translucent surface pixels, not just a change in atom framing.
    let translucent = |image: &Image| image.pixels.as_chunks::<4>().0.iter()
        .filter(|p| (16..=239).contains(&p[3])).count();
    assert!(translucent(&visible) > translucent(&hidden) + 100);
}

#[test]
fn attached_cubes_must_align_with_the_selected_frame() {
    let temp = TempDir::new();
    let dir = temp.path();
    let cube = include_str!("fixtures/cp2kkit-diff-angstrom.cube");
    fs::write(dir.join("field.cube"), cube).unwrap();
    fs::write(dir.join("shifted.cube"), cube.replace("0.25 0.5 0.75", "10.25 0.5 0.75")).unwrap();
    let matching = "1\nProperties=species:S:1:pos:R:3\nH 0.25 0.5 0.75\n";
    let shifted = "1\nProperties=species:S:1:pos:R:3\nH 10.25 0.5 0.75\n";
    fs::write(dir.join("matching.xyz"), matching).unwrap();
    fs::write(dir.join("shifted.xyz"), shifted).unwrap();
    fs::write(dir.join("trajectory.extxyz"), format!("{shifted}{matching}")).unwrap();

    failed(run(dir, "bad.png", &["shifted.xyz", "--cube", "field.cube"]),
        "--cube file field.cube coordinate mismatch at atom #1 (H)");
    failed(run(dir, "bad.png", &["matching.xyz", "--cube", "field.cube", "--color-cube", "shifted.cube"]),
        "--color-cube file shifted.cube coordinate mismatch at atom #1 (H)");
    failed(run(dir, "bad.png", &["trajectory.extxyz", "--frame", "3", "--cube", "missing.cube"]),
        "--frame 3 is out of range");
    assert!(!dir.join("bad.png").exists());

    succeeded(run(dir, "matching.png", &["matching.xyz", "--cube", "field.cube"]));
    succeeded(run(dir, "frame2.png", &["trajectory.extxyz", "--frame", "2", "--cube", "field.cube",
        "--color-cube", "field.cube"]));

    // A template cell may have different coordinates; its PBC lets the shifted
    // structure match both grid atom lists modulo the cell.
    fs::write(dir.join("cell.extxyz"), "\
1
Lattice=\"2 0 0 0 2 0 0 0 2\" pbc=\"T T T\" Properties=species:S:1:pos:R:3
H 0 0 0
").unwrap();
    succeeded(run(dir, "periodic.png", &["shifted.xyz", "--cell", "cell.extxyz", "--cube", "field.cube",
        "--color-cube", "field.cube"]));
}

#[test]
fn uppercase_pdb_iron_renders_as_iron_not_fluorine() {
    let temp = TempDir::new();
    let dir = temp.path();
    let record = "HETATM    1 FE   UNK     1       0.000   0.000   0.000  1.00  0.00";
    for (name, element) in [("upper.pdb", "FE"), ("mixed.pdb", "Fe"), ("fluorine.pdb", "F")] {
        fs::write(dir.join(name), format!("{record:<76}{element:>2}\n")).unwrap();
    }
    fs::write(dir.join("iron.xyz"), "1\nIron\nFe 0 0 0\n").unwrap();
    let upper = render(dir, "upper.png", &["upper.pdb"]);
    let mixed = render(dir, "mixed.png", &["mixed.pdb"]);
    let fluorine = render(dir, "fluorine.png", &["fluorine.pdb"]);
    let xyz = render(dir, "xyz.png", &["iron.xyz"]);
    assert_eq!(upper.pixels, mixed.pixels);
    assert_eq!(upper.pixels, xyz.pixels);
    assert_ne!(upper.pixels, fluorine.pixels);

    fs::write(
        dir.join("val_hg11.pdb"),
        "ATOM      1 HG11 VAL     1       0.250   0.500   0.750  1.00  0.00\n",
    )
    .unwrap();
    fs::write(dir.join("h.cube"), include_str!("fixtures/cp2kkit-diff-angstrom.cube")).unwrap();
    non_uniform(&render(dir, "val_hg11.png", &["val_hg11.pdb", "--cube", "h.cube"]));
}

#[cfg(unix)]
#[test]
fn export_never_clobbers_inputs_or_symlinks() {
    let temp = TempDir::new();
    let dir = temp.path();
    fs::write(dir.join("out.png"), b"keep me").unwrap();
    failed(run(dir, "out.png", &[]), "--overwrite");
    assert_eq!(fs::read(dir.join("out.png")).unwrap(), b"keep me");
    std::os::unix::fs::symlink("out.png", dir.join("link.png")).unwrap();
    failed(run(dir, "link.png", &["--overwrite"]), "non-regular export target");
    assert!(fs::symlink_metadata(dir.join("link.png")).unwrap().is_symlink());
    assert_eq!(fs::read(dir.join("out.png")).unwrap(), b"keep me");
    fs::write(dir.join("input.xyz"), XYZ).unwrap();
    failed(run(dir, "./input.xyz", &["input.xyz", "--overwrite"]), "input file");
    assert_eq!(fs::read_to_string(dir.join("input.xyz")).unwrap(), XYZ);
    assert_eq!(render(dir, "out.png", &["--overwrite"]).color_type, 2);
}

#[test]
fn invalid_args_fail_before_creating_any_output() {
    let temp = TempDir::new();
    let dir = temp.path();
    fs::write(dir.join("vibration.json"), VIBRATION).unwrap();
    fs::write(dir.join("water.xyz"), XYZ).unwrap();
    let cases: &[(&[&str], &str)] = &[
        (&["--width", "0"], "--width"), (&["--height", "0"], "--height"),
        (&["--supersample", "3"], "--supersample"), (&["--zoom", "-1"], "--zoom"),
        (&["--zoom", "NaN"], "--zoom"), (&["--rot", "NaN,0,0"], "--rot"),
        (&["--rot", "10,20"], "--rot"), (&["--frame", "0"], "--frame"),
        (&["--frame", "99"], "out of range"),
        (&["water.xyz", "--mode-index", "1"], "requires a scene"),
        (&["--mode-index", "99"], "out of range"),
        (&["vibration.json", "--mode-index", "99"], "out of range"),
        (&["--view-axis", "w"], "--view-axis"), (&["--iso-opacity", "2.0"], "--iso-opacity"),
        (&["--smoke-test"], "cannot be combined"),
    ];
    for (args, message) in cases {
        failed(run(dir, "out.png", args), message);
        assert!(!dir.join("out.png").exists(), "output created for {args:?}");
    }
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
}

#[test]
fn renders_cp2k_topology_kinds_cell_ref_and_restraints() {
    let temp = TempDir::new();
    let dir = temp.path();
    fs::write(
        dir.join("fe.xyz"),
        "2\nframe 1\nFe1 0 0 0\nFe2 1.5 1.5 1.5\n2\nframe 2\nFe1 0 0 0\nFe2 9 9 9\n",
    )
    .unwrap();
    fs::write(
        dir.join("afm.inp"),
        "\
&FORCE_EVAL
  &SUBSYS
    &CELL
      ABC 3 3 3
      &CELL_REF
        ABC 9 9 9
      &END CELL_REF
    &END CELL
    &TOPOLOGY
      COORD_FILE_FORMAT XYZ
      COORD_FILE_NAME fe.xyz
    &END TOPOLOGY
    &KIND Fe1
      ELEMENT Fe
      MAGNETIZATION 4
    &END KIND
    &KIND Fe2
      MAGNETIZATION -4
    &END KIND
  &END SUBSYS
&END FORCE_EVAL
&MOTION
  &CONSTRAINT
    &FIXED_ATOMS
      LIST 1..2
      &RESTRAINT
        K 0.01
      &END RESTRAINT
    &END FIXED_ATOMS
  &END CONSTRAINT
&END MOTION
",
    )
    .unwrap();

    let with_spins = render(dir, "spins.png", &["afm.inp"]);
    non_uniform(&with_spins);
    let no_spins = render(dir, "no_spins.png", &["afm.inp", "--no-spins"]);
    assert_ne!(with_spins.pixels, no_spins.pixels);
    let hide_fixed = render(dir, "hide_fixed.png", &["afm.inp", "--hide-fixed"]);
    assert_eq!(with_spins.pixels, hide_fixed.pixels);
}

#[test]
fn renders_gjf_parenthesized_units_and_deduplicated_hexagonal_cif() {
    let temp = TempDir::new();
    let dir = temp.path();
    fs::write(
        dir.join("paren.gjf"),
        "%chk=a\n# hf/3-21g Units(AU)\n\ntitle\n\n0 1\nH 0 0 0\nH 0 0 1.4\n\n",
    )
    .unwrap();
    fs::write(
        dir.join("eq.gjf"),
        "%chk=a\n# hf/3-21g Units=AU\n\ntitle\n\n0 1\nH 0 0 0\nH 0 0 1.4\n\n",
    )
    .unwrap();
    let paren = render(dir, "paren.png", &["paren.gjf"]);
    let eq = render(dir, "eq.png", &["eq.gjf"]);
    non_uniform(&paren);
    assert_eq!(
        fs::read(dir.join("paren.png")).unwrap(),
        fs::read(dir.join("eq.png")).unwrap()
    );
    assert_eq!(paren.pixels, eq.pixels);

    fs::write(dir.join("bad_geom.gjf"), "# opt Geom(Check)\n\nt\n\n0 1\nH 0 0 0\n\n").unwrap();
    failed(run(dir, "bad.png", &["bad_geom.gjf"]), "requires explicit Cartesian geometry");
    assert!(!dir.join("bad.png").exists());

    fs::write(dir.join("empty_units.gjf"), "# opt Units()\n\nt\n\n0 1\nH 0 0 0\n\n").unwrap();
    failed(run(dir, "bad.png", &["empty_units.gjf"]), "empty GJF Units");
    assert!(!dir.join("bad.png").exists());

    fs::write(
        dir.join("hex_sym.cif"),
        "\
data_test
_cell_length_a 3.0
_cell_length_b 3.0
_cell_length_c 5.0
_cell_angle_alpha 90
_cell_angle_beta 90
_cell_angle_gamma 120
loop_
_space_group_symop_operation_xyz
'x,y,z'
'-y,x-y,z'
'-x+y,-x,z'
loop_
_atom_site_label
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
Ga1 0.3333 0.6667 0.25
",
    )
    .unwrap();
    fs::write(
        dir.join("hex_p1.cif"),
        "\
data_test
_cell_length_a 3.0
_cell_length_b 3.0
_cell_length_c 5.0
_cell_angle_alpha 90
_cell_angle_beta 90
_cell_angle_gamma 120
_space_group_IT_number 1
loop_
_atom_site_label
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
Ga1 0.3333 0.6667 0.25
",
    )
    .unwrap();
    let hex_sym = render(dir, "hex_sym.png", &["hex_sym.cif"]);
    let hex_p1 = render(dir, "hex_p1.png", &["hex_p1.cif"]);
    non_uniform(&hex_sym);
    assert_eq!(hex_sym.pixels, hex_p1.pixels);
}

#[test]
fn periodic_cube_alignment_wraps_default_render_without_boundary() {
    let temp = TempDir::new();
    let dir = temp.path();
    let cube = include_str!("fixtures/cp2kkit-diff-angstrom.cube");
    fs::write(dir.join("field.cube"), cube).unwrap();
    fs::write(
        dir.join("matching.xyz"),
        "1\nProperties=species:S:1:pos:R:3\nH 0.25 0.5 0.75\n",
    )
    .unwrap();
    fs::write(
        dir.join("shifted.xyz"),
        "1\nProperties=species:S:1:pos:R:3\nH 10.25 0.5 0.75\n",
    )
    .unwrap();
    fs::write(
        dir.join("cell.extxyz"),
        "1\nLattice=\"2 0 0 0 2 0 0 0 2\" pbc=\"T T T\" Properties=species:S:1:pos:R:3\nH 0 0 0\n",
    )
    .unwrap();

    let matching = render(
        dir,
        "matching.png",
        &["matching.xyz", "--cell", "cell.extxyz", "--cube", "field.cube"],
    );
    let shifted = render(
        dir,
        "shifted.png",
        &["shifted.xyz", "--cell", "cell.extxyz", "--cube", "field.cube"],
    );
    assert_eq!(matching.pixels, shifted.pixels);
}

#[test]
fn periodic_cube_preserves_cross_boundary_bond_with_or_without_iso() {
    let temp = TempDir::new();
    let dir = temp.path();
    let header = "2\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T T\"\n";
    fs::write(dir.join("pair.extxyz"), format!("{header}H 0.25 1 1\nH -0.45 1 1\n")).unwrap();
    fs::write(dir.join("shifted.extxyz"), format!("{header}H 4.25 1 1\nH 3.55 1 1\n")).unwrap();
    fs::write(dir.join("periodic.cube"), "Hydrogen pair\nAngstrom units\n2 0 0 0\n\
        -2 2 0 0\n-2 0 2 0\n-2 0 0 2\n1 1 0.25 1 1\n1 1 3.55 1 1\n0 0 1 1 0 0 1 1\n").unwrap();

    let view = ["--view-axis", "z", "--no-cell"];
    let cube = ["--cube", "periodic.cube", "--iso", "0.75"];
    let no_bond = ["--no-bond", "H-H"];
    let draw_pair = |name: &str, structure: &str, extra: &[&str]| {
        render(dir, name, &[&[structure][..], &view, extra].concat())
    };
    let raw = draw_pair("raw.png", "pair.extxyz", &[]);
    let hidden = draw_pair("hidden.png", "pair.extxyz", &[&cube[..], &["--no-iso"]].concat());
    let raw_unbonded = draw_pair("raw-unbonded.png", "pair.extxyz", &no_bond);
    assert_eq!(raw.pixels, hidden.pixels);
    assert_ne!(raw.pixels, raw_unbonded.pixels);

    let visible = draw_pair("visible.png", "pair.extxyz", &cube);
    let visible_unbonded = draw_pair(
        "visible-unbonded.png", "pair.extxyz", &[&cube[..], &no_bond].concat(),
    );
    let shifted = draw_pair("shifted.png", "shifted.extxyz", &cube);
    assert_ne!(visible.pixels, visible_unbonded.pixels);
    assert_eq!(visible.pixels, shifted.pixels);
}

#[test]
fn sheared_periodic_cube_renders_short_bonds_without_capping() {
    let temp = TempDir::new();
    let dir = temp.path();
    fs::write(dir.join("iron.extxyz"), "1\nLattice=\"2.5 0 0 25 2.5 0 0 0 6\" pbc=\"T T T\"\nFe 0 0 0\n").unwrap();
    fs::write(dir.join("iron.cube"), "Iron cell\nAngstrom units\n1 0 0 0\n\
        -2 1.25 0 0\n-2 12.5 1.25 0\n-2 0 0 3\n26 26 0 0 0\n0 0 0 0 0 0 0 0\n").unwrap();
    // Looking along a hides its self-image bond end-on; the [-10, 1, 0]
    // direction remains visible. The constant grid contributes no triangles.
    let args = ["iron.extxyz", "--cube", "iron.cube", "--iso", "0.5", "--view-axis", "x", "--no-cell"];
    let output = run(dir, "bonded.png", &args);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("bond display was capped"), "{stderr}");
    succeeded(output);
    let bonded = decode(&fs::read(dir.join("bonded.png")).unwrap());
    let unbonded = render(dir, "unbonded.png", &[&args[..], &["--no-bond", "Fe-Fe"]].concat());
    assert_ne!(bonded.pixels, unbonded.pixels);
}

#[test]
fn strongly_sheared_periodic_cube_accepts_small_coordinate_offsets() {
    let temp = TempDir::new();
    let dir = temp.path();
    let header = "1\nLattice=\"2.5 0 0 625 2.5 0 0 0 6\" pbc=\"T T T\"\n";
    fs::write(dir.join("hydrogen.extxyz"), format!(
        "{header}H 0.25 0.506 0.75\n{header}H 625.25 3.006 0.75\n"
    )).unwrap();
    fs::write(dir.join("field.cube"), "Sheared cell\nAngstrom units\n1 0 0 0\n\
        -2 1.25 0 0\n-2 312.5 1.25 0\n-2 0 0 3\n1 0 0.25 0.5 0.75\n0 0 0 0 0 0 0 0\n").unwrap();
    for frame in ["1", "2"] {
        non_uniform(&render(dir, &format!("frame{frame}.png"), &[
            "hydrogen.extxyz", "--frame", frame, "--cube", "field.cube", "--iso", "0.5", "--no-cell",
        ]));
    }
}

#[test]
fn extremely_sheared_periodic_cube_caps_bond_segments_and_still_exports() {
    let temp = TempDir::new();
    let dir = temp.path();
    fs::write(dir.join("iron.extxyz"), "1\nLattice=\"2.5 0 0 25000 2.5 0 0 0 6\" pbc=\"T T T\"\nFe 0 0 0\n").unwrap();
    fs::write(dir.join("iron.cube"), "Iron cell\nAngstrom units\n1 0 0 0\n\
        -2 1.25 0 0\n-2 12500 1.25 0\n-2 0 0 3\n26 26 0 0 0\n0 0 0 0 0 0 0 0\n").unwrap();
    let args = ["iron.extxyz", "--cube", "iron.cube", "--iso", "0.5", "--view-axis", "x", "--no-cell"];
    let output = run(dir, "capped.png", &args);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Warning: bond display was capped"), "{stderr}");
    succeeded(output);
    let image = decode(&fs::read(dir.join("capped.png")).unwrap());
    assert_eq!((image.width, image.height), SIZE);
    non_uniform(&image);

    for mode in ["atoms", "space"] {
        let out = run(dir, &format!("{mode}.png"), &[&args[..], &["--mode", mode]].concat());
        let mode_stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!mode_stderr.contains("bond display was capped"), "{mode}: {mode_stderr}");
        succeeded(out);
    }
}

#[test]
fn dense_periodic_and_raw_bond_search_skips_when_hidden_and_caps_when_drawn() {
    let temp = TempDir::new();
    let dir = temp.path();
    let mut xyz = String::from("1000\nLattice=\"7.5 0 0 0 7.5 0 0 0 7.5\" pbc=\"T T T\"\n");
    let mut cube = String::from("Dense hydrogen lattice\nAngstrom units\n1000 0 0 0\n\
        -2 3.75 0 0\n-2 0 3.75 0\n-2 0 0 3.75\n");
    for x in 0..10 {
        for y in 0..10 {
            for z in 0..10 {
                let [x, y, z] = [x, y, z].map(|i| f64::from(i) * 0.75);
                writeln!(xyz, "H {x} {y} {z}").unwrap();
                writeln!(cube, "1 1 {x} {y} {z}").unwrap();
            }
        }
    }
    cube.push_str("0 0 0 0 0 0 0 0\n");
    fs::write(dir.join("dense.extxyz"), xyz).unwrap();
    fs::write(dir.join("dense.cube"), cube).unwrap();

    // Keep rasterization cheap while still exercising the full bond search.
    let args = [
        "dense.extxyz", "--cube", "dense.cube", "--iso", "0.5",
        "--bond-pair", "H-H=0.4:10", "--no-cell", "--zoom", "0.1",
    ];
    for (name, extra, expect_warning) in [
        ("periodic-atoms.png", &["--mode", "atoms"][..], false),
        ("periodic-space.png", &["--mode", "space"][..], false),
        ("periodic-ball.png", &["--mode", "ball"][..], true),
        ("raw-ball.png", &["--no-iso", "--mode", "ball"][..], true),
        ("raw-atoms.png", &["--no-iso", "--mode", "atoms"][..], false),
    ] {
        let output = run(dir, name, &[&args[..], extra].concat());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(stderr.contains("Warning: bond display was capped"), expect_warning, "{name}: {stderr}");
        succeeded(output);
    }
}

#[test]
fn vibrating_periodic_bond_truncation_matches_rendered_phase_and_mode() {
    let temp = TempDir::new();
    let dir = temp.path();
    fs::write(dir.join("vib.json"), r#"{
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
    }"#).unwrap();
    fs::write(dir.join("vib.cube"), "Sheared vib\nAngstrom units\n2 0 0 0\n\
        -2 1.25 0 0\n-2 1250 1.25 0\n-2 0 0 3\n1 1 0.25 1 1\n1 1 2.05 1 1\n0 0 0 0 0 0 0 0\n").unwrap();

    for (name, extra, expect_warning) in [
        ("phase0.png", &["--phase", "0", "--mode", "ball"][..], false),
        ("phase90.png", &["--phase", "90", "--mode", "ball"][..], true),
        ("phase90_atoms.png", &["--phase", "90", "--mode", "atoms"][..], false),
    ] {
        let output = run(dir, name, &[&["vib.json", "--cube", "vib.cube", "--no-cell"][..], extra].concat());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(stderr.contains("Warning: bond display was capped"), expect_warning, "{name}: {stderr}");
        succeeded(output);
    }
}

#[test]
fn small_export_fits_large_span_and_honors_zoom_below_4_px_per_angstrom() {
    let temp = TempDir::new();
    let dir = temp.path();
    let mut cube = String::from(
        "Wide span plane\nAngstrom units\n1 42 -2 -1\n\
         -5 1 0 0\n-5 0 1 0\n-2 0 0 1\n8 8 0 0 0\n",
    );
    cube.push_str(&"0 1\n".repeat(25));
    fs::write(dir.join("wide.cube"), cube).unwrap();

    let run_small = |name: &str, extra: &[&str]| -> Image {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_cp2kkit-viewer"));
        cmd.current_dir(dir)
            .env("DISPLAY", "")
            .args([
                "wide.cube",
                "--render-png",
                name,
                "--width",
                "128",
                "--height",
                "96",
                "--no-axes",
                "--transparent",
                "--iso",
                "0.5",
                "--iso-style",
                "smooth",
                "--iso-opacity",
                "0.5",
            ])
            .args(extra);
        succeeded(cmd.output().expect("launch headless viewer"));
        decode(&fs::read(dir.join(name)).unwrap())
    };
    let lit_pixels = |image: &Image| {
        image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 0)
            .count()
    };

    let fit = run_small("fit.png", &[]);
    let fit_lit = lit_pixels(&fit);
    assert!(fit_lit > 0, "small export of wide scene produced blank image");

    let zoomed_out = run_small("zoomed_out.png", &["--zoom", "0.5"]);
    let zoom_lit = lit_pixels(&zoomed_out);
    assert!(zoom_lit > 0 && zoom_lit < fit_lit);
}

#[test]
fn headless_export_allows_exact_triangle_cap_and_refuses_overflow() {
    let temp = TempDir::new();
    let dir = temp.path();
    let write_planar_cube = |name: &str, nx: usize, ny: usize| {
        let mut cube = format!(
            "Planar cap\nAngstrom units\n1 0 0 0\n\
             -{nx} 1 0 0\n-{ny} 0 1 0\n-2 0 0 1\n8 8 0 0 0\n"
        );
        let row = "0 1 ".repeat(ny);
        for _ in 0..nx {
            writeln!(cube, "{row}").unwrap();
        }
        fs::write(dir.join(name), cube).unwrap();
    };

    write_planar_cube("exact.cube", 201, 151);
    non_uniform(&render(dir, "exact.png", &["exact.cube", "--iso", "0.5"]));

    write_planar_cube("over.cube", 202, 151);
    failed(
        run(dir, "over.png", &["over.cube", "--iso", "0.5"]),
        "isosurface was truncated at the 240000-triangle limit",
    );
    assert!(!dir.join("over.png").exists());
}
