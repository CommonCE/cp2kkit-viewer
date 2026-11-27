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
    let mut cube = String::from("Synthetic dipole\nSigned Gaussian lobes\n1 -6 -6 -6\n\
        -25 0.5 0 0\n-25 0 0.5 0\n-25 0 0 0.5\n8 8 0 0 0\n");
    for i in 0..25 {
        let x = i as f64 * 0.5 - 6.0;
        for j in 0..25 {
            let y = j as f64 * 0.5 - 6.0;
            for k in 0..25 {
                let z = k as f64 * 0.5 - 6.0;
                let lobes = |dx: f64| (-(dx * dx + y * y + z * z)).exp();
                let value = 0.08 * (lobes(x + 2.5) - lobes(x - 2.5));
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
    let base = ["dipole.cube", "--view-axis", "z", "--no-cell", "--zoom", "0.22", "--iso", "0.025",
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
        assert!(alpha.pixels.chunks_exact(4).filter(|p| p[3] == 0).all(|p| p == &[0; 4]));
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
        let alphas: Vec<_> = alpha.pixels.chunks_exact(4).map(|p| p[3]).collect();
        if let Some(light) = &light_alpha {
            assert_eq!(&alphas, light, "theme must not affect coverage");
        } else {
            light_alpha = Some(alphas);
        }
    }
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
