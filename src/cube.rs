use crate::elements;
use crate::scene::{Atom, BOHR_TO_ANGSTROM, Boundary, Frame, Point, Scene};
use std::fs;
use std::path::Path;

pub const MAX_ISO_TRIANGLES: usize = 240_000;
// Base Cartesian tolerance in Å, with allowance for accumulated F12.6 Bohr step rounding.
const GRID_MATCH_ATOL: f32 = 1e-4;
const STEP_ROUNDING_ATOL_PER_VOXEL: f64 = 5e-7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LengthUnit {
    Bohr,
    Angstrom,
}

impl LengthUnit {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "bohr" => Ok(Self::Bohr),
            "angstrom" => Ok(Self::Angstrom),
            _ => Err(format!("invalid CUBE length unit {value:?} (expected bohr or angstrom)")),
        }
    }

    fn to_angstrom(self) -> f32 {
        match self {
            Self::Bohr => BOHR_TO_ANGSTROM,
            Self::Angstrom => 1.0,
        }
    }
}

pub const DEFAULT_ISO_OPACITY: f32 = 0.62;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IsoSign {
    Positive,
    Both,
    Negative,
}

impl IsoSign {
    pub fn label(self) -> &'static str {
        match self {
            Self::Positive => "+",
            Self::Both => "+/-",
            Self::Negative => "-",
        }
    }

    pub fn parse(spec: &str) -> Result<Self, String> {
        match spec.trim().to_ascii_lowercase().as_str() {
            "pos" | "positive" | "+" => Ok(Self::Positive),
            "both" | "+/-" | "signed" => Ok(Self::Both),
            "neg" | "negative" | "-" => Ok(Self::Negative),
            _ => Err(format!(
                "invalid --iso-sign {spec:?} (expected pos, both, or neg)"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IsoStyle {
    Smooth,
    Solid,
    Wireframe,
}

impl IsoStyle {
    pub fn parse(spec: &str) -> Result<Self, String> {
        match spec.to_ascii_lowercase().as_str() {
            "smooth" => Ok(Self::Smooth),
            "solid" => Ok(Self::Solid),
            "wireframe" => Ok(Self::Wireframe),
            _ => Err("invalid --iso-style (expected smooth, solid, or wireframe)".into()),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Smooth => Self::Solid,
            Self::Solid => Self::Wireframe,
            Self::Wireframe => Self::Smooth,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Smooth => "Smooth",
            Self::Solid => "Solid",
            Self::Wireframe => "Wireframe",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IsoPalette {
    #[default]
    Vesta,
    MoRb,
    MoGp,
}

impl IsoPalette {
    pub fn parse(spec: &str) -> Result<Self, String> {
        match spec.to_ascii_lowercase().as_str() {
            "vesta" => Ok(Self::Vesta),
            "mo-rb" => Ok(Self::MoRb),
            "mo-gp" => Ok(Self::MoGp),
            _ => Err("invalid --iso-palette (expected vesta, mo-rb, or mo-gp)".into()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ColorRange {
    #[default]
    Auto,
    Explicit(f32, f32),
    Symmetric,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMap {
    Rainbow,
    Rwb,
    Coolwarm,
    Viridis,
    Plasma,
    Inferno,
}

impl ColorMap {
    pub fn next(self) -> Self {
        match self {
            Self::Rainbow => Self::Rwb,
            Self::Rwb => Self::Coolwarm,
            Self::Coolwarm => Self::Viridis,
            Self::Viridis => Self::Plasma,
            Self::Plasma => Self::Inferno,
            Self::Inferno => Self::Rainbow,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rainbow => "Rainbow",
            Self::Rwb => "RWB",
            Self::Coolwarm => "Coolwarm",
            Self::Viridis => "Viridis",
            Self::Plasma => "Plasma",
            Self::Inferno => "Inferno",
        }
    }

    pub fn parse(spec: &str) -> Result<Self, String> {
        match spec.trim().to_ascii_lowercase().as_str() {
            "rainbow" | "rgb" | "vesta" => Ok(Self::Rainbow),
            "rwb" | "bwr" | "rdbu" => Ok(Self::Rwb),
            "coolwarm" => Ok(Self::Coolwarm),
            "viridis" => Ok(Self::Viridis),
            "plasma" => Ok(Self::Plasma),
            "inferno" => Ok(Self::Inferno),
            _ => Err(format!(
                "invalid --colormap {spec:?} (expected rainbow, rwb, coolwarm, viridis, plasma, or inferno)"
            )),
        }
    }

    /// Evaluates the colormap at `t in [0.0, 1.0]`.
    #[inline]
    pub fn sample(self, t: f32) -> [u8; 3] {
        let stops: &[[f32; 3]] = match self {
            Self::Rainbow => &[
                [232.0, 42.0, 36.0],  // Red
                [248.0, 224.0, 38.0], // Yellow
                [46.0, 204.0, 113.0], // Green
                [36.0, 202.0, 240.0], // Cyan
                [32.0, 92.0, 232.0],  // Blue
            ],
            Self::Rwb => &[
                [214.0, 36.0, 42.0],  // Deep Red (negative)
                [244.0, 146.0, 134.0],
                [248.0, 248.0, 250.0], // Clean White (neutral)
                [132.0, 174.0, 244.0],
                [30.0, 84.0, 218.0],  // Deep Blue (positive)
            ],
            Self::Coolwarm => &[
                [180.0, 4.0, 38.0],   // Moreland warm red
                [231.0, 116.0, 91.0],
                [226.0, 226.0, 228.0], // Neutral silver-white
                [122.0, 159.0, 248.0],
                [59.0, 76.0, 192.0],  // Moreland cool blue
            ],
            Self::Viridis => &[
                [68.0, 1.0, 84.0],
                [59.0, 82.0, 139.0],
                [33.0, 145.0, 140.0],
                [94.0, 201.0, 98.0],
                [253.0, 231.0, 37.0],
            ],
            Self::Plasma => &[
                [13.0, 8.0, 135.0],
                [126.0, 3.0, 168.0],
                [204.0, 71.0, 120.0],
                [248.0, 149.0, 64.0],
                [240.0, 249.0, 33.0],
            ],
            Self::Inferno => &[
                [10.0, 7.0, 32.0],
                [106.0, 23.0, 110.0],
                [187.0, 55.0, 84.0],
                [249.0, 142.0, 9.0],
                [252.0, 255.0, 164.0],
            ],
        };
        let n = stops.len() - 1;
        let u = t.clamp(0.0, 1.0) * n as f32;
        let idx = (u.floor() as usize).min(n - 1);
        let frac = u - idx as f32;
        let a = stops[idx];
        let b = stops[idx + 1];
        [
            (a[0] + (b[0] - a[0]) * frac).round().clamp(0.0, 255.0) as u8,
            (a[1] + (b[1] - a[1]) * frac).round().clamp(0.0, 255.0) as u8,
            (a[2] + (b[2] - a[2]) * frac).round().clamp(0.0, 255.0) as u8,
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IsoSettings {
    pub visible: bool,
    pub value: f32,
    pub sign: IsoSign,
    pub style: IsoStyle,
    pub opacity: f32,
    pub flip_color_sign: bool,
    pub colormap: ColorMap,
    pub color_range: ColorRange,
    pub palette: IsoPalette,
}

#[derive(Clone, Debug)]
pub struct CubeGrid {
    pub origin: Point,
    pub dims: [usize; 3],
    pub step: [Point; 3],
    pub periodic: bool,
    pub reference_atoms: Vec<Atom>,
    pub values: Vec<f32>,
    pub min_val: f32,
    pub max_val: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct IsoTriangle {
    pub p: [Point; 3],
    pub n: [Point; 3],
    pub positive: bool,
    pub color_val: [f32; 3],
}

#[derive(Clone, Debug, Default)]
pub struct IsoMesh {
    pub triangles: Vec<IsoTriangle>,
    pub truncated: bool,
    pub has_color_map: bool,
    pub color_min: f32,
    pub color_max: f32,
    pub custom_color_range: bool,
    pub palette: IsoPalette,
}

impl CubeGrid {
    pub fn same_sampling_grid(&self, other: &Self) -> bool {
        let span = self.dims[0]
            .saturating_add(self.dims[1])
            .saturating_add(self.dims[2])
            .saturating_sub(3);
        let tolerance = f64::from(GRID_MATCH_ATOL).max(span as f64 * STEP_ROUNDING_ATOL_PER_VOXEL);
        self.dims == other.dims
            && (0..3).all(|component| {
                let origin_error = (f64::from(self.origin[component])
                    - f64::from(other.origin[component]))
                .abs();
                let step_error: f64 = (0..3)
                    .map(|axis| {
                        self.dims[axis].saturating_sub(1) as f64
                            * (f64::from(self.step[axis][component])
                                - f64::from(other.step[axis][component]))
                            .abs()
                    })
                    .sum();
                origin_error + step_error <= tolerance
            })
    }

    pub fn matches_periodic_cell(&self, cell: &[Point; 3]) -> bool {
        self.origin.iter().all(|v| v.abs() <= GRID_MATCH_ATOL)
            && (0..3).all(|axis| {
                let n = self.dims[axis] as f64;
                let tolerance = f64::from(GRID_MATCH_ATOL).max(n * STEP_ROUNDING_ATOL_PER_VOXEL);
                (0..3).all(|j| {
                    (n * f64::from(self.step[axis][j]) - f64::from(cell[axis][j])).abs() <= tolerance
                })
            })
    }

    pub fn abs_max(&self) -> f32 {
        self.min_val.abs().max(self.max_val.abs())
    }

    pub fn is_signed(&self) -> bool {
        self.min_val < -0.01 * self.max_val.abs() && self.max_val > 0.0
    }

    /// Generates 8 clean 1-2-5 scientific preset levels tailored to this grid's dynamic range.
    pub fn suggested_presets(&self) -> [f32; 8] {
        let abs_max = self.abs_max();
        if !abs_max.is_finite() || abs_max <= 1e-12 {
            return [0.0005, 0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1];
        }
        // Build a ladder of clean 1, 2, 5 * 10^k values up to ~0.75 * abs_max
        let max_exp = abs_max.log10().floor() as i32;
        let mut ladder: Vec<f32> = Vec::with_capacity(24);
        for exp in (max_exp - 4)..=(max_exp + 1) {
            let base = 10.0_f32.powi(exp);
            for &m in &[1.0_f32, 2.0, 5.0] {
                let v = m * base;
                if v.is_finite() && v > 0.0 && v <= abs_max * 0.85 {
                    ladder.push(v);
                }
            }
        }
        if ladder.len() >= 8 {
            let start = ladder.len() - 8;
            std::array::from_fn(|i| ladder[start + i])
        } else {
            // Fallback proportional ladder
            let fracs = [0.02_f32, 0.05, 0.10, 0.15, 0.25, 0.40, 0.60, 0.80];
            std::array::from_fn(|i| abs_max * fracs[i])
        }
    }

    pub fn default_iso_settings(&self) -> IsoSettings {
        let signed = self.is_signed();
        let abs_max = self.abs_max();
        let presets = self.suggested_presets();
        // VESTA-like sweet spot: ~10% of peak for signed difference/spin fields, ~6% for total density
        let target = if signed {
            abs_max * 0.10
        } else {
            self.max_val * 0.06
        }
        .max(1e-7);
        let value = presets
            .iter()
            .copied()
            .min_by(|a, b| (a.ln() - target.ln()).abs().total_cmp(&(b.ln() - target.ln()).abs()))
            .unwrap_or_else(|| if abs_max > 0.0 { abs_max * 0.15 } else { 0.005 });

        IsoSettings {
            visible: true,
            value,
            sign: if signed {
                IsoSign::Both
            } else if self.max_val <= 0.0 && self.min_val < 0.0 {
                IsoSign::Negative
            } else {
                IsoSign::Positive
            },
            style: IsoStyle::Smooth,
            opacity: DEFAULT_ISO_OPACITY,
            flip_color_sign: false,
            colormap: ColorMap::Rainbow,
            color_range: ColorRange::Auto,
            palette: IsoPalette::Vesta,
        }
    }

    #[inline]
    fn idx(&self, ix: usize, iy: usize, iz: usize) -> usize {
        (ix * self.dims[1] + iy) * self.dims[2] + iz
    }

    #[inline]
    fn sample(&self, ix: isize, iy: isize, iz: isize) -> f32 {
        self.sample_on_grid(ix, iy, iz, self.periodic)
    }

    #[inline]
    fn sample_on_grid(&self, ix: isize, iy: isize, iz: isize, periodic: bool) -> f32 {
        let [nx, ny, nz] = self.dims;
        let (x, y, z) = if periodic {
            (
                ix.rem_euclid(nx as isize) as usize,
                iy.rem_euclid(ny as isize) as usize,
                iz.rem_euclid(nz as isize) as usize,
            )
        } else {
            (
                ix.clamp(0, nx as isize - 1) as usize,
                iy.clamp(0, ny as isize - 1) as usize,
                iz.clamp(0, nz as isize - 1) as usize,
            )
        };
        self.values[self.idx(x, y, z)]
    }

    #[inline]
    fn world_pos(&self, ix: f32, iy: f32, iz: f32) -> Point {
        [
            self.origin[0] + ix * self.step[0][0] + iy * self.step[1][0] + iz * self.step[2][0],
            self.origin[1] + ix * self.step[0][1] + iy * self.step[1][1] + iz * self.step[2][1],
            self.origin[2] + ix * self.step[0][2] + iy * self.step[1][2] + iz * self.step[2][2],
        ]
    }

    /// Computes `inverse(M^T)` where columns of `M` are `self.step[0..3]`.
    fn inv_transpose_step(&self) -> Option<[Point; 3]> {
        // M^T has rows step[0], step[1], step[2]
        let a = self.step[0];
        let b = self.step[1];
        let c = self.step[2];
        let det = a[0] * (b[1] * c[2] - b[2] * c[1])
            - a[1] * (b[0] * c[2] - b[2] * c[0])
            + a[2] * (b[0] * c[1] - b[1] * c[0]);
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let inv_det = 1.0 / det;
        Some([
            [
                (b[1] * c[2] - b[2] * c[1]) * inv_det,
                (a[2] * c[1] - a[1] * c[2]) * inv_det,
                (a[1] * b[2] - a[2] * b[1]) * inv_det,
            ],
            [
                (b[2] * c[0] - b[0] * c[2]) * inv_det,
                (a[0] * c[2] - a[2] * c[0]) * inv_det,
                (a[2] * b[0] - a[0] * b[2]) * inv_det,
            ],
            [
                (b[0] * c[1] - b[1] * c[0]) * inv_det,
                (a[1] * c[0] - a[0] * c[1]) * inv_det,
                (a[0] * b[1] - a[1] * b[0]) * inv_det,
            ],
        ])
    }

    #[inline]
    fn gradient_world(
        &self,
        ix: isize,
        iy: isize,
        iz: isize,
        stride: isize,
        inv_t: &[Point; 3],
    ) -> Point {
        let gx = (self.sample(ix + stride, iy, iz) - self.sample(ix - stride, iy, iz))
            / (2.0 * stride as f32);
        let gy = (self.sample(ix, iy + stride, iz) - self.sample(ix, iy - stride, iz))
            / (2.0 * stride as f32);
        let gz = (self.sample(ix, iy, iz + stride) - self.sample(ix, iy, iz - stride))
            / (2.0 * stride as f32);
        [
            inv_t[0][0] * gx + inv_t[0][1] * gy + inv_t[0][2] * gz,
            inv_t[1][0] * gx + inv_t[1][1] * gy + inv_t[1][2] * gz,
            inv_t[2][0] * gx + inv_t[2][1] * gy + inv_t[2][2] * gz,
        ]
    }

    /// Computes `M^{-1}` (transpose of `inv_transpose_step`), mapping world offset `(p - origin)`
    /// into continuous voxel coordinates `(fx, fy, fz)`.
    fn inv_step(&self) -> Option<[Point; 3]> {
        let it = self.inv_transpose_step()?;
        Some([
            [it[0][0], it[1][0], it[2][0]],
            [it[0][1], it[1][1], it[2][1]],
            [it[0][2], it[1][2], it[2][2]],
        ])
    }

    #[inline]
    fn sample_trilinear_world(&self, p: Point, grid: &Self, inv_m: &[Point; 3]) -> f32 {
        let dx = p[0] - grid.origin[0];
        let dy = p[1] - grid.origin[1];
        let dz = p[2] - grid.origin[2];
        let fx = inv_m[0][0] * dx + inv_m[0][1] * dy + inv_m[0][2] * dz;
        let fy = inv_m[1][0] * dx + inv_m[1][1] * dy + inv_m[1][2] * dz;
        let fz = inv_m[2][0] * dx + inv_m[2][1] * dy + inv_m[2][2] * dz;
        let ix = fx.floor() as isize;
        let iy = fy.floor() as isize;
        let iz = fz.floor() as isize;
        let tx = (fx - ix as f32).clamp(0.0, 1.0);
        let ty = (fy - iy as f32).clamp(0.0, 1.0);
        let tz = (fz - iz as f32).clamp(0.0, 1.0);
        // Both fields share voxel indices after their physical grids are matched.
        let sample = |x, y, z| self.sample_on_grid(x, y, z, grid.periodic);
        let c000 = sample(ix, iy, iz);
        let c100 = sample(ix + 1, iy, iz);
        let c010 = sample(ix, iy + 1, iz);
        let c110 = sample(ix + 1, iy + 1, iz);
        let c001 = sample(ix, iy, iz + 1);
        let c101 = sample(ix + 1, iy, iz + 1);
        let c011 = sample(ix, iy + 1, iz + 1);
        let c111 = sample(ix + 1, iy + 1, iz + 1);
        let c00 = c000 + (c100 - c000) * tx;
        let c10 = c010 + (c110 - c010) * tx;
        let c01 = c001 + (c101 - c001) * tx;
        let c11 = c011 + (c111 - c011) * tx;
        let c0 = c00 + (c10 - c00) * ty;
        let c1 = c01 + (c11 - c01) * ty;
        c0 + (c1 - c0) * tz
    }

    /// Extracts smooth Marching-Tetrahedra isosurface triangles for the requested settings,
    /// optional periodic fractional boundary, and optional second CUBE field for color mapping.
    pub fn extract_isosurface(
        &self,
        settings: IsoSettings,
        boundary: Option<Boundary>,
        color_cube: Option<&CubeGrid>,
    ) -> IsoMesh {
        if !settings.visible || !settings.value.is_finite() || settings.value <= 0.0 {
            return IsoMesh::default();
        }
        let Some(inv_t) = self.inv_transpose_step() else {
            return IsoMesh::default();
        };

        let want_pos =
            matches!(settings.sign, IsoSign::Positive | IsoSign::Both) && self.max_val >= settings.value;
        let want_neg =
            matches!(settings.sign, IsoSign::Negative | IsoSign::Both) && self.min_val <= -settings.value;
        if !want_pos && !want_neg {
            return IsoMesh::default();
        }

        let [nx, ny, nz] = self.dims;
        if nx < 2 || ny < 2 || nz < 2 {
            return IsoMesh::default();
        }

        // Determine voxel index bounds (wrapping periodically when boundary is active on periodic cubes)
        let (x_lo, x_hi, y_lo, y_hi, z_lo, z_hi) = if self.periodic
            && let Some(b) = boundary
        {
            (
                (b.min[0] * nx as f32).floor() as isize,
                (b.max[0] * nx as f32).ceil() as isize,
                (b.min[1] * ny as f32).floor() as isize,
                (b.max[1] * ny as f32).ceil() as isize,
                (b.min[2] * nz as f32).floor() as isize,
                (b.max[2] * nz as f32).ceil() as isize,
            )
        } else if self.periodic {
            (0, nx as isize, 0, ny as isize, 0, nz as isize)
        } else {
            (0, nx as isize - 1, 0, ny as isize - 1, 0, nz as isize - 1)
        };

        let span_x = (x_hi - x_lo).max(0) as usize;
        let span_y = (y_hi - y_lo).max(0) as usize;
        let span_z = (z_hi - z_lo).max(0) as usize;
        let total_cells = span_x.saturating_mul(span_y).saturating_mul(span_z);
        if total_cells == 0 {
            return IsoMesh::default();
        }

        // Keep extraction interactive on large 200^3 CP2K grids while keeping sharp detail.
        let stride: isize = if total_cells > 16_000_000 {
            3
        } else if total_cells > 4_000_000 {
            2
        } else {
            1
        };

        let mut triangles = Vec::new();
        let mut truncated = false;
        let iso = settings.value;

        let mut ix = x_lo;
        while ix < x_hi && !truncated {
            let ix1 = (ix + stride).min(x_hi);
            let mut iy = y_lo;
            while iy < y_hi && !truncated {
                let iy1 = (iy + stride).min(y_hi);
                let mut iz = z_lo;
                while iz < z_hi {
                    let iz1 = (iz + stride).min(z_hi);
                    let vals = [
                        self.sample(ix, iy, iz),
                        self.sample(ix1, iy, iz),
                        self.sample(ix, iy1, iz),
                        self.sample(ix1, iy1, iz),
                        self.sample(ix, iy, iz1),
                        self.sample(ix1, iy, iz1),
                        self.sample(ix, iy1, iz1),
                        self.sample(ix1, iy1, iz1),
                    ];

                    let mut vmin = vals[0];
                    let mut vmax = vals[0];
                    for &v in &vals[1..] {
                        if v < vmin {
                            vmin = v;
                        }
                        if v > vmax {
                            vmax = v;
                        }
                    }

                    let hit_pos = want_pos && vmin < iso && vmax >= iso;
                    let hit_neg = want_neg && vmin <= -iso && vmax > -iso;
                    if hit_pos || hit_neg {
                        let coords: [[isize; 3]; 8] = [
                            [ix, iy, iz],
                            [ix1, iy, iz],
                            [ix, iy1, iz],
                            [ix1, iy1, iz],
                            [ix, iy, iz1],
                            [ix1, iy, iz1],
                            [ix, iy1, iz1],
                            [ix1, iy1, iz1],
                        ];
                        let pos: [Point; 8] = std::array::from_fn(|c| {
                            self.world_pos(
                                coords[c][0] as f32,
                                coords[c][1] as f32,
                                coords[c][2] as f32,
                            )
                        });
                        let grads: [Point; 8] = std::array::from_fn(|c| {
                            self.gradient_world(
                                coords[c][0],
                                coords[c][1],
                                coords[c][2],
                                stride,
                                &inv_t,
                            )
                        });

                        if hit_pos {
                            extract_cube_tetrahedra(
                                &pos,
                                &grads,
                                &vals,
                                iso,
                                true,
                                &mut triangles,
                            );
                        }
                        if hit_neg {
                            extract_cube_tetrahedra(
                                &pos,
                                &grads,
                                &vals,
                                -iso,
                                false,
                                &mut triangles,
                            );
                        }
                        if triangles.len() > MAX_ISO_TRIANGLES {
                            triangles.truncate(MAX_ISO_TRIANGLES);
                            truncated = true;
                            break;
                        }
                    }
                    iz += stride;
                }
                iy += stride;
            }
            ix += stride;
        }

        let mut has_color_map = false;
        let mut color_min = 0.0_f32;
        let mut color_max = 0.0_f32;
        if let Some(cc) = color_cube
            && self.same_sampling_grid(cc)
            && !triangles.is_empty()
            && let Some(inv_m) = self.inv_step()
        {
            let sign_mul = if settings.flip_color_sign { -1.0_f32 } else { 1.0_f32 };
            let explicit = matches!(settings.color_range, ColorRange::Explicit(..));
            let mut samples = Vec::with_capacity(if explicit { 0 } else { triangles.len() * 3 });
            for tri in &mut triangles {
                for k in 0..3 {
                    let v = sign_mul * cc.sample_trilinear_world(tri.p[k], self, &inv_m);
                    tri.color_val[k] = v;
                    if v.is_finite() {
                        has_color_map = true;
                        if !explicit {
                            samples.push(v);
                        }
                    }
                }
            }
            if has_color_map {
                (color_min, color_max) = color_bounds(settings.color_range, &mut samples);
            }
        }

        IsoMesh {
            triangles,
            truncated,
            has_color_map,
            color_min,
            color_max,
            custom_color_range: settings.color_range != ColorRange::Auto,
            palette: settings.palette,
        }
    }
}

fn color_bounds(range: ColorRange, samples: &mut [f32]) -> (f32, f32) {
    if let ColorRange::Explicit(min, max) = range {
        return (min, max);
    }
    samples.sort_unstable_by(f32::total_cmp);
    let n = samples.len();
    let lo = samples[(n * 2) / 100];
    let hi = samples[((n - 1) * 98) / 100];
    if range == ColorRange::Symmetric {
        let mut bound = lo.abs().max(hi.abs());
        if bound == 0.0 {
            bound = samples[0].abs().max(samples[n - 1].abs());
            if bound == 0.0 {
                bound = 1e-6;
            }
        }
        (-bound, bound)
    } else {
        let (min, max) = if hi - lo > 1e-9 { (lo, hi) } else { (samples[0], samples[n - 1]) };
        (min, if (max - min).abs() < 1e-9 { min + 1e-6 } else { max })
    }
}

// Six Kuhn tetrahedra partitioning the unit cube along main diagonal 0 -> 7.
const TETRAHEDRA: [[usize; 4]; 6] = [
    [0, 1, 3, 7],
    [0, 5, 1, 7],
    [0, 3, 2, 7],
    [0, 2, 6, 7],
    [0, 4, 5, 7],
    [0, 6, 4, 7],
];

fn extract_cube_tetrahedra(
    pos: &[Point; 8],
    grads: &[Point; 8],
    vals: &[f32; 8],
    iso: f32,
    positive: bool,
    out: &mut Vec<IsoTriangle>,
) {
    // Outward normal points down the density gradient for positive lobes (-grad)
    // and up the density gradient for negative lobes (+grad).
    let n_sign = if positive { -1.0_f32 } else { 1.0_f32 };

    for tet in TETRAHEDRA {
        let mut inside = [0usize; 4];
        let mut outside = [0usize; 4];
        let mut n_in = 0usize;
        let mut n_out = 0usize;
        for &c in &tet {
            let is_in = if positive {
                vals[c] >= iso
            } else {
                vals[c] <= iso
            };
            if is_in {
                inside[n_in] = c;
                n_in += 1;
            } else {
                outside[n_out] = c;
                n_out += 1;
            }
        }

        match n_in {
            0 | 4 => {}
            1 => {
                let a = inside[0];
                let (p0, n0) = interp_edge(a, outside[0], pos, grads, vals, iso, n_sign);
                let (p1, n1) = interp_edge(a, outside[1], pos, grads, vals, iso, n_sign);
                let (p2, n2) = interp_edge(a, outside[2], pos, grads, vals, iso, n_sign);
                push_oriented_tri(p0, p1, p2, n0, n1, n2, positive, out);
            }
            3 => {
                let d = outside[0];
                let (p0, n0) = interp_edge(inside[0], d, pos, grads, vals, iso, n_sign);
                let (p1, n1) = interp_edge(inside[1], d, pos, grads, vals, iso, n_sign);
                let (p2, n2) = interp_edge(inside[2], d, pos, grads, vals, iso, n_sign);
                push_oriented_tri(p0, p1, p2, n0, n1, n2, positive, out);
            }
            2 => {
                let (a, b) = (inside[0], inside[1]);
                let (c, d) = (outside[0], outside[1]);
                let (pac, nac) = interp_edge(a, c, pos, grads, vals, iso, n_sign);
                let (pad, nad) = interp_edge(a, d, pos, grads, vals, iso, n_sign);
                let (pbd, nbd) = interp_edge(b, d, pos, grads, vals, iso, n_sign);
                let (pbc, nbc) = interp_edge(b, c, pos, grads, vals, iso, n_sign);
                push_oriented_tri(pac, pad, pbd, nac, nad, nbd, positive, out);
                push_oriented_tri(pac, pbd, pbc, nac, nbd, nbc, positive, out);
            }
            _ => unreachable!(),
        }
    }
}

#[inline]
fn interp_edge(
    a: usize,
    b: usize,
    pos: &[Point; 8],
    grads: &[Point; 8],
    vals: &[f32; 8],
    iso: f32,
    n_sign: f32,
) -> (Point, Point) {
    let va = vals[a];
    let vb = vals[b];
    let denom = vb - va;
    let t = if denom.abs() > 1e-12 {
        ((iso - va) / denom).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let p: Point = [
        pos[a][0] + t * (pos[b][0] - pos[a][0]),
        pos[a][1] + t * (pos[b][1] - pos[a][1]),
        pos[a][2] + t * (pos[b][2] - pos[a][2]),
    ];
    let g: Point = [
        n_sign * (grads[a][0] + t * (grads[b][0] - grads[a][0])),
        n_sign * (grads[a][1] + t * (grads[b][1] - grads[a][1])),
        n_sign * (grads[a][2] + t * (grads[b][2] - grads[a][2])),
    ];
    (p, normalize_or_zero(g))
}

#[inline]
fn push_oriented_tri(
    p0: Point,
    p1: Point,
    p2: Point,
    n0: Point,
    n1: Point,
    n2: Point,
    positive: bool,
    out: &mut Vec<IsoTriangle>,
) {
    let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
    let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
    let face_n = [
        e1[1] * e2[2] - e1[2] * e2[1],
        e1[2] * e2[0] - e1[0] * e2[2],
        e1[0] * e2[1] - e1[1] * e2[0],
    ];
    let face_len2 = face_n[0] * face_n[0] + face_n[1] * face_n[1] + face_n[2] * face_n[2];
    if face_len2 < 1e-14 {
        return;
    }
    let avg_n = [n0[0] + n1[0] + n2[0], n0[1] + n1[1] + n2[1], n0[2] + n1[2] + n2[2]];
    let avg_len2 = avg_n[0] * avg_n[0] + avg_n[1] * avg_n[1] + avg_n[2] * avg_n[2];
    if avg_len2 < 1e-10 {
        let inv = 1.0 / face_len2.sqrt();
        let fn_unit = [face_n[0] * inv, face_n[1] * inv, face_n[2] * inv];
        out.push(IsoTriangle {
            p: [p0, p1, p2],
            n: [fn_unit, fn_unit, fn_unit],
            positive,
            color_val: [0.0; 3],
        });
        return;
    }
    let dot = face_n[0] * avg_n[0] + face_n[1] * avg_n[1] + face_n[2] * avg_n[2];
    if dot >= 0.0 {
        out.push(IsoTriangle {
            p: [p0, p1, p2],
            n: [n0, n1, n2],
            positive,
            color_val: [0.0; 3],
        });
    } else {
        out.push(IsoTriangle {
            p: [p0, p2, p1],
            n: [n0, n2, n1],
            positive,
            color_val: [0.0; 3],
        });
    }
}

#[inline]
fn normalize_or_zero(v: Point) -> Point {
    let l2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if l2 > 1e-16 {
        let inv = 1.0 / l2.sqrt();
        [v[0] * inv, v[1] * inv, v[2] * inv]
    } else {
        [0.0, 0.0, 0.0]
    }
}

pub fn load_cube_file(path: &Path, length_unit: Option<LengthUnit>) -> Result<Scene, String> {
    let bytes =
        fs::read(path).map_err(|e| format!("failed to read CUBE file {}: {e}", path.display()))?;
    let title = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("cube")
        .to_string();
    parse_cube_bytes(&title, &bytes, length_unit)
}

pub fn load_cube_grid_only(path: &Path, length_unit: Option<LengthUnit>) -> Result<(Vec<Atom>, CubeGrid), String> {
    let scene = load_cube_file(path, length_unit)?;
    let cube = scene
        .cube
        .ok_or_else(|| format!("CUBE file {} contained no grid", path.display()))?;
    let atoms = scene
        .frames
        .into_iter()
        .next()
        .map(|f| f.atoms)
        .unwrap_or_default();
    Ok((atoms, cube))
}

pub fn parse_cube_bytes(title: &str, bytes: &[u8], length_unit: Option<LengthUnit>) -> Result<Scene, String> {
    let mut cursor = 0usize;
    let comment1 = read_line(bytes, &mut cursor)?
        .ok_or_else(|| "CUBE file is empty (missing comment line 1)".to_string())?;
    let comment2 = read_line(bytes, &mut cursor)?
        .ok_or_else(|| "CUBE file truncated (missing comment line 2)".to_string())?;
    let cp2k_header = comment1.trim() == "-Quickstep-";
    let declared_unit = if ["cp2kkit cube-diff ", "cp2kkit cube-mo ", "cp2kkit cube-esp "]
        .into_iter().any(|prefix| comment1.starts_with(prefix))
    {
        let unit = comment2.split_ascii_whitespace()
            .find_map(|token| token.strip_prefix("length_unit="))
            .ok_or_else(|| "cp2kkit CUBE header is missing length_unit".to_string())?;
        Some(LengthUnit::parse(unit.trim_end_matches(';'))?)
    } else if cp2k_header {
        Some(LengthUnit::Bohr)
    } else {
        None
    };

    let header3 = read_line(bytes, &mut cursor)?
        .ok_or_else(|| "CUBE file truncated (missing atom count and origin line)".to_string())?;
    let h3_toks: Vec<&str> = header3.split_whitespace().collect();
    if h3_toks.len() < 4 {
        return Err(format!("invalid CUBE origin line: {header3:?}"));
    }
    let natoms_raw: i64 = h3_toks[0]
        .parse()
        .map_err(|_| format!("invalid CUBE atom count {:?}", h3_toks[0]))?;
    let has_mo_header = natoms_raw < 0;
    let natoms = usize::try_from(natoms_raw.unsigned_abs())
        .map_err(|_| format!("CUBE atom count {natoms_raw} does not fit in usize"))?;
    if natoms == 0 {
        return Err("CUBE file has 0 atoms".to_string());
    }
    let origin_raw = [
        parse_f32_fortran(h3_toks[1])?,
        parse_f32_fortran(h3_toks[2])?,
        parse_f32_fortran(h3_toks[3])?,
    ];
    if h3_toks.len() >= 5 {
        let nval: i64 = h3_toks[4]
            .parse()
            .map_err(|_| format!("invalid CUBE NVAL {:?}", h3_toks[4]))?;
        if nval != 1 {
            return Err(format!(
                "unsupported CUBE NVAL={nval} (only scalar single-value CUBE grids are supported)"
            ));
        }
    }

    let mut dims = [0usize; 3];
    let mut step_raw = [[0.0_f32; 3]; 3];
    let mut signed_counts = [0_i64; 3];
    for axis in 0..3 {
        let line = read_line(bytes, &mut cursor)?
            .ok_or_else(|| format!("CUBE file truncated (missing grid axis {})", axis + 1))?;
        let toks: Vec<&str> = line.split_whitespace().collect();
        if toks.len() < 4 {
            return Err(format!("invalid CUBE axis line {}: {line:?}", axis + 1));
        }
        let n_raw: i64 = toks[0]
            .parse()
            .map_err(|_| format!("invalid CUBE voxel count {:?}", toks[0]))?;
        if n_raw == 0 {
            return Err(format!("CUBE axis {} has 0 voxels", axis + 1));
        }
        signed_counts[axis] = n_raw;
        dims[axis] = usize::try_from(n_raw.unsigned_abs())
            .map_err(|_| format!("CUBE axis {} voxel count {n_raw} does not fit in usize", axis + 1))?;
        step_raw[axis] = [
            parse_f32_fortran(toks[1])?,
            parse_f32_fortran(toks[2])?,
            parse_f32_fortran(toks[3])?,
        ];
    }

    let positive = signed_counts[0] > 0;
    if signed_counts.iter().any(|&n| (n > 0) != positive) {
        return Err("mixed-sign CUBE voxel counts are ambiguous".to_string());
    }
    if cp2k_header && !positive {
        return Err("CP2K CUBE requires positive voxel counts".to_string());
    }
    if let (Some(explicit), Some(declared)) = (length_unit, declared_unit)
        && explicit != declared
    {
        return Err("explicit CUBE length unit conflicts with the file header".to_string());
    }
    // Without producer metadata, retain the standalone signed-count convention.
    let count_unit = if positive { LengthUnit::Bohr } else { LengthUnit::Angstrom };
    let unit_scale = declared_unit.or(length_unit).unwrap_or(count_unit).to_angstrom();
    let origin: Point = origin_raw.map(|v| v * unit_scale);
    let step: [Point; 3] = step_raw.map(|row| row.map(|v| v * unit_scale));

    let remaining_bytes = bytes.len().saturating_sub(cursor);
    // Five nonempty tokens and four separators require at least nine bytes per atom.
    if natoms > remaining_bytes / 9 {
        return Err(format!(
            "CUBE file truncated: header declares {natoms} atoms, exceeding remaining file data"
        ));
    }
    let mut atoms = Vec::with_capacity(natoms);
    for idx in 0..natoms {
        let line = read_line(bytes, &mut cursor)?
            .ok_or_else(|| format!("CUBE file truncated at atom {}", idx + 1))?;
        let toks: Vec<&str> = line.split_whitespace().collect();
        if toks.len() < 5 {
            return Err(format!("invalid CUBE atom line {}: {line:?}", idx + 1));
        }
        let z: usize = toks[0]
            .parse()
            .map_err(|_| format!("invalid CUBE atomic number {:?}", toks[0]))?;
        let (symbol, style) = elements::lookup_by_atomic_number(z).map_or_else(
            || (format!("Z{z}"), &elements::FALLBACK_STYLE),
            |style| (style.symbol.to_string(), style),
        );
        let pos: Point = [
            parse_f32_fortran(toks[2])? * unit_scale,
            parse_f32_fortran(toks[3])? * unit_scale,
            parse_f32_fortran(toks[4])? * unit_scale,
        ];
        atoms.push(Atom {
            source_index: idx + 1,
            symbol,
            position: pos,
            rgb: style.rgb,
            covalent_radius: style.covalent_radius,
            shift: [0, 0, 0],
            fixed: false,
            fixed_components: None,
            magnetization: None,
        });
    }

    let total = dims[0]
        .checked_mul(dims[1])
        .and_then(|v| v.checked_mul(dims[2]))
        .ok_or_else(|| "CUBE grid dimensions overflow".to_string())?;
    if total == 0 || total > 64_000_000 {
        return Err(format!(
            "unsupported CUBE grid size {}x{}x{} ({total} voxels)",
            dims[0], dims[1], dims[2]
        ));
    }

    // Parse remaining volumetric tokens (handles both whitespace and Fortran glued minus signs)
    let mut data_slice = &bytes[cursor..];
    if has_mo_header {
        // Consume NMO and NMO orbital index tokens from the MO header before grid values.
        let (nmo_f, rest) = next_glued_token(data_slice)?
            .ok_or_else(|| "CUBE file truncated in MO header".to_string())?;
        let nmo: usize = nmo_f
            .trim()
            .parse()
            .map_err(|_| format!("invalid CUBE MO count {nmo_f:?}"))?;
        if nmo != 1 {
            return Err(format!(
                "unsupported multi-orbital CUBE (NMO={nmo}); only single-grid CUBE is supported"
            ));
        }
        let (_, rest) = next_glued_token(rest)?
            .ok_or_else(|| "CUBE file truncated in MO index header".to_string())?;
        data_slice = rest;
    }

    let mut values = Vec::with_capacity(total.min(data_slice.len() / 2 + 1));
    let mut min_val = f32::INFINITY;
    let mut max_val = f32::NEG_INFINITY;
    let mut rem = data_slice;
    while let Some((tok, next_rem)) = next_glued_token(rem)? {
        let v = parse_f32_fortran(tok)?;
        if v < min_val {
            min_val = v;
        }
        if v > max_val {
            max_val = v;
        }
        values.push(v);
        rem = next_rem;
        if values.len() == total {
            break;
        }
    }
    if values.len() != total {
        return Err(format!(
            "CUBE volumetric data truncated: expected {total} values ({}x{}x{}), got {}",
            dims[0],
            dims[1],
            dims[2],
            values.len()
        ));
    }

    if next_glued_token(rem)?.is_some() {
        return Err("unexpected trailing volumetric data in CUBE file".to_string());
    }

    let cube = CubeGrid {
        origin,
        dims,
        step,
        periodic: false,
        reference_atoms: atoms.clone(),
        values,
        min_val,
        max_val,
    };

    Ok(Scene {
        title: title.to_string(),
        frames: vec![Frame {
            atoms,
            cell: None,
            pbc: None,
        }],
        modes: Vec::new(),
        cube: Some(cube),
        color_cube: None,
        source_paths: Vec::new(),
    })
}

fn read_line<'a>(bytes: &'a [u8], cursor: &mut usize) -> Result<Option<&'a str>, String> {
    if *cursor >= bytes.len() {
        return Ok(None);
    }
    let start = *cursor;
    let mut end = start;
    while end < bytes.len() && bytes[end] != b'\n' {
        end += 1;
    }
    *cursor = if end < bytes.len() { end + 1 } else { end };
    let line_end = if end > start && bytes[end - 1] == b'\r' {
        end - 1
    } else {
        end
    };
    std::str::from_utf8(&bytes[start..line_end])
        .map(Some)
        .map_err(|_| "invalid UTF-8 in CUBE header".to_string())
}

/// Extracts the next numeric token from ASCII bytes, splitting on whitespace OR on a `+`/`-`
/// sign that starts a glued Fortran fixed-width number (e.g. `0.26275E-018-0.18683E-018`).
#[inline]
fn next_glued_token(mut slice: &[u8]) -> Result<Option<(&str, &[u8])>, String> {
    let mut start = 0usize;
    while start < slice.len() && slice[start].is_ascii_whitespace() {
        start += 1;
    }
    if start >= slice.len() {
        return Ok(None);
    }
    slice = &slice[start..];
    let mut end = 1usize;
    while end < slice.len() {
        let b = slice[end];
        if b.is_ascii_whitespace() {
            break;
        }
        if (b == b'-' || b == b'+')
            && !matches!(slice[end - 1], b'e' | b'E' | b'd' | b'D')
        {
            break;
        }
        end += 1;
    }
    let tok = std::str::from_utf8(&slice[..end])
        .map_err(|_| "invalid UTF-8 in CUBE data".to_string())?;
    Ok(Some((tok, &slice[end..])))
}

#[inline]
fn parse_f32_fortran(tok: &str) -> Result<f32, String> {
    let val = if let Ok(v) = tok.parse::<f32>() {
        v
    } else if tok.contains('D') || tok.contains('d') {
        tok.replace(['D', 'd'], "E")
            .parse::<f32>()
            .map_err(|_| format!("invalid CUBE float {tok:?}"))?
    } else {
        return Err(format!("invalid CUBE float {tok:?}"));
    };
    if !val.is_finite() {
        return Err(format!("non-finite CUBE float {tok:?}"));
    }
    Ok(val)
}

pub fn format_iso_value(val: f32) -> String {
    if !val.is_finite() || val <= 0.0 {
        return "0".to_string();
    }
    if val >= 0.001 && val < 100.0 {
        let s = format!("{val:.5}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        trimmed.to_string()
    } else {
        let s = format!("{val:.2e}");
        // Normalize e.g. 5.00e-4 -> 5e-4
        if let Some((mant, exp)) = s.split_once('e') {
            let m = mant.trim_end_matches('0').trim_end_matches('.');
            format!("{m}e{exp}")
        } else {
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE_VOXEL_HEADER: &[u8] =
        b"Title\nComment\n1 0 0 0\n1 1 0 0\n1 0 1 0\n1 0 0 1\n1 0 0 0 0\n";

    #[test]
    fn cp2kkit_mo_and_esp_headers_declare_length_units() {
        for producer in ["cube-mo", "cube-esp"] {
            for (unit, count, other) in [
                (LengthUnit::Angstrom, 1, LengthUnit::Bohr),
                (LengthUnit::Bohr, -1, LengthUnit::Angstrom),
            ] {
                let name = if unit == LengthUnit::Bohr { "bohr" } else { "angstrom" };
                let text = format!("cp2kkit {producer} test\nfield=test length_unit={name};\n\
                    1 1 0 0\n{count} 1 0 0\n{count} 0 1 0\n{count} 0 0 1\n1 0 2 0 0\n0\n");
                for explicit in [None, Some(unit)] {
                    let grid = parse_cube_bytes("test.cube", text.as_bytes(), explicit).unwrap().cube.unwrap();
                    assert_eq!(grid.origin[0], unit.to_angstrom());
                    assert_eq!(grid.step[1][1], unit.to_angstrom());
                    assert_eq!(grid.reference_atoms[0].position[0], 2.0 * unit.to_angstrom());
                }
                let err = parse_cube_bytes("test.cube", text.as_bytes(), Some(other)).unwrap_err();
                assert!(err.contains("explicit CUBE length unit conflicts"), "{err}");
                for (metadata, expected) in [("", "missing length_unit"), ("length_unit=nm", "invalid CUBE length unit")] {
                    let invalid = text.replace(&format!("length_unit={name};"), metadata);
                    let err = parse_cube_bytes("test.cube", invalid.as_bytes(), None).unwrap_err();
                    assert!(err.contains(expected), "{err}");
                }
            }
        }
    }

    #[test]
    fn mapped_mesh_keeps_explicit_bounds_and_recomputes_symmetric_bounds() {
        let grid = CubeGrid {
            origin: [0.0; 3],
            dims: [2; 3],
            step: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            periodic: false,
            reference_atoms: Vec::new(),
            values: vec![-1.0, -1.0, -1.0, -1.0, 1.0, 1.0, 1.0, 1.0],
            min_val: -1.0,
            max_val: 1.0,
        };
        let mut colors = grid.clone();
        colors.values = vec![1.0, 1.0, 3.0, 3.0, 2.0, 2.0, 4.0, 4.0];
        let mut settings = grid.default_iso_settings();
        settings.sign = IsoSign::Positive;
        settings.value = 0.5;
        settings.color_range = ColorRange::Explicit(-0.25, 1.5);
        let mesh = grid.extract_isosurface(settings, None, Some(&colors));
        assert!(mesh.has_color_map);
        assert_eq!((mesh.color_min, mesh.color_max), (-0.25, 1.5));
        settings.flip_color_sign = true;
        let flipped = grid.extract_isosurface(settings, None, Some(&colors));
        assert_eq!((flipped.color_min, flipped.color_max), (-0.25, 1.5));
        for (raw, flipped) in mesh.triangles.iter().zip(&flipped.triangles) {
            assert_eq!(raw.color_val.map(|v| -v), flipped.color_val);
        }

        settings.color_range = ColorRange::Symmetric;
        let signed = grid.extract_isosurface(settings, None, Some(&colors));
        assert_eq!((signed.color_min, signed.color_max), (-3.75, 3.75));
        settings.flip_color_sign = false;
        settings.sign = IsoSign::Negative;
        settings.value = 0.75;
        let regenerated = grid.extract_isosurface(settings, None, Some(&colors));
        assert_eq!((regenerated.color_min, regenerated.color_max), (-3.125, 3.125));
        assert!(!grid.extract_isosurface(settings, None, None).has_color_map);
    }

    #[test]
    fn symmetric_bounds_use_percentiles_then_fall_back_for_zero_bound() {
        let mut samples = [2.0; 100];
        samples[0] = -100.0;
        samples[99] = 200.0;
        assert_eq!(color_bounds(ColorRange::Symmetric, &mut samples), (-2.0, 2.0));
        let mut samples = [0.0; 100];
        samples[99] = 4.0;
        assert_eq!(color_bounds(ColorRange::Symmetric, &mut samples), (-4.0, 4.0));
        assert_eq!(color_bounds(ColorRange::Symmetric, &mut [0.0]), (-1e-6, 1e-6));
    }

    #[test]
    fn iso_palette_names_parse() {
        assert_eq!(IsoPalette::default(), IsoPalette::Vesta);
        for (name, palette) in [("vesta", IsoPalette::Vesta), ("mo-rb", IsoPalette::MoRb), ("mo-gp", IsoPalette::MoGp)] {
            assert_eq!(IsoPalette::parse(name), Ok(palette));
        }
        assert!(IsoPalette::parse("rwb").unwrap_err().contains("--iso-palette"));
    }

    #[test]
    fn large_grids_allow_rounded_steps_but_reject_mismatches() {
        // 0.283458505 Bohr, rounded to six decimal places, accumulates more
        // than 1e-4 Å of error over 400 voxels in a cell of about 60 Å.
        let rounded_step = 0.283_459 * BOHR_TO_ANGSTROM;
        let exact_span = (400.0 * 0.283_458_505 * crate::scene::BOHR_TO_ANGSTROM_F64) as f32;
        let grid = CubeGrid {
            origin: [0.0; 3],
            dims: [400; 3],
            step: [[rounded_step, 0.0, 0.0], [0.0, rounded_step, 0.0], [0.0, 0.0, rounded_step]],
            periodic: false,
            reference_atoms: Vec::new(),
            values: Vec::new(),
            min_val: 0.0,
            max_val: 0.0,
        };
        let mut cell = [[exact_span, 0.0, 0.0], [0.0, exact_span, 0.0], [0.0, 0.0, exact_span]];
        assert!(400.0 * rounded_step - exact_span > GRID_MATCH_ATOL);
        assert!(grid.matches_periodic_cell(&cell));
        let mut other = grid.clone();
        other.step[0][0] = exact_span / 400.0;
        assert!(grid.same_sampling_grid(&other));
        other.step[0][0] += 0.000_01;
        assert!(!grid.same_sampling_grid(&other));
        other.step = grid.step;
        other.origin[0] = 0.000_15;
        assert!(!other.matches_periodic_cell(&cell));
        cell[0][0] += 0.001;
        assert!(!grid.matches_periodic_cell(&cell));
    }

    #[test]
    fn trailing_whitespace_is_allowed_but_extra_values_are_not() {
        let text = [ONE_VOXEL_HEADER, b"0\t \r\n"].concat();
        let scene = parse_cube_bytes("test.cube", &text, None).unwrap();
        assert_eq!(scene.cube.unwrap().values, [0.0]);
        let text = [ONE_VOXEL_HEADER, b"0-1\n"].concat();
        assert!(parse_cube_bytes("test.cube", &text, None).unwrap_err().contains("unexpected trailing volumetric data"));
    }

    #[test]
    fn invalid_utf8_is_reported_in_headers_and_data() {
        let mut header = ONE_VOXEL_HEADER.to_vec();
        header[0] = 0xff;
        assert!(parse_cube_bytes("test.cube", &header, None).unwrap_err().contains("invalid UTF-8 in CUBE header"));
        for data in [b"\xff".as_slice(), b"0 \xff"] {
            let text = [ONE_VOXEL_HEADER, data].concat();
            assert!(parse_cube_bytes("test.cube", &text, None).unwrap_err().contains("invalid UTF-8 in CUBE data"));
        }
    }

    #[test]
    fn malformed_atom_counts_fail_before_allocation() {
        for count in [i64::MAX, i64::MIN, 1_000_000] {
            let text = format!(
                "Title\nComment\n{count} 0 0 0\n1 1 0 0\n1 0 1 0\n1 0 0 1\n1 0 0 0 0\n0\n"
            );
            let err = parse_cube_bytes("short.cube", text.as_bytes(), None).unwrap_err();
            assert!(
                err.contains("exceeding remaining file data") || err.contains("does not fit in usize"),
                "{err}"
            );
        }
    }

    #[test]
    fn short_voxel_data_with_large_grid_reports_truncation() {
        let text = b"Title\nComment\n1 0 0 0\n400 1 0 0\n400 0 1 0\n400 0 0 1\n1 0 0 0 0\n0\n";
        let err = parse_cube_bytes("short.cube", text, None).unwrap_err();
        assert!(err.contains("expected 64000000 values (400x400x400), got 1"), "{err}");
    }

    #[test]
    fn exact_max_iso_triangles_is_not_truncated() {
        let make_grid = |nx: usize, ny: usize| {
            let mut values = Vec::with_capacity(nx * ny * 2);
            for _ in 0..(nx * ny) {
                values.push(0.0);
                values.push(1.0);
            }
            CubeGrid {
                origin: [0.0; 3],
                dims: [nx, ny, 2],
                step: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                periodic: false,
                reference_atoms: Vec::new(),
                values,
                min_val: 0.0,
                max_val: 1.0,
            }
        };
        let mut settings = make_grid(2, 2).default_iso_settings();
        settings.value = 0.5;
        settings.sign = IsoSign::Positive;

        let exact = make_grid(201, 151).extract_isosurface(settings, None, None);
        assert_eq!(exact.triangles.len(), MAX_ISO_TRIANGLES);
        assert!(!exact.truncated);

        let over = make_grid(202, 151).extract_isosurface(settings, None, None);
        assert_eq!(over.triangles.len(), MAX_ISO_TRIANGLES);
        assert!(over.truncated);
    }
}
