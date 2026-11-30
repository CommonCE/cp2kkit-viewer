use crate::cube::{CubeGrid, LengthUnit};
use crate::elements;
use crate::json::{self, JsonValue};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

pub type Point = [f32; 3];

/// Bohr radius in angstroms (CODATA 2018).
pub const BOHR_TO_ANGSTROM_F64: f64 = 0.529_177_210_903;
pub const BOHR_TO_ANGSTROM: f32 = BOHR_TO_ANGSTROM_F64 as f32;

pub const DEFAULT_BOND_TOLERANCE: f32 = 1.20;
pub const DEFAULT_MIN_BOND_LENGTH: f32 = 0.40;
pub const DEFAULT_MAX_BOND_LENGTH: f32 = 3.80;
pub const MAX_DISPLAY_ATOMS: usize = 20_000;
pub const MAX_DISPLAY_BONDS: usize = 100_000;
pub const MAX_BOND_CANDIDATE_CHECKS: usize = 2_000_000;
pub const MAX_PERIODIC_BOND_SEGMENTS: usize = 64;
pub const MAX_TOTAL_PERIODIC_BOND_SEGMENTS: usize = 40_000;
const CUBE_COORD_ATOL: f32 = 1e-2; // Angstrom

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Boundary {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Boundary {
    pub fn default_periodic() -> Self {
        Self {
            min: [-0.05, -0.05, 0.0],
            max: [1.05, 1.05, 1.0],
        }
    }

    /// Parses "XMIN:XMAX,YMIN:YMAX,ZMIN:ZMAX" in fractional cell coordinates.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let parts: Vec<&str> = spec.split(',').collect();
        if parts.len() != 3 {
            return Err(format!(
                "invalid --boundary {spec:?} (expected XMIN:XMAX,YMIN:YMAX,ZMIN:ZMAX)"
            ));
        }
        let mut min = [0.0_f32; 3];
        let mut max = [1.0_f32; 3];
        for (axis, part) in parts.iter().enumerate() {
            let bounds: Vec<&str> = part.trim().split(':').collect();
            if bounds.len() != 2 {
                return Err(format!(
                    "invalid boundary axis range {part:?} (expected MIN:MAX)"
                ));
            }
            let lo: f32 = bounds[0]
                .trim()
                .parse()
                .map_err(|_| format!("invalid boundary min {:?}", bounds[0]))?;
            let hi: f32 = bounds[1]
                .trim()
                .parse()
                .map_err(|_| format!("invalid boundary max {:?}", bounds[1]))?;
            if !lo.is_finite() || !hi.is_finite() || lo >= hi {
                return Err(format!(
                    "boundary range must satisfy finite min < max, got {lo}:{hi}"
                ));
            }
            if (hi - lo) > 20.0 {
                return Err(format!(
                    "boundary span too large ({lo}:{hi}); keep each axis span <= 20 cells"
                ));
            }
            min[axis] = lo;
            max[axis] = hi;
        }
        Ok(Self { min, max })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BondOverride {
    pub a: String,
    pub b: String,
    /// `None` disables bonding for this element pair; `Some((min, max))` overrides distance range.
    pub range: Option<(f32, f32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BondConfig {
    pub tolerance: f32,
    pub min_length: f32,
    pub max_length: f32,
    pub overrides: Vec<BondOverride>,
}

impl Default for BondConfig {
    fn default() -> Self {
        Self {
            tolerance: DEFAULT_BOND_TOLERANCE,
            min_length: DEFAULT_MIN_BOND_LENGTH,
            max_length: DEFAULT_MAX_BOND_LENGTH,
            overrides: Vec::new(),
        }
    }
}

impl BondConfig {
    /// Parses `A-B=MIN:MAX` (order-insensitive element pair).
    pub fn parse_pair_override(spec: &str) -> Result<BondOverride, String> {
        let (pair_part, range_part) = spec.split_once('=').ok_or_else(|| {
            format!("invalid --bond-pair {spec:?} (expected EL1-EL2=MIN:MAX)")
        })?;
        let (a, b) = parse_element_pair(pair_part)?;
        let (lo_s, hi_s) = range_part.split_once(':').ok_or_else(|| {
            format!("invalid --bond-pair range {range_part:?} (expected MIN:MAX)")
        })?;
        let lo: f32 = lo_s
            .trim()
            .parse()
            .map_err(|_| format!("invalid bond min {lo_s:?}"))?;
        let hi: f32 = hi_s
            .trim()
            .parse()
            .map_err(|_| format!("invalid bond max {hi_s:?}"))?;
        if !lo.is_finite() || !hi.is_finite() || lo < 0.0 || lo >= hi || hi > 10.0 {
            return Err(format!(
                "bond pair range must satisfy 0 <= min < max <= 10 A, got {lo}:{hi}"
            ));
        }
        Ok(BondOverride {
            a,
            b,
            range: Some((lo, hi)),
        })
    }

    /// Parses `A-B` to disable bonding between two elements.
    pub fn parse_no_bond(spec: &str) -> Result<BondOverride, String> {
        let (a, b) = parse_element_pair(spec)?;
        Ok(BondOverride { a, b, range: None })
    }

    fn effective_range(&self, a: &Atom, b: &Atom) -> Option<(f32, f32)> {
        // Later overrides win so user CLI flags can supersede earlier rules.
        for rule in self.overrides.iter().rev() {
            if (rule.a == a.symbol && rule.b == b.symbol)
                || (rule.a == b.symbol && rule.b == a.symbol)
            {
                return rule.range;
            }
        }
        let ra = a.covalent_radius?;
        let rb = b.covalent_radius?;
        let hi = ((ra + rb) * self.tolerance).min(self.max_length);
        if hi <= self.min_length {
            None
        } else {
            Some((self.min_length, hi))
        }
    }
}

fn parse_element_pair(pair: &str) -> Result<(String, String), String> {
    let (a, b) = pair
        .split_once('-')
        .ok_or_else(|| format!("invalid element pair {pair:?} (expected EL1-EL2)"))?;
    let a = a.trim();
    let b = b.trim();
    if elements::lookup(a).is_none() {
        return Err(format!("unknown element {a:?} in pair {pair:?}"));
    }
    if elements::lookup(b).is_none() {
        return Err(format!("unknown element {b:?} in pair {pair:?}"));
    }
    Ok((a.to_string(), b.to_string()))
}

/// Parses 1-based inclusive indices/ranges such as `1-180,185,190-192`.
pub fn parse_index_spec(spec: &str, atom_count: usize) -> Result<Vec<bool>, String> {
    let mut flags = vec![false; atom_count];
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("empty atom index specification".to_string());
    }
    for token in trimmed.split(',') {
        let tok = token.trim();
        if tok.is_empty() {
            return Err(format!("empty segment in atom index list {spec:?}"));
        }
        if let Some((start_s, end_s)) = tok.split_once('-') {
            let start: usize = start_s
                .trim()
                .parse()
                .map_err(|_| format!("invalid start index in {tok:?}"))?;
            let end: usize = end_s
                .trim()
                .parse()
                .map_err(|_| format!("invalid end index in {tok:?}"))?;
            if start == 0 || end == 0 || start > end || end > atom_count {
                return Err(format!(
                    "atom range {tok:?} out of 1..={atom_count} bounds"
                ));
            }
            for idx in start..=end {
                flags[idx - 1] = true;
            }
        } else {
            let idx: usize = tok
                .parse()
                .map_err(|_| format!("invalid atom index {tok:?}"))?;
            if idx == 0 || idx > atom_count {
                return Err(format!("atom index {idx} out of 1..={atom_count} bounds"));
            }
            flags[idx - 1] = true;
        }
    }
    Ok(flags)
}

#[derive(Clone, Debug)]
pub struct Atom {
    /// 1-based index of the original atom in the source frame.
    pub source_index: usize,
    /// Periodic lattice shift (0, 0, 0 for raw atoms).
    pub shift: [i32; 3],
    pub symbol: String,
    pub position: Point,
    pub rgb: [u8; 3],
    pub covalent_radius: Option<f32>,
    pub fixed: bool,
    /// Optional fixed Cartesian component mask (e.g. "XYZ", "Z", "XY").
    pub fixed_components: Option<String>,
    /// Optional initial collinear atomic magnetization (e.g. from CP2K `&KIND MAGNETIZATION`).
    pub magnetization: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bond {
    pub a: usize,
    pub b: usize,
    /// Lattice shift applied to atom `b` relative to atom `a`.
    pub shift: [i32; 3],
}

#[derive(Clone, Debug)]
pub struct VibrationMode {
    pub mode_id: usize,
    pub frequency_cm_1: f32,
    pub displacements: Vec<Point>,
    pub synthetic: bool,
}

impl VibrationMode {
    pub fn max_displacement(&self) -> f32 {
        self.displacements
            .iter()
            .map(|d| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt())
            .fold(0.0_f32, f32::max)
    }

    /// Normalizes the largest atomic displacement in this mode to 0.35 A at 1.0x amplitude,
    /// so every mode animates at a clear, consistent visual scale regardless of raw norm.
    pub fn visual_unit_scale(&self) -> f32 {
        let max_d = self.max_displacement();
        if max_d > 1e-6 { 0.35 / max_d } else { 0.0 }
    }
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub atoms: Vec<Atom>,
    pub cell: Option<[Point; 3]>,
    pub pbc: Option<[bool; 3]>,
}

#[derive(Clone, Debug)]
pub struct DisplayFrame {
    pub atoms: Vec<Atom>,
    pub bonds: Vec<Bond>,
    pub bonds_truncated: bool,
    pub periodic_cube_wrapped: bool,
    pub cell: Option<[Point; 3]>,
    pub pbc: Option<[bool; 3]>,
    pub boundary: Option<Boundary>,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
pub struct Scene {
    pub title: String,
    pub frames: Vec<Frame>,
    pub modes: Vec<VibrationMode>,
    pub cube: Option<CubeGrid>,
    pub color_cube: Option<CubeGrid>,
    /// Additional input files read while loading the scene.
    pub source_paths: Vec<PathBuf>,
}

pub fn cell_center(cell: &[Point; 3]) -> Point {
    std::array::from_fn(|j| 0.5 * (cell[0][j] + cell[1][j] + cell[2][j]))
}

pub fn cell_corners(cell: &[Point; 3]) -> [Point; 8] {
    std::array::from_fn(|bits| {
        std::array::from_fn(|j| {
            (0..3)
                .map(|i| if bits & (1 << i) == 0 { 0.0 } else { cell[i][j] })
                .sum()
        })
    })
}

pub fn distance(a: Point, b: Point) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

pub fn angle_deg(a: Point, b: Point, c: Point) -> Option<f32> {
    let v1 = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let v2 = [c[0] - b[0], c[1] - b[1], c[2] - b[2]];
    let n1 = (v1[0] * v1[0] + v1[1] * v1[1] + v1[2] * v1[2]).sqrt();
    let n2 = (v2[0] * v2[0] + v2[1] * v2[1] + v2[2] * v2[2]).sqrt();
    if n1 < 1e-6 || n2 < 1e-6 {
        return None;
    }
    let cos_theta = ((v1[0] * v2[0] + v1[1] * v2[1] + v1[2] * v2[2]) / (n1 * n2)).clamp(-1.0, 1.0);
    Some(cos_theta.acos().to_degrees())
}

/// Signed IUPAC dihedral / torsion angle A-B-C-D in degrees in (-180, 180].
/// Returns `None` if B-C is degenerate or if A-B-C or B-C-D is collinear.
pub fn dihedral_deg(a: Point, b: Point, c: Point, d: Point) -> Option<f32> {
    let (_, _, _, rad) = dihedral_basis(a, b, c, d)?;
    Some(rad.to_degrees())
}

/// Returns `(axis_unit, v_hat, w_hat, signed_angle_rad)` for dihedral A-B-C-D,
/// where `v_hat` and `w_hat` are unit projections of `(A - B)` and `(D - C)`
/// perpendicular to the central `B -> C` axis.
pub fn dihedral_basis(a: Point, b: Point, c: Point, d: Point) -> Option<(Point, Point, Point, f32)> {
    let b0 = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let b1 = [c[0] - b[0], c[1] - b[1], c[2] - b[2]];
    let b2 = [d[0] - c[0], d[1] - c[1], d[2] - c[2]];
    let n1 = (b1[0] * b1[0] + b1[1] * b1[1] + b1[2] * b1[2]).sqrt();
    if n1 < 1e-6 {
        return None;
    }
    let u1 = [b1[0] / n1, b1[1] / n1, b1[2] / n1];
    let dot0 = b0[0] * u1[0] + b0[1] * u1[1] + b0[2] * u1[2];
    let dot2 = b2[0] * u1[0] + b2[1] * u1[1] + b2[2] * u1[2];
    let v = [b0[0] - dot0 * u1[0], b0[1] - dot0 * u1[1], b0[2] - dot0 * u1[2]];
    let w = [b2[0] - dot2 * u1[0], b2[1] - dot2 * u1[1], b2[2] - dot2 * u1[2]];
    let nv = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let nw = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt();
    if nv < 1e-6 || nw < 1e-6 {
        return None;
    }
    let v_hat = [v[0] / nv, v[1] / nv, v[2] / nv];
    let w_hat = [w[0] / nw, w[1] / nw, w[2] / nw];
    let cos_phi = (v_hat[0] * w_hat[0] + v_hat[1] * w_hat[1] + v_hat[2] * w_hat[2]).clamp(-1.0, 1.0);
    let cross_vw = [
        v_hat[1] * w_hat[2] - v_hat[2] * w_hat[1],
        v_hat[2] * w_hat[0] - v_hat[0] * w_hat[2],
        v_hat[0] * w_hat[1] - v_hat[1] * w_hat[0],
    ];
    let sin_phi = cross_vw[0] * u1[0] + cross_vw[1] * u1[1] + cross_vw[2] * u1[2];
    let mut rad = sin_phi.atan2(cos_phi);
    // Normalize -180.0 to +180.0 for deterministic display of trans geometries.
    if (rad + std::f32::consts::PI).abs() < 1e-5 {
        rad = std::f32::consts::PI;
    }
    Some((u1, v_hat, w_hat, rad))
}

/// Invert cell matrix where `cell = [a, b, c]` are row lattice vectors,
/// so Cartesian `r = f[0]*a + f[1]*b + f[2]*c` maps back to fractional `f = cart_to_frac(r)`.
pub(crate) fn invert_cell(cell: &[Point; 3]) -> Option<[Point; 3]> {
    let [a, b, c] = *cell;
    // Matrix M with columns a, b, c:
    // M = [[a0, b0, c0], [a1, b1, c1], [a2, b2, c2]]
    let c00 = b[1] * c[2] - b[2] * c[1];
    let c01 = -(a[1] * c[2] - a[2] * c[1]);
    let c02 = a[1] * b[2] - a[2] * b[1];
    let det = a[0] * c00 + b[0] * c01 + c[0] * c02;
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let inv_det = 1.0 / det;
    let c10 = -(b[0] * c[2] - b[2] * c[0]);
    let c11 = a[0] * c[2] - a[2] * c[0];
    let c12 = -(a[0] * b[2] - a[2] * b[0]);
    let c20 = b[0] * c[1] - b[1] * c[0];
    let c21 = -(a[0] * c[1] - a[1] * c[0]);
    let c22 = a[0] * b[1] - a[1] * b[0];
    // M^-1 = adj(M) / det = cofactor^T / det
    Some([
        [c00 * inv_det, c10 * inv_det, c20 * inv_det],
        [c01 * inv_det, c11 * inv_det, c21 * inv_det],
        [c02 * inv_det, c12 * inv_det, c22 * inv_det],
    ])
}

/// Like `invert_cell`, but for fractional calculations that need more precision.
pub(crate) fn invert_cell_f64(cell: &[Point; 3]) -> Option<[[f64; 3]; 3]> {
    invert_lattice(&cell.map(|row| row.map(f64::from)))
}

fn invert_lattice(cell: &[[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let [a, b, c] = *cell;
    let cross = |p: [f64; 3], q: [f64; 3]| {
        std::array::from_fn(|i| p[(i + 1) % 3] * q[(i + 2) % 3] - p[(i + 2) % 3] * q[(i + 1) % 3])
    };
    let adj = [cross(b, c), cross(c, a), cross(a, b)];
    let det = dot_f64(a, adj[0]);
    if !det.is_finite() || det == 0.0 {
        return None;
    }
    let inv = adj.map(|row| row.map(|x| x / det));
    inv.iter().flatten().all(|x| x.is_finite()).then_some(inv)
}

fn dot_f64(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

fn lattice_cart(cell: &[[f64; 3]; 3], f: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|j| f[0] * cell[0][j] + f[1] * cell[1][j] + f[2] * cell[2][j])
}

fn cart_to_frac(inv_cell: &[Point; 3], p: Point) -> Point {
    [
        inv_cell[0][0] * p[0] + inv_cell[0][1] * p[1] + inv_cell[0][2] * p[2],
        inv_cell[1][0] * p[0] + inv_cell[1][1] * p[1] + inv_cell[1][2] * p[2],
        inv_cell[2][0] * p[0] + inv_cell[2][1] * p[1] + inv_cell[2][2] * p[2],
    ]
}

fn frac_to_cart(cell: &[Point; 3], f: Point) -> Point {
    std::array::from_fn(|j| f[0] * cell[0][j] + f[1] * cell[1][j] + f[2] * cell[2][j])
}

/// Cut an image bond at cell faces and at its color midpoint. The last field
/// of each segment is true when it belongs to atom `a`'s half of the bond.
/// The returned flag indicates that the segment budget capped the display.
pub(crate) fn split_periodic_bond_segments(
    pos_a: Point,
    pos_b: Point,
    shift: [i32; 3],
    cell: &[Point; 3],
    inv_cell: &[[f64; 3]; 3],
    max_segments: usize,
) -> (Vec<(Point, Point, bool)>, bool) {
    if max_segments == 0 {
        return (Vec::new(), true);
    }
    let face_limit = i64::try_from(max_segments).unwrap_or(i64::MAX);
    let cell = cell.map(|row| row.map(f64::from));
    let snap = |v| if (-1e-5..0.0).contains(&v) { 0.0 } else { v };
    let f_a = inv_cell.map(|row| snap(dot_f64(row, pos_a.map(f64::from))));
    let f_b = inv_cell.map(|row| snap(dot_f64(row, pos_b.map(f64::from))));
    let df: [f64; 3] = std::array::from_fn(|k| f_b[k] + f64::from(shift[k]) - f_a[k]);
    let mut cuts = vec![0.0, 0.5, 1.0];
    let mut axis_capped = false;
    for k in 0..3 {
        if df[k] == 0.0 {
            continue;
        }
        let end = f_b[k] + f64::from(shift[k]);
        let lo = f_a[k].min(end).floor() as i64;
        let hi = f_a[k].max(end).ceil() as i64;
        let start = lo.saturating_add(1);
        let faces = if hi.saturating_sub(start).max(0) > face_limit {
            axis_capped = true;
            // Keep the faces closest to the start of the bond (lowest t).
            if df[k] > 0.0 {
                start..start + face_limit
            } else {
                hi - face_limit..hi
            }
        } else {
            start..hi
        };
        for face in faces {
            let t = (face as f64 - f_a[k]) / df[k];
            if t > 0.0 && t < 1.0 {
                cuts.push(t);
            }
        }
    }
    cuts.sort_unstable_by(f64::total_cmp);
    cuts.dedup();

    let mut segments = Vec::new();
    for w in cuts.windows(2) {
        let (ta, tb) = (w[0], w[1]);
        if tb - ta <= 1e-12 {
            continue;
        }
        if segments.len() == max_segments {
            return (segments, true);
        }
        let tm = 0.5 * (ta + tb);
        let image: [f64; 3] = std::array::from_fn(|k| {
            let fm = f_a[k] + tm * df[k];
            if df[k].abs() < 1e-6 && (-1e-5..1.0).contains(&fm) {
                0.0
            } else {
                fm.floor()
            }
        });
        let point = |t: f64| {
            let frac = std::array::from_fn(|k| {
                (f_a[k] + t * df[k] - image[k]).clamp(0.0, 1.0)
            });
            lattice_cart(&cell, frac).map(|x| x as f32)
        };
        segments.push((point(ta), point(tb), tm < 0.5));
    }
    (segments, axis_capped)
}

impl Frame {
    pub fn formula(&self) -> String {
        formula_from_atoms(&self.atoms)
    }

    pub fn pbc_label(&self) -> &'static str {
        pbc_label_of(self.pbc)
    }

    #[allow(dead_code)] // Compatibility wrapper that always computes bonds.
    pub fn build_display(
        &self,
        boundary: Option<Boundary>,
        bond_cfg: &BondConfig,
        show_fixed: bool,
    ) -> DisplayFrame {
        self.build_display_with_bonds(boundary, Some(bond_cfg), show_fixed)
    }

    pub fn build_display_with_bonds(
        &self,
        boundary: Option<Boundary>,
        bond_cfg: Option<&BondConfig>,
        show_fixed: bool,
    ) -> DisplayFrame {
        let mut truncated = false;
        let atoms = match (boundary, self.cell) {
            (Some(bnd), Some(cell)) => {
                if let Some(inv_cell) = invert_cell(&cell) {
                    let pbc = self.pbc.unwrap_or([true, true, true]);
                    let eps = 1e-4_f32;
                    let mut out = Vec::with_capacity(self.atoms.len());
                    'outer: for atom in &self.atoms {
                        if !show_fixed && atom.fixed {
                            continue;
                        }
                        let raw_f = cart_to_frac(&inv_cell, atom.position);
                        let mut base_f = [0.0_f32; 3];
                        let mut base_shift = [0_i32; 3];
                        let mut ranges = [(0_i32, 0_i32); 3];
                        for k in 0..3 {
                            if pbc[k] {
                                let wrapped = raw_f[k].rem_euclid(1.0);
                                let wrap_shift = (wrapped - raw_f[k]).round() as i32;
                                base_f[k] = wrapped;
                                base_shift[k] = wrap_shift;
                                let n_lo = (bnd.min[k] - eps - wrapped).ceil() as i32;
                                let n_hi = (bnd.max[k] + eps - wrapped).floor() as i32;
                                ranges[k] = (n_lo, n_hi);
                            } else {
                                base_f[k] = raw_f[k];
                                base_shift[k] = 0;
                                if raw_f[k] >= bnd.min[k] - eps && raw_f[k] <= bnd.max[k] + eps {
                                    ranges[k] = (0, 0);
                                } else {
                                    ranges[k] = (1, 0); // empty range
                                }
                            }
                        }
                        for na in ranges[0].0..=ranges[0].1 {
                            for nb in ranges[1].0..=ranges[1].1 {
                                for nc in ranges[2].0..=ranges[2].1 {
                                    let f_img = [
                                        base_f[0] + na as f32,
                                        base_f[1] + nb as f32,
                                        base_f[2] + nc as f32,
                                    ];
                                    let mut img = atom.clone();
                                    img.position = frac_to_cart(&cell, f_img);
                                    img.shift = [
                                        base_shift[0] + na,
                                        base_shift[1] + nb,
                                        base_shift[2] + nc,
                                    ];
                                    if out.len() == MAX_DISPLAY_ATOMS {
                                        truncated = true;
                                        break 'outer;
                                    }
                                    out.push(img);
                                }
                            }
                        }
                    }
                    out
                } else {
                    self.atoms
                        .iter()
                        .filter(|a| show_fixed || !a.fixed)
                        .cloned()
                        .collect()
                }
            }
            _ => self
                .atoms
                .iter()
                .filter(|a| show_fixed || !a.fixed)
                .cloned()
                .collect(),
        };
        let (bonds, bonds_truncated) = bond_cfg.map(|cfg| compute_bonds_bounded(&atoms, cfg)).unwrap_or_default();
        DisplayFrame {
            atoms,
            bonds,
            bonds_truncated,
            periodic_cube_wrapped: false,
            cell: self.cell,
            pbc: self.pbc,
            boundary,
            truncated,
        }
    }
}

impl DisplayFrame {
    /// Computes center and bounding radius for camera fitting.
    ///
    /// When a display `boundary` is active (e.g. `z: -0.1..0.4`) or `include_full_cell`
    /// is false, bounds are derived from the actually displayed atoms (or the clipped
    /// boundary box if no atoms fall inside) so empty vacuum space never wastes viewport area.
    pub fn bounds(&self, include_full_cell: bool) -> (Point, f32) {
        self.bounds_with_iso(include_full_cell, None)
    }

    /// Includes the visible isosurface vertices alongside the atom and cell bounds.
    pub fn bounds_with_iso(
        &self,
        include_full_cell: bool,
        iso_mesh: Option<&crate::cube::IsoMesh>,
    ) -> (Point, f32) {
        let iso_vertices = iso_mesh
            .into_iter()
            .flat_map(|mesh| &mesh.triangles)
            .flat_map(|tri| tri.p);
        let mut min_pt = [f32::INFINITY; 3];
        let mut max_pt = [f32::NEG_INFINITY; 3];
        let extend_pt = |min_p: &mut Point, max_p: &mut Point, p: Point| {
            for j in 0..3 {
                min_p[j] = min_p[j].min(p[j]);
                max_p[j] = max_p[j].max(p[j]);
            }
        };

        let use_full_cell = include_full_cell && self.boundary.is_none();
        if use_full_cell
            && let Some(cell) = &self.cell
        {
            for corner in cell_corners(cell) {
                extend_pt(&mut min_pt, &mut max_pt, corner);
            }
        }
        for atom in &self.atoms {
            extend_pt(&mut min_pt, &mut max_pt, atom.position);
        }
        for p in iso_vertices.clone() {
            extend_pt(&mut min_pt, &mut max_pt, p);
        }
        // If nothing is visible, fall back to the active boundary box corners.
        if !min_pt[0].is_finite()
            && let (Some(cell), Some(bnd)) = (&self.cell, &self.boundary)
        {
            for bits in 0..8usize {
                let f = [
                    if bits & 1 == 0 { bnd.min[0] } else { bnd.max[0] },
                    if bits & 2 == 0 { bnd.min[1] } else { bnd.max[1] },
                    if bits & 4 == 0 { bnd.min[2] } else { bnd.max[2] },
                ];
                extend_pt(&mut min_pt, &mut max_pt, frac_to_cart(cell, f));
            }
        }
        if !min_pt[0].is_finite() {
            if let Some(cell) = &self.cell {
                return (cell_center(cell), 1.0);
            }
            return ([0.0, 0.0, 0.0], 1.0);
        }

        let center = std::array::from_fn(|j| 0.5 * (min_pt[j] + max_pt[j]));
        let mut radius = 0.0_f32;
        if use_full_cell
            && let Some(cell) = &self.cell
        {
            for corner in cell_corners(cell) {
                radius = radius.max(distance(center, corner));
            }
        }
        for atom in &self.atoms {
            let r_pad = atom.covalent_radius.unwrap_or(1.5) * 0.6;
            radius = radius.max(distance(center, atom.position) + r_pad);
        }
        for p in iso_vertices {
            radius = radius.max(distance(center, p));
        }
        if radius == 0.0 {
            radius = distance(center, max_pt);
        }
        (center, radius.max(0.75))
    }

    /// Computes a tight bounding sphere around atoms actively participating in `mode`
    /// plus their immediate coordination neighbors (within 3.2 A), useful for focusing
    /// on surface adsorbates in large slab models.
    pub fn moving_bounds(&self, mode: &VibrationMode) -> Option<(Point, f32)> {
        let max_d = mode.max_displacement();
        if max_d < 1e-5 {
            return None;
        }
        let threshold = max_d * 0.05;
        let moving_indices: Vec<usize> = self
            .atoms
            .iter()
            .enumerate()
            .filter(|(_, atom)| {
                mode.displacements
                    .get(atom.source_index.saturating_sub(1))
                    .is_some_and(|d| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() >= threshold)
            })
            .map(|(idx, _)| idx)
            .collect();
        if moving_indices.is_empty() {
            return None;
        }

        let mut focus_indices: Vec<usize> = moving_indices.clone();
        for (idx, atom) in self.atoms.iter().enumerate() {
            if moving_indices.contains(&idx) {
                continue;
            }
            if moving_indices
                .iter()
                .any(|&m| distance(atom.position, self.atoms[m].position) <= 3.2)
            {
                focus_indices.push(idx);
            }
        }

        let mut min_pt = [f32::INFINITY; 3];
        let mut max_pt = [f32::NEG_INFINITY; 3];
        for &idx in &focus_indices {
            let p = self.atoms[idx].position;
            for j in 0..3 {
                min_pt[j] = min_pt[j].min(p[j]);
                max_pt[j] = max_pt[j].max(p[j]);
            }
        }
        let center = std::array::from_fn(|j| 0.5 * (min_pt[j] + max_pt[j]));
        let mut radius = 0.0_f32;
        for &idx in &focus_indices {
            let atom = &self.atoms[idx];
            let r_pad = atom.covalent_radius.unwrap_or(1.5) * 0.7;
            radius = radius.max(distance(center, atom.position) + r_pad);
        }
        Some((center, radius.max(1.8)))
    }
}

fn formula_from_atoms(atoms: &[Atom]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for atom in atoms {
        *counts.entry(atom.symbol.as_str()).or_insert(0) += 1;
    }
    let mut parts = Vec::with_capacity(counts.len());
    for (sym, n) in counts {
        if n == 1 {
            parts.push(sym.to_string());
        } else {
            parts.push(format!("{sym}{n}"));
        }
    }
    parts.join(" ")
}

fn pbc_label_of(pbc: Option<[bool; 3]>) -> &'static str {
    match pbc {
        None => "Unknown",
        Some([false, false, false]) => "NONE",
        Some([true, false, false]) => "X",
        Some([false, true, false]) => "Y",
        Some([false, false, true]) => "Z",
        Some([true, true, false]) => "XY",
        Some([true, false, true]) => "XZ",
        Some([false, true, true]) => "YZ",
        Some([true, true, true]) => "XYZ",
    }
}

fn reduce_lattice_basis_2d(mut v0: [f64; 3], mut v1: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    const DECREASE: f64 = 1.0 - 1e-12;
    for _ in 0..64 {
        let mut n0 = dot_f64(v0, v0);
        let mut n1 = dot_f64(v1, v1);
        if n0 > n1 {
            std::mem::swap(&mut v0, &mut v1);
            std::mem::swap(&mut n0, &mut n1);
        }
        if n0 <= 1e-24 {
            break;
        }
        let q = (dot_f64(v1, v0) / n0).round();
        if q == 0.0 {
            break;
        }
        let cand: [f64; 3] = std::array::from_fn(|k| v1[k] - q * v0[k]);
        if dot_f64(cand, cand) < n1 * DECREASE {
            v1 = cand;
        } else {
            break;
        }
    }
    if dot_f64(v0, v0) > dot_f64(v1, v1) {
        (v1, v0)
    } else {
        (v0, v1)
    }
}

fn minimum_periodic_distance_1d(delta: [f64; 3], direct_sq: f64, v0: [f64; 3]) -> f64 {
    let n0 = dot_f64(v0, v0);
    if !n0.is_finite() || n0 <= 1e-24 {
        return direct_sq.sqrt();
    }
    let m = -(dot_f64(delta, v0) / n0).round();
    let mut min_d2 = direct_sq;
    for s in [-1.0, 0.0, 1.0] {
        let coeff = m + s;
        let d = std::array::from_fn(|k| delta[k] + coeff * v0[k]);
        min_d2 = min_d2.min(dot_f64(d, d));
    }
    min_d2.sqrt()
}

fn minimum_periodic_distance_2d(
    delta: [f64; 3],
    direct_sq: f64,
    v0: [f64; 3],
    v1: [f64; 3],
) -> f64 {
    let g00 = dot_f64(v0, v0);
    let g01 = dot_f64(v0, v1);
    let g11 = dot_f64(v1, v1);
    let det = g00 * g11 - g01 * g01;
    if !det.is_finite() || det <= 1e-24 {
        return minimum_periodic_distance_1d(delta, direct_sq, if g00 >= g11 { v0 } else { v1 });
    }
    let h0 = dot_f64(delta, v0);
    let h1 = dot_f64(delta, v1);
    let m0 = -((g11 * h0 - g01 * h1) / det).round();
    let m1 = -((g00 * h1 - g01 * h0) / det).round();
    let mut min_d2 = direct_sq;
    for s0 in [-1.0, 0.0, 1.0] {
        for s1 in [-1.0, 0.0, 1.0] {
            let (c0, c1) = (m0 + s0, m1 + s1);
            let d = std::array::from_fn(|k| delta[k] + c0 * v0[k] + c1 * v1[k]);
            min_d2 = min_d2.min(dot_f64(d, d));
        }
    }
    min_d2.sqrt()
}

fn minimum_periodic_distance_3d(
    delta: [f64; 3],
    direct_sq: f64,
    reduced_v: &[[f64; 3]; 3],
    inv_v: &[[f64; 3]; 3],
) -> f64 {
    let base = inv_v.map(|row| dot_f64(row, delta)).map(|x| x - x.round());
    let mut min_d2 = direct_sq;
    for s0 in [-1.0, 0.0, 1.0] {
        for s1 in [-1.0, 0.0, 1.0] {
            for s2 in [-1.0, 0.0, 1.0] {
                let d = lattice_cart(reduced_v, [base[0] + s0, base[1] + s1, base[2] + s2]);
                min_d2 = min_d2.min(dot_f64(d, d));
            }
        }
    }
    min_d2.sqrt()
}

enum PeriodicMetric {
    D1([f64; 3]),
    D2([f64; 3], [f64; 3]),
    D3([[f64; 3]; 3], [[f64; 3]; 3]),
}

pub(crate) fn has_periodic_wrap_jump(prev: &DisplayFrame, next: &DisplayFrame) -> bool {
    if prev.boundary.is_some() || next.boundary.is_some() || prev.atoms.len() != next.atoms.len() {
        return false;
    }
    let (Some(_), Some(cell)) = (prev.cell, next.cell) else {
        return false;
    };
    let Some(pbc) = next.pbc.or(prev.pbc) else {
        return false;
    };
    let active: Vec<[f64; 3]> = cell
        .into_iter()
        .zip(pbc)
        .filter(|&(_, is_pbc)| is_pbc)
        .map(|(row, _)| row.map(f64::from))
        .collect();
    let metric = match active.as_slice() {
        [] => return false,
        [v0] => PeriodicMetric::D1(*v0),
        [v0, v1] => {
            let (a, b) = reduce_lattice_basis_2d(*v0, *v1);
            PeriodicMetric::D2(a, b)
        }
        [_, _, _] => {
            let (reduced_v, _) = reduce_lattice_basis(&cell);
            let Some(inv_v) = invert_lattice(&reduced_v) else {
                return false;
            };
            PeriodicMetric::D3(reduced_v, inv_v)
        }
        _ => return false,
    };
    for (a, b) in prev.atoms.iter().zip(&next.atoms) {
        let delta = std::array::from_fn(|j| f64::from(b.position[j]) - f64::from(a.position[j]));
        let direct_sq = dot_f64(delta, delta);
        let direct = direct_sq.sqrt();
        if !direct.is_finite() || direct <= 0.05 {
            continue;
        }
        let min_img = match &metric {
            PeriodicMetric::D1(v0) => minimum_periodic_distance_1d(delta, direct_sq, *v0),
            PeriodicMetric::D2(v0, v1) => minimum_periodic_distance_2d(delta, direct_sq, *v0, *v1),
            PeriodicMetric::D3(rv, iv) => minimum_periodic_distance_3d(delta, direct_sq, rv, iv),
        };
        if min_img < 0.5 * direct && min_img + 0.05 < direct {
            return true;
        }
    }
    false
}

fn validate_cube_alignment(
    flag: &str,
    path: &Path,
    frame: &Frame,
    cube_atoms: &[Atom],
    grid: &CubeGrid,
) -> Result<(), String> {
    if frame.atoms.len() != cube_atoms.len() {
        return Err(format!(
            "{flag} file {} has {} atoms, expected {} to match loaded structure",
            path.display(), cube_atoms.len(), frame.atoms.len()
        ));
    }
    let periodic_basis = frame
        .cell
        .as_ref()
        .filter(|cell| frame.pbc == Some([true; 3]) && grid.matches_periodic_cell(cell))
        .and_then(|cell| {
            let (reduced_v, _) = reduce_lattice_basis(cell);
            invert_lattice(&reduced_v).map(|inv_v| (reduced_v, inv_v))
        });
    let tolerance = f64::from(CUBE_COORD_ATOL);
    for (idx, (atom, cube_atom)) in frame.atoms.iter().zip(cube_atoms).enumerate() {
        if atom.symbol != cube_atom.symbol {
            return Err(format!(
                "{flag} file {} element mismatch at atom #{}: {} vs {}",
                path.display(), idx + 1, cube_atom.symbol, atom.symbol
            ));
        }
        let delta = std::array::from_fn(|j| f64::from(atom.position[j]) - f64::from(cube_atom.position[j]));
        let direct_sq = dot_f64(delta, delta);
        let direct = direct_sq.sqrt();
        let offset = if !direct.is_finite() || direct <= tolerance {
            direct
        } else if let Some((reduced_v, inv_v)) = &periodic_basis {
            minimum_periodic_distance_3d(delta, direct_sq, reduced_v, inv_v)
        } else {
            direct
        };
        if !offset.is_finite() || offset > tolerance {
            return Err(format!(
                "{flag} file {} coordinate mismatch at atom #{} ({}): offset {offset:.6} A (tolerance {CUBE_COORD_ATOL} A)",
                path.display(), idx + 1, atom.symbol
            ));
        }
    }
    Ok(())
}

impl Scene {
    /// Synthetic geometry in [0, 1] cell coordinates and sinusoidal displacements
    /// for a window/animation check, not CP2K data.
    pub fn synthetic_demo() -> Self {
        let cell: [Point; 3] = [[3.6, 0.0, 0.0], [1.0, 2.8, 0.0], [0.2, 0.4, 2.8]];
        let o = elements::style_or_fallback("O");
        let h = elements::style_or_fallback("H");
        let atoms = vec![
            Atom {
                source_index: 1,
                shift: [0, 0, 0],
                symbol: "O".to_string(),
                position: [2.40, 1.60, 1.40],
                rgb: o.rgb,
                covalent_radius: o.covalent_radius,
                fixed: false,
                fixed_components: None,
                magnetization: None,
            },
            Atom {
                source_index: 2,
                shift: [0, 0, 0],
                symbol: "H".to_string(),
                position: [3.16, 1.01, 1.40],
                rgb: h.rgb,
                covalent_radius: h.covalent_radius,
                fixed: false,
                fixed_components: None,
                magnetization: None,
            },
            Atom {
                source_index: 3,
                shift: [0, 0, 0],
                symbol: "H".to_string(),
                position: [1.64, 1.01, 1.40],
                rgb: h.rgb,
                covalent_radius: h.covalent_radius,
                fixed: false,
                fixed_components: None,
                magnetization: None,
            },
        ];
        let modes = vec![VibrationMode {
            mode_id: 1,
            frequency_cm_1: 1595.0,
            displacements: vec![[0.0, -0.04, 0.0], [0.20, -0.16, 0.0], [-0.20, -0.16, 0.0]],
            synthetic: true,
        }];
        Self {
            title: "synthetic demo".to_string(),
            frames: vec![Frame {
                atoms,
                cell: Some(cell),
                pbc: Some([true, true, true]),
            }],
            modes,
            cube: None,
            color_cube: None,
            source_paths: Vec::new(),
        }
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let name_upper = path
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_uppercase())
            .unwrap_or_default();
        if matches!(name_upper.as_str(), "POSCAR" | "CONTCAR")
            || name_upper.starts_with("POSCAR.")
            || name_upper.starts_with("CONTCAR.")
        {
            return crate::formats::load_poscar_file(path);
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase());
        match ext.as_deref() {
            Some("inp" | "restart") => crate::cp2k::load_cp2k_file(path),
            Some("mol" | "molden") => crate::molden::load_molden_file(path),
            Some("cube" | "cub") => crate::cube::load_cube_file(path, None),
            Some("poscar" | "vasp") => crate::formats::load_poscar_file(path),
            Some("gjf" | "com") => crate::formats::load_gjf_file(path),
            Some("cif") => crate::formats::load_cif_file(path),
            Some("pdb") => crate::formats::load_pdb_file(path),
            Some("json") => {
                let text = fs::read_to_string(path)
                    .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
                let title = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("scene.json");
                Self::from_json_str(title, &text)
            }
            _ => {
                let text = fs::read_to_string(path)
                    .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
                let title = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("structure");
                Self::from_xyz_str(title, &text)
            }
        }
    }

    /// Merges cell, PBC, and optional fixed-atom flags from a companion `.inp`/`.restart`/`.extxyz`
    /// file after verifying identical atom count and element ordering.
    pub fn attach_reference_cell(&mut self, ref_path: &Path) -> Result<(), String> {
        let ref_scene = Self::from_file(ref_path)?;
        let ref_frame = ref_scene
            .frames
            .last()
            .ok_or_else(|| format!("--cell file {} has no frames", ref_path.display()))?;
        let has_ref_fixed = ref_frame.atoms.iter().any(|a| a.fixed);
        let has_ref_mag = ref_frame.atoms.iter().any(|a| a.magnetization.is_some());
        for frame in &mut self.frames {
            if frame.atoms.len() != ref_frame.atoms.len() {
                return Err(format!(
                    "--cell file {} has {} atoms, expected {} to match loaded structure",
                    ref_path.display(),
                    ref_frame.atoms.len(),
                    frame.atoms.len()
                ));
            }
            for (idx, (atom, ref_atom)) in frame.atoms.iter().zip(&ref_frame.atoms).enumerate() {
                if atom.symbol != ref_atom.symbol {
                    return Err(format!(
                        "--cell file {} element mismatch at atom #{}: {} vs {}",
                        ref_path.display(),
                        idx + 1,
                        ref_atom.symbol,
                        atom.symbol
                    ));
                }
            }
            if ref_frame.cell.is_some() {
                frame.cell = ref_frame.cell;
                frame.pbc = ref_frame.pbc;
            }
            if has_ref_fixed {
                for (atom, ref_atom) in frame.atoms.iter_mut().zip(&ref_frame.atoms) {
                    atom.fixed = ref_atom.fixed;
                    atom.fixed_components = ref_atom.fixed_components.clone();
                }
            }
            if has_ref_mag {
                for (atom, ref_atom) in frame.atoms.iter_mut().zip(&ref_frame.atoms) {
                    atom.magnetization = ref_atom.magnetization;
                }
            }
        }
        self.source_paths.extend(ref_scene.source_paths);
        self.update_cube_periodicity();
        Ok(())
    }

    #[allow(dead_code)] // Test compatibility helper for frame 0.
    fn update_cube_periodicity(&mut self) {
        self.update_cube_periodicity_for_frame(0);
    }

    fn update_cube_periodicity_for_frame(&mut self, frame_idx: usize) {
        if let Some(cube) = &mut self.cube {
            cube.periodic = self.frames.get(frame_idx).is_some_and(|frame| {
                frame.pbc == Some([true; 3])
                    && frame.cell.as_ref().is_some_and(|cell| cube.matches_periodic_cell(cell))
            });
        }
    }

    /// Re-evaluates periodic wrapping and atom alignment for an attached CUBE on `frame_idx`.
    pub fn sync_cube_for_frame(&mut self, frame_idx: usize) -> Result<(), String> {
        self.update_cube_periodicity_for_frame(frame_idx);
        let frame = self.cube_target_frame(frame_idx)?;
        if let Some(cube) = &self.cube {
            validate_cube_alignment("--cube", Path::new("attached CUBE"), frame, &cube.reference_atoms, cube)?;
        }
        if let Some(color_cube) = &self.color_cube {
            validate_cube_alignment(
                "--color-cube",
                Path::new("attached color CUBE"),
                frame,
                &color_cube.reference_atoms,
                color_cube,
            )?;
        }
        Ok(())
    }

    #[allow(dead_code)] // Compatibility wrapper that always computes bonds.
    pub fn build_display(
        &self,
        frame_idx: usize,
        boundary: Option<Boundary>,
        bond_cfg: &BondConfig,
        show_fixed: bool,
        wrap_periodic_cube: bool,
    ) -> DisplayFrame {
        self.build_display_with_bonds(frame_idx, boundary, Some(bond_cfg), show_fixed, wrap_periodic_cube)
    }

    /// Builds a display frame for `frame_idx`. Set `wrap_periodic_cube` when an aligned
    /// CUBE is visible so periodic atoms can be wrapped without an explicit boundary.
    pub fn build_display_with_bonds(
        &self,
        frame_idx: usize,
        boundary: Option<Boundary>,
        bond_cfg: Option<&BondConfig>,
        show_fixed: bool,
        wrap_periodic_cube: bool,
    ) -> DisplayFrame {
        let frame = &self.frames[frame_idx];
        if wrap_periodic_cube
            && boundary.is_none()
            && self.cube.as_ref().is_some_and(|c| c.periodic)
            && frame.pbc == Some([true; 3])
            && let Some(cell) = frame.cell
            && let Some(inv_cell) = invert_cell(&cell)
        {
            let mut atoms = Vec::with_capacity(frame.atoms.len());
            for atom in frame.atoms.iter().filter(|a| show_fixed || !a.fixed) {
                let raw_f = cart_to_frac(&inv_cell, atom.position);
                let wrapped = raw_f.map(|f| {
                    let f = f.rem_euclid(1.0);
                    // Tiny negative fractions can round up to 1.0 in rem_euclid.
                    if f >= 1.0 { 0.0 } else { f }
                });
                let mut img = atom.clone();
                if wrapped != raw_f {
                    img.position = frac_to_cart(&cell, wrapped);
                    img.shift = std::array::from_fn(|k| (wrapped[k] - raw_f[k]).round() as i32);
                }
                atoms.push(img);
            }
            let (bonds, bonds_truncated) = bond_cfg
                .map(|cfg| compute_periodic_bonds(&atoms, &cell, cfg))
                .unwrap_or_default();
            return DisplayFrame {
                atoms,
                bonds,
                bonds_truncated,
                periodic_cube_wrapped: true,
                cell: frame.cell,
                pbc: frame.pbc,
                boundary: None,
                truncated: false,
            };
        }
        frame.build_display_with_bonds(boundary, bond_cfg, show_fixed)
    }

    #[allow(dead_code)] // First-frame compatibility wrapper.
    pub fn attach_cube(&mut self, cube_path: &Path, length_unit: Option<LengthUnit>) -> Result<(), String> {
        self.attach_cube_for_frame(cube_path, length_unit, 0)
    }

    /// Attaches a volumetric CUBE grid aligned to the selected structure frame.
    pub fn attach_cube_for_frame(
        &mut self,
        cube_path: &Path,
        length_unit: Option<LengthUnit>,
        frame_idx: usize,
    ) -> Result<(), String> {
        let frame = self.cube_target_frame(frame_idx)?;
        let (cube_atoms, cube_grid) = crate::cube::load_cube_grid_only(cube_path, length_unit)?;
        validate_cube_alignment("--cube", cube_path, frame, &cube_atoms, &cube_grid)?;
        self.cube = Some(cube_grid);
        self.color_cube = None;
        self.update_cube_periodicity_for_frame(frame_idx);
        Ok(())
    }

    #[allow(dead_code)] // First-frame compatibility wrapper.
    pub fn attach_color_cube(&mut self, cube_path: &Path) -> Result<(), String> {
        self.attach_color_cube_for_frame(cube_path, 0)
    }

    /// Attaches a second CUBE scalar field to color-map onto the primary isosurface.
    pub fn attach_color_cube_for_frame(&mut self, cube_path: &Path, frame_idx: usize) -> Result<(), String> {
        let frame = self.cube_target_frame(frame_idx)?;
        let primary = self.cube.as_ref().ok_or_else(|| {
            "--color-cube requires a primary .cube file (positional or via --cube)".to_string()
        })?;
        let (cube_atoms, color_grid) = crate::cube::load_cube_grid_only(cube_path, None)?;
        if !primary.same_sampling_grid(&color_grid) {
            return Err(format!(
                "--color-cube file {} must match the primary CUBE sampling grid (dimensions, origin and step vectors)",
                cube_path.display()
            ));
        }
        validate_cube_alignment("--color-cube", cube_path, frame, &cube_atoms, &color_grid)?;
        self.color_cube = Some(color_grid);
        Ok(())
    }

    fn cube_target_frame(&self, frame_idx: usize) -> Result<&Frame, String> {
        self.frames.get(frame_idx).ok_or_else(|| {
            format!("CUBE attachment frame index {frame_idx} is out of range ({} frames)", self.frames.len())
        })
    }

    pub fn apply_fixed_spec(&mut self, spec: &str) -> Result<(), String> {
        for frame in &mut self.frames {
            let flags = parse_index_spec(spec, frame.atoms.len())?;
            for (atom, is_fixed) in frame.atoms.iter_mut().zip(flags) {
                atom.fixed = is_fixed;
                atom.fixed_components = is_fixed.then(|| "XYZ".to_string());
            }
        }
        Ok(())
    }

    pub fn from_xyz_str(title: &str, text: &str) -> Result<Self, String> {
        let frames = parse_xyz_frames_with_resolver(text, false, |tok, line_no| {
            elements::lookup(tok)
                .map(|style| (style, None))
                .ok_or_else(|| format!("unsupported element symbol {tok:?} at line {line_no}"))
        })?;
        Ok(Self {
            title: title.to_string(),
            frames,
            modes: Vec::new(),
            cube: None,
            color_cube: None,
            source_paths: Vec::new(),
        })
    }

    /// Loads a read-only `cp2kkit-viewer-scene-v1` JSON document with optional
    /// cell/pbc, fixed-atom flags, and vibrational normal modes (full or sparse).
    pub fn from_json_str(fallback_title: &str, text: &str) -> Result<Self, String> {
        let root = json::parse(text)?;
        if root.as_object().is_none() {
            return Err("viewer scene JSON root must be an object".to_string());
        }
        let schema = root
            .get("schema")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| "missing string field \"schema\"".to_string())?;
        if schema != "cp2kkit-viewer-scene-v1" {
            return Err(format!(
                "unsupported viewer scene schema {schema:?} (expected \"cp2kkit-viewer-scene-v1\")"
            ));
        }
        let title = root
            .get("title")
            .and_then(JsonValue::as_str)
            .unwrap_or(fallback_title)
            .to_string();

        let atoms_json = root
            .get("atoms")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| "missing array field \"atoms\"".to_string())?;
        if atoms_json.is_empty() {
            return Err("viewer scene \"atoms\" must be non-empty".to_string());
        }
        let mut atoms = Vec::with_capacity(atoms_json.len());
        for (idx, item) in atoms_json.iter().enumerate() {
            let sym = item
                .get("symbol")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| format!("atom #{} missing string \"symbol\"", idx + 1))?;
            let style = elements::lookup(sym)
                .ok_or_else(|| format!("atom #{} has unsupported element {sym:?}", idx + 1))?;
            let pos = parse_json_point(
                item.get("position")
                    .ok_or_else(|| format!("atom #{} missing \"position\"", idx + 1))?,
                &format!("atom #{} position", idx + 1),
            )?;
            let fixed = match item.get("fixed") {
                None | Some(JsonValue::Null) => false,
                Some(v) => v
                    .as_bool()
                    .ok_or_else(|| format!("atom #{} \"fixed\" must be boolean", idx + 1))?,
            };
            atoms.push(Atom {
                source_index: idx + 1,
                shift: [0, 0, 0],
                symbol: style.symbol.to_string(),
                position: pos,
                rgb: style.rgb,
                covalent_radius: style.covalent_radius,
                fixed,
                fixed_components: fixed.then(|| "XYZ".to_string()),
                magnetization: None,
            });
        }

        let cell = match root.get("cell") {
            None | Some(JsonValue::Null) => None,
            Some(v) => {
                let rows = v
                    .as_array()
                    .ok_or_else(|| "\"cell\" must be a 3x3 array or null".to_string())?;
                if rows.len() != 3 {
                    return Err("\"cell\" requires 3 lattice vectors".to_string());
                }
                let cell = [
                    parse_json_point(&rows[0], "cell[0]")?,
                    parse_json_point(&rows[1], "cell[1]")?,
                    parse_json_point(&rows[2], "cell[2]")?,
                ];
                check_cell(&cell, 1)?;
                Some(cell)
            }
        };

        let pbc = match root.get("pbc") {
            None | Some(JsonValue::Null) => None,
            Some(v) => {
                let flags = v
                    .as_array()
                    .ok_or_else(|| "\"pbc\" must be a 3-boolean array or null".to_string())?;
                if flags.len() != 3 {
                    return Err("\"pbc\" requires 3 boolean flags".to_string());
                }
                let arr = [
                    flags[0]
                        .as_bool()
                        .ok_or_else(|| "\"pbc[0]\" must be boolean".to_string())?,
                    flags[1]
                        .as_bool()
                        .ok_or_else(|| "\"pbc[1]\" must be boolean".to_string())?,
                    flags[2]
                        .as_bool()
                        .ok_or_else(|| "\"pbc[2]\" must be boolean".to_string())?,
                ];
                if arr.iter().any(|&f| f) && cell.is_none() {
                    return Err("periodic JSON scene has no \"cell\"".to_string());
                }
                Some(arr)
            }
        };

        let mut modes = Vec::new();
        if let Some(modes_val) = root.get("modes")
            && !matches!(modes_val, JsonValue::Null)
        {
            let mode_arr = modes_val
                .as_array()
                .ok_or_else(|| "\"modes\" must be an array".to_string())?;
            for (m_idx, item) in mode_arr.iter().enumerate() {
                let mode_id = item
                    .get("mode_id")
                    .and_then(JsonValue::as_usize)
                    .unwrap_or(m_idx + 1);
                let frequency_cm_1 = item
                    .get("frequency_cm_1")
                    .and_then(JsonValue::as_f32)
                    .ok_or_else(|| {
                        format!("mode #{} missing finite \"frequency_cm_1\"", m_idx + 1)
                    })?;
                let disp_arr = item
                    .get("displacements")
                    .and_then(JsonValue::as_array)
                    .ok_or_else(|| format!("mode #{} missing \"displacements\"", m_idx + 1))?;
                let mut displacements = vec![[0.0_f32; 3]; atoms.len()];
                if disp_arr.len() == atoms.len()
                    && disp_arr.first().and_then(JsonValue::as_array).is_some()
                {
                    for (a_idx, vec_val) in disp_arr.iter().enumerate() {
                        displacements[a_idx] = parse_json_point(
                            vec_val,
                            &format!("mode #{} displacement[{}]", m_idx + 1, a_idx + 1),
                        )?;
                    }
                } else {
                    // Sparse partial-Hessian displacement records: [{"atom_index": 181, "vector": [dx, dy, dz]}]
                    for (e_idx, entry) in disp_arr.iter().enumerate() {
                        let atom_index = entry
                            .get("atom_index")
                            .and_then(JsonValue::as_usize)
                            .ok_or_else(|| {
                                format!(
                                    "mode #{} sparse displacement[{}] missing 1-based \"atom_index\"",
                                    m_idx + 1,
                                    e_idx
                                )
                            })?;
                        if atom_index == 0 || atom_index > atoms.len() {
                            return Err(format!(
                                "mode #{} atom_index {} out of 1..={}",
                                m_idx + 1,
                                atom_index,
                                atoms.len()
                            ));
                        }
                        let vec_val = entry.get("vector").ok_or_else(|| {
                            format!(
                                "mode #{} sparse displacement[{}] missing \"vector\"",
                                m_idx + 1,
                                e_idx
                            )
                        })?;
                        displacements[atom_index - 1] = parse_json_point(
                            vec_val,
                            &format!("mode #{} atom {} vector", m_idx + 1, atom_index),
                        )?;
                    }
                }
                modes.push(VibrationMode {
                    mode_id,
                    frequency_cm_1,
                    displacements,
                    synthetic: false,
                });
            }
        }

        Ok(Self {
            title,
            frames: vec![Frame { atoms, cell, pbc }],
            modes,
            cube: None,
            color_cube: None,
            source_paths: Vec::new(),
        })
    }
}

fn parse_json_point(val: &JsonValue, ctx: &str) -> Result<Point, String> {
    let arr = val
        .as_array()
        .ok_or_else(|| format!("{ctx} must be a 3-number array"))?;
    if arr.len() != 3 {
        return Err(format!("{ctx} must contain 3 numbers"));
    }
    Ok([
        arr[0]
            .as_f32()
            .ok_or_else(|| format!("{ctx}[0] must be a finite number"))?,
        arr[1]
            .as_f32()
            .ok_or_else(|| format!("{ctx}[1] must be a finite number"))?,
        arr[2]
            .as_f32()
            .ok_or_else(|| format!("{ctx}[2] must be a finite number"))?,
    ])
}

fn max_present_cutoff(atoms: &[Atom], cfg: &BondConfig, allow_self_pairs: bool) -> f64 {
    let mut elements: BTreeMap<&str, (&Atom, usize)> = BTreeMap::new();
    for atom in atoms {
        if !allow_self_pairs && !atom.position.iter().all(|x| x.is_finite()) {
            continue;
        }
        elements
            .entry(atom.symbol.as_str())
            .and_modify(|(_, count)| *count += 1)
            .or_insert((atom, 1));
    }
    let representatives: Vec<_> = elements.into_values().collect();
    let mut actual_r_max = 0.0_f64;
    for (i, &(a, count_a)) in representatives.iter().enumerate() {
        // Lone elements can bond only to their periodic images.
        let start = if allow_self_pairs || count_a >= 2 { i } else { i + 1 };
        for &(b, _) in &representatives[start..] {
            if let Some((_, hi)) = cfg.effective_range(a, b) {
                actual_r_max = actual_r_max.max(f64::from(hi));
            }
        }
    }
    actual_r_max
}

#[allow(dead_code)] // Compatibility wrapper for callers that do not need the truncation flag.
pub fn compute_bonds(atoms: &[Atom], cfg: &BondConfig) -> Vec<Bond> {
    compute_bonds_bounded(atoms, cfg).0
}

/// Spatial-grid bond perception using Cordero (2008) radii and optional pair overrides.
pub fn compute_bonds_bounded(atoms: &[Atom], cfg: &BondConfig) -> (Vec<Bond>, bool) {
    compute_bonds_with_limits(atoms, cfg, MAX_DISPLAY_BONDS, MAX_BOND_CANDIDATE_CHECKS)
}

pub(crate) fn compute_bonds_with_limits(
    atoms: &[Atom],
    cfg: &BondConfig,
    max_bonds: usize,
    max_checks: usize,
) -> (Vec<Bond>, bool) {
    if atoms.len() < 2 {
        return (Vec::new(), false);
    }
    let actual_r_max = max_present_cutoff(atoms, cfg, false);
    if actual_r_max <= 0.0 {
        return (Vec::new(), false);
    }
    let cell_size = actual_r_max.max(0.5);
    let key = |p: Point| p.map(|x| (f64::from(x) / cell_size).floor() as i64);
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let mut bonds_truncated = false;
    for (idx, atom) in atoms.iter().enumerate() {
        if !atom.position.iter().all(|x| x.is_finite()) {
            bonds_truncated = true;
            continue;
        }
        grid.entry(key(atom.position)).or_default().push(idx);
    }

    let mut bonds = Vec::new();
    let mut candidate_checks = 0;
    'search: for (i, ai) in atoms.iter().enumerate() {
        if !ai.position.iter().all(|x| x.is_finite()) {
            continue;
        }
        let [gx, gy, gz] = key(ai.position);
        for ox in -1..=1 {
            for oy in -1..=1 {
                for oz in -1..=1 {
                    let (Some(x), Some(y), Some(z)) = (gx.checked_add(ox), gy.checked_add(oy), gz.checked_add(oz)) else {
                        continue;
                    };
                    let Some(bucket) = grid.get(&[x, y, z]) else {
                        continue;
                    };
                    let start = bucket.partition_point(|&j| j <= i);
                    for &j in &bucket[start..] {
                        if candidate_checks >= max_checks {
                            bonds_truncated = true;
                            break 'search;
                        }
                        candidate_checks += 1;
                        let aj = &atoms[j];
                        let Some((lo, hi)) = cfg.effective_range(ai, aj) else {
                            continue;
                        };
                        let d = std::array::from_fn(|k| f64::from(aj.position[k]) - f64::from(ai.position[k]));
                        let d2 = dot_f64(d, d);
                        let (lo, hi) = (f64::from(lo), f64::from(hi));
                        if d2 >= lo * lo && d2 <= hi * hi {
                            if bonds.len() >= max_bonds {
                                bonds_truncated = true;
                                break 'search;
                            }
                            bonds.push(Bond { a: i, b: j, shift: [0; 3] });
                        }
                    }
                }
            }
        }
    }
    bonds.sort_unstable_by_key(|b| (b.a, b.b));
    (bonds, bonds_truncated)
}

fn integer_i64(x: f64) -> Option<i64> {
    // i64::MAX rounds up to 2^63 as f64, so the upper bound is exclusive.
    (i64::MIN as f64..-(i64::MIN as f64)).contains(&x).then_some(x as i64)
}

fn subtract_basis_rows(
    mut row: [i64; 3],
    basis: &[[i64; 3]],
    coeffs: &[f64],
) -> Option<[i64; 3]> {
    for (&other, &coeff) in basis.iter().zip(coeffs) {
        let coeff = integer_i64(coeff)?;
        for (x, y) in row.iter_mut().zip(other) {
            *x = x.checked_sub(coeff.checked_mul(y)?)?;
        }
    }
    Some(row)
}

/// Reduce by row permutations and integer row additions, preserving the lattice.
fn reduce_lattice_basis(cell: &[Point; 3]) -> ([[f64; 3]; 3], [[i64; 3]; 3]) {
    let cell = cell.map(|row| row.map(f64::from));
    let norm2 = |v| dot_f64(v, v);
    let cart = |u: [i64; 3]| lattice_cart(&cell, u.map(|x| x as f64));
    let mut u = [[1_i64, 0, 0], [0, 1, 0], [0, 0, 1]];
    let mut v = cell;
    const DECREASE: f64 = 1.0 - 1e-12;
    'reduce: for _ in 0..64 {
        let mut order = [0, 1, 2];
        order.sort_by(|&i, &j| norm2(v[i]).total_cmp(&norm2(v[j])));
        u = order.map(|i| u[i]);
        v = order.map(|i| v[i]);
        let g00 = norm2(v[0]);
        if g00 <= 1e-24 {
            break;
        }
        let mut changed = false;
        let q = (dot_f64(v[1], v[0]) / g00).round();
        let Some(row) = subtract_basis_rows(u[1], &u[..1], &[q]) else {
            break;
        };
        let candidate = cart(row);
        if norm2(candidate) < norm2(v[1]) * DECREASE {
            u[1] = row;
            v[1] = candidate;
            changed = true;
        }

        let g01 = dot_f64(v[0], v[1]);
        let g11 = norm2(v[1]);
        let det = g00 * g11 - g01 * g01;
        if det > 0.0 {
            let h0 = dot_f64(v[0], v[2]);
            let h1 = dot_f64(v[1], v[2]);
            let c0 = ((g11 * h0 - g01 * h1) / det).floor();
            let c1 = ((g00 * h1 - g01 * h0) / det).floor();
            let mut best_n2 = norm2(v[2]) * DECREASE;
            let original = u[2];
            for q0 in [c0, c0 + 1.0] {
                for q1 in [c1, c1 + 1.0] {
                    let Some(row) = subtract_basis_rows(original, &u[..2], &[q0, q1]) else {
                        break 'reduce;
                    };
                    let candidate = cart(row);
                    let n2 = norm2(candidate);
                    if n2 < best_n2 {
                        best_n2 = n2;
                        u[2] = row;
                        v[2] = candidate;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    (v, u)
}

fn wrap_reduced(position: Point, inv: &[[f64; 3]; 3], basis: &[[f64; 3]; 3]) -> Option<([i64; 3], [f64; 3])> {
    let f = inv.map(|row| dot_f64(row, position.map(f64::from)));
    let mut k = [0; 3];
    let mut wrapped = [0.0; 3];
    for axis in 0..3 {
        let floor = f[axis].floor();
        k[axis] = integer_i64(floor)?;
        let frac = f[axis] - floor;
        if frac >= 1.0 {
            // A tiny negative fraction can round up to 1.0 after subtraction.
            k[axis] = k[axis].checked_add(1)?;
        } else {
            wrapped[axis] = frac;
        }
    }
    Some((k, lattice_cart(basis, wrapped)))
}

fn original_bond_shift(s: [i64; 3], ki: [i64; 3], kj: [i64; 3], u: &[[i64; 3]; 3]) -> Option<[i32; 3]> {
    let mut shift = [0; 3];
    let mut d = [0; 3];
    for r in 0..3 {
        d[r] = ki[r].checked_sub(kj[r])?.checked_add(s[r])?;
    }
    for (m, value) in shift.iter_mut().enumerate() {
        let component = d.into_iter().zip(u).try_fold(0_i64, |acc, (dr, row)| {
            acc.checked_add(dr.checked_mul(row[m])?)
        })?;
        *value = i32::try_from(component).ok()?;
    }
    Some(shift)
}

/// Find bonds in a reduced basis, then express their shifts in the display cell.
fn compute_periodic_bonds(atoms: &[Atom], cell: &[Point; 3], cfg: &BondConfig) -> (Vec<Bond>, bool) {
    compute_periodic_bonds_with_limits(atoms, cell, cfg, MAX_DISPLAY_BONDS, MAX_BOND_CANDIDATE_CHECKS)
}

pub(crate) fn compute_periodic_bonds_with_limits(
    atoms: &[Atom],
    cell: &[Point; 3],
    cfg: &BondConfig,
    max_bonds: usize,
    max_checks: usize,
) -> (Vec<Bond>, bool) {
    let actual_r_max = max_present_cutoff(atoms, cfg, true);
    if actual_r_max <= 0.0 {
        return (Vec::new(), false);
    }
    let (v, u) = reduce_lattice_basis(cell);
    let Some(inv_v) = invert_lattice(&v) else {
        return compute_bonds_with_limits(atoms, cfg, max_bonds, max_checks);
    };

    let cell_size = actual_r_max.max(0.5);
    let key = |p: [f64; 3]| p.map(|x| (x / cell_size).floor() as i64);
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let mut min_w = [f64::INFINITY; 3];
    let mut max_w = [f64::NEG_INFINITY; 3];
    let mut bonds_truncated = false;
    let wrapped: Vec<_> = atoms.iter().map(|a| wrap_reduced(a.position, &inv_v, &v)).collect();
    for (i, item) in wrapped.iter().enumerate() {
        let Some((_, w)) = *item else {
            bonds_truncated = true;
            continue;
        };
        grid.entry(key(w)).or_default().push(i);
        for ((lo, hi), x) in min_w.iter_mut().zip(&mut max_w).zip(w) {
            *lo = lo.min(x);
            *hi = hi.max(x);
        }
    }

    // Wrapped fractional differences contribute less than one unit per axis.
    // The rest of the shift is bounded by the cutoff projected onto each inverse row.
    const MAX_REDUCED_SHIFT_PER_AXIS: i64 = 16;
    let [ma, mb, mc] = inv_v.map(|row| {
        let needed = (dot_f64(row, row).sqrt() * actual_r_max + 1.0).ceil();
        if !needed.is_finite() || needed > MAX_REDUCED_SHIFT_PER_AXIS as f64 {
            bonds_truncated = true;
            MAX_REDUCED_SHIFT_PER_AXIS
        } else {
            needed as i64
        }
    });
    let mut shifts = Vec::new();
    for na in -ma..=ma {
        for nb in -mb..=mb {
            for nc in -mc..=mc {
                let s = [na, nb, nc];
                let lat_v = lattice_cart(&v, s.map(|n| n as f64));
                if (0..3).all(|k| lat_v[k].abs() <= max_w[k] - min_w[k] + actual_r_max) {
                    shifts.push((s, lat_v, dot_f64(lat_v, lat_v)));
                }
            }
        }
    }
    // Prioritize local bonds if the search has to stop early.
    shifts.sort_unstable_by(|(s, _, norm2), (other_s, _, other_norm2)| {
        norm2.total_cmp(other_norm2).then_with(|| s.cmp(other_s))
    });

    let mut bonds = Vec::new();
    let mut candidate_checks = 0;
    'search: for (s, lat_v, _) in shifts {
        for (i, item) in wrapped.iter().enumerate() {
            let Some((ki, wi)) = *item else { continue };
            let target = std::array::from_fn(|k| wi[k] - lat_v[k]);
            if (0..3).any(|k| target[k] < min_w[k] - actual_r_max || target[k] > max_w[k] + actual_r_max) {
                continue;
            }
            let [gx, gy, gz] = key(target);
            for ox in -1..=1 {
                for oy in -1..=1 {
                    for oz in -1..=1 {
                        let (Some(x), Some(y), Some(z)) = (gx.checked_add(ox), gy.checked_add(oy), gz.checked_add(oz)) else {
                            continue;
                        };
                        let Some(bucket) = grid.get(&[x, y, z]) else {
                            continue;
                        };
                        let start = bucket.partition_point(|&j| j < i);
                        for &j in &bucket[start..] {
                            if i == j && s == [0; 3] {
                                continue;
                            }
                            if candidate_checks >= max_checks {
                                bonds_truncated = true;
                                break 'search;
                            }
                            candidate_checks += 1;
                            let Some((lo, hi)) = cfg.effective_range(&atoms[i], &atoms[j]) else {
                                continue;
                            };
                            let (kj, wj) = wrapped[j].expect("only wrapped atoms are in the grid");
                            let d = std::array::from_fn(|k| (wj[k] + lat_v[k]) - wi[k]);
                            let d2 = dot_f64(d, d);
                            let (lo, hi) = (f64::from(lo), f64::from(hi));
                            if d2 < lo * lo || d2 > hi * hi {
                                continue;
                            }
                            let Some(shift) = original_bond_shift(s, ki, kj, &u) else {
                                bonds_truncated = true;
                                continue;
                            };
                            if i < j || shift > [0; 3] {
                                if bonds.len() >= max_bonds {
                                    bonds_truncated = true;
                                    break 'search;
                                }
                                bonds.push(Bond { a: i, b: j, shift });
                            }
                        }
                    }
                }
            }
        }
    }
    bonds.sort_unstable_by_key(|b| (b.a, b.b, b.shift));
    (bonds, bonds_truncated)
}

pub(crate) fn parse_xyz_frames_with_resolver<F>(
    text: &str,
    first_only: bool,
    mut resolve_species: F,
) -> Result<Vec<Frame>, String>
where
    F: FnMut(&str, usize) -> Result<(&'static elements::ElementStyle, Option<f32>), String>,
{
    let lines: Vec<&str> = text.lines().collect();
    let mut frames = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim().is_empty() {
            i += 1;
            continue;
        }
        let count: usize = lines[i]
            .trim()
            .parse()
            .map_err(|_| format!("invalid XYZ atom count at line {}", i + 1))?;
        if count == 0 || i + 1 >= lines.len() || count > lines.len() - i - 2 {
            return Err(format!("empty or truncated XYZ frame at line {}", i + 1));
        }
        let comment = lines[i + 1];
        let (cell, pbc) = parse_extxyz_header(comment, i + 2)?;
        let columns = extxyz_columns(comment, i + 2)?;
        let mut atoms = Vec::with_capacity(count);
        for offset in 0..count {
            let line_no = i + 3 + offset;
            let row = lines[i + 2 + offset];
            let fields: Vec<&str> = row.split_whitespace().collect();
            let (species, pos, valid) = match columns {
                Some((species, pos, width)) => (species, pos, fields.len() == width),
                None => (0, 1, fields.len() >= 4),
            };
            if !valid {
                return Err(format!("malformed XYZ atom record at line {line_no}: {row}"));
            }
            let (style, magnetization) = resolve_species(fields[species], line_no)?;
            let x = parse_finite_f32(fields[pos], line_no)?;
            let y = parse_finite_f32(fields[pos + 1], line_no)?;
            let z = parse_finite_f32(fields[pos + 2], line_no)?;
            atoms.push(Atom {
                source_index: offset + 1,
                shift: [0, 0, 0],
                symbol: style.symbol.to_string(),
                position: [x, y, z],
                rgb: style.rgb,
                covalent_radius: style.covalent_radius,
                fixed: false,
                fixed_components: None,
                magnetization,
            });
        }
        frames.push(Frame { atoms, cell, pbc });
        if first_only {
            break;
        }
        i += 2 + count;
    }
    if frames.is_empty() {
        return Err("no XYZ frames found".to_string());
    }
    Ok(frames)
}

fn parse_finite_f32(token: &str, line_no: usize) -> Result<f32, String> {
    let normalized = if token.contains(['D', 'd']) {
        token.replace(['D', 'd'], "e")
    } else {
        token.to_string()
    };
    let val: f32 = normalized
        .parse()
        .map_err(|_| format!("invalid numeric value {token:?} at line {line_no}"))?;
    if !val.is_finite() {
        return Err(format!("non-finite numeric value {token:?} at line {line_no}"));
    }
    Ok(val)
}

fn extxyz_attr<'a>(
    comment: &'a str,
    key: &str,
    require_quotes: bool,
) -> Result<Option<&'a str>, String> {
    let (mut quoted, mut escaped) = (false, false);
    let mut fields = comment
        .split(|ch: char| {
            if escaped {
                escaped = false;
            } else if quoted && ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = !quoted;
            }
            ch.is_whitespace() && !quoted
        })
        .filter(|s| !s.is_empty())
        .peekable();
    let mut found = None;
    while let Some(field) = fields.next() {
        let (name, mut value) = if let Some(pair) = field.split_once('=') {
            pair
        } else if let Some(rest) = fields.peek().and_then(|s| s.strip_prefix('=')) {
            fields.next();
            (field, rest)
        } else {
            continue;
        };
        if value.is_empty() {
            value = fields.next().unwrap_or("");
        }
        if !name.eq_ignore_ascii_case(key) {
            continue;
        }
        if found.is_some() {
            return Err(format!("duplicate extXYZ {key} attribute"));
        }
        if value.starts_with('"') || require_quotes {
            value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'))
                .ok_or_else(|| format!("malformed extXYZ {key} attribute (expected quotes)"))?;
        }
        found = Some(value);
    }
    Ok(found)
}

fn extxyz_columns(comment: &str, line_no: usize) -> Result<Option<(usize, usize, usize)>, String> {
    let Some(spec) = extxyz_attr(comment, "Properties", false)? else {
        return Ok(None);
    };
    let (mut species, mut pos, mut width) = (None, None, 0usize);
    let mut fields = spec.split(':');
    let invalid = || format!("invalid extXYZ Properties at line {line_no}: {spec:?}");
    while let Some(name) = fields.next() {
        let kind = fields.next().ok_or_else(invalid)?;
        let size: usize = fields.next().ok_or_else(invalid)?.parse().map_err(|_| invalid())?;
        if name.is_empty() || !matches!(kind, "S" | "I" | "R" | "L") || size == 0 {
            return Err(invalid());
        }
        match name {
            "species" if species.is_none() && kind == "S" && size == 1 => species = Some(width),
            "pos" if pos.is_none() && kind == "R" && size == 3 => pos = Some(width),
            "species" | "pos" => return Err(invalid()),
            _ => {}
        }
        width = width.checked_add(size).ok_or_else(invalid)?;
    }
    let (Some(species), Some(pos)) = (species, pos) else {
        return Err(format!("extXYZ Properties at line {line_no} must declare species:S:1 and pos:R:3"));
    };
    Ok(Some((species, pos, width)))
}

fn parse_extxyz_header(
    comment: &str,
    line_no: usize,
) -> Result<(Option<[Point; 3]>, Option<[bool; 3]>), String> {
    let cell = if let Some(raw) = extxyz_attr(comment, "Lattice", true)? {
        let tokens: Vec<&str> = raw.split_whitespace().collect();
        if tokens.len() != 9 {
            return Err(format!(
                "extXYZ Lattice at line {line_no} requires 9 angstrom values, got {}",
                tokens.len()
            ));
        }
        let mut vals = [0.0_f32; 9];
        for (idx, tok) in tokens.iter().enumerate() {
            vals[idx] = parse_finite_f32(tok, line_no)?;
        }
        let cell = [
            [vals[0], vals[1], vals[2]],
            [vals[3], vals[4], vals[5]],
            [vals[6], vals[7], vals[8]],
        ];
        check_cell(&cell, line_no)?;
        Some(cell)
    } else {
        None
    };

    let pbc = if let Some(raw) = extxyz_attr(comment, "pbc", true)? {
        let tokens: Vec<&str> = raw.split_whitespace().collect();
        if tokens.len() != 3 {
            return Err(format!(
                "extXYZ pbc at line {line_no} requires 3 flags, got {}",
                tokens.len()
            ));
        }
        let mut flags = [false; 3];
        for (idx, tok) in tokens.iter().enumerate() {
            flags[idx] = match tok.to_ascii_uppercase().as_str() {
                "T" | "TRUE" | "1" => true,
                "F" | "FALSE" | "0" => false,
                _ => {
                    return Err(format!(
                        "invalid extXYZ pbc flag {tok:?} at line {line_no}"
                    ));
                }
            };
        }
        if flags.iter().any(|&f| f) && cell.is_none() {
            return Err(format!("periodic extXYZ at line {line_no} has no Lattice"));
        }
        Some(flags)
    } else {
        cell.map(|_| [true, true, true])
    };

    Ok((cell, pbc))
}

fn check_cell(cell: &[Point; 3], line_no: usize) -> Result<(), String> {
    let [a, b, c] = *cell;
    let det = a[0] * (b[1] * c[2] - b[2] * c[1])
        - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0]);
    if !det.is_finite() || det.abs() < 1e-12 {
        return Err(format!("singular or invalid Lattice at line {line_no}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn standalone_xyz_still_validates_all_frames_with_exact_case() {
        use super::Scene;

        let xyz = "\n1\nfirst\nFe 0 0 0\n\n1\nsecond\nfe 1 0 0\n";
        assert_eq!(
            Scene::from_xyz_str("test.xyz", xyz).unwrap_err(),
            "unsupported element symbol \"fe\" at line 8"
        );
        assert_eq!(
            Scene::from_xyz_str("test.xyz", "\n \n").unwrap_err(),
            "no XYZ frames found"
        );
    }

    #[test]
    fn cube_wrap_requires_matching_xyz_cell() {
        let text = include_bytes!("../tests/fixtures/cp2kkit-diff-angstrom.cube");
        let mut scene = crate::cube::parse_cube_bytes("test.cube", text, None).unwrap();
        scene.frames[0].cell = Some([[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]]);
        scene.frames[0].pbc = Some([true, true, false]);
        scene.update_cube_periodicity();
        assert!(!scene.cube.as_ref().unwrap().periodic);
        scene.frames[0].pbc = Some([true; 3]);
        scene.update_cube_periodicity();
        assert!(scene.cube.as_ref().unwrap().periodic);
        scene.frames[0].cell.as_mut().unwrap()[2][2] = 2.1;
        scene.update_cube_periodicity();
        assert!(!scene.cube.as_ref().unwrap().periodic);
        scene.frames.clear();
        scene.update_cube_periodicity();
        assert!(!scene.cube.as_ref().unwrap().periodic);
    }

    #[test]
    fn attach_cube_validates_selected_frame_and_periodic_images() {
        use super::Scene;
        use std::path::Path;

        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp2kkit-diff-angstrom.cube");
        let xyz = "1\nshifted\nH 10.25 0.5 0.75\n1\nwithin tolerance\nH 0.259 0.5 0.75\n";
        let mut scene = Scene::from_xyz_str("test.xyz", xyz).unwrap();
        let err = scene.attach_cube_for_frame(&path, None, 0).unwrap_err();
        assert!(err.contains("atom #1 (H): offset 10.000000 A (tolerance 0.01 A)"), "{err}");
        assert!(scene.cube.is_none());
        scene.attach_cube_for_frame(&path, None, 1).unwrap();
        scene.attach_color_cube_for_frame(&path, 1).unwrap();
        assert!(scene.attach_color_cube_for_frame(&path, 0).unwrap_err().contains("--color-cube"));
        assert!(scene.attach_cube_for_frame(&path, None, 2).unwrap_err().contains("out of range"));

        scene.frames[0].cell = Some([[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]]);
        scene.frames[0].pbc = Some([true, true, false]);
        assert!(scene.attach_cube_for_frame(&path, None, 0).is_err());
        scene.frames[0].pbc = Some([true; 3]);
        scene.attach_cube_for_frame(&path, None, 0).unwrap();
        scene.frames[0].cell.as_mut().unwrap()[0][0] = 2.1;
        assert!(scene.attach_cube_for_frame(&path, None, 0).is_err());

        scene.frames[1].atoms[0].position[0] = f32::NAN;
        assert!(scene.attach_cube_for_frame(&path, None, 1).unwrap_err().contains("offset NaN"));
    }

    #[test]
    fn strongly_sheared_cube_alignment_accepts_small_cartesian_offsets() {
        use super::Scene;

        let header = "1\nLattice=\"2.5 0 0 625 2.5 0 0 0 6\" pbc=\"T T T\"\n";
        let xyz = format!(
            "{header}H 0.25 0.506 0.75\n{header}H 625.25 3.006 0.75\n\
             {header}H 0.25 0.511 0.75\n{header}H 625.25 3.011 0.75\n"
        );
        let mut scene = Scene::from_xyz_str("sheared.extxyz", &xyz).unwrap();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
        let path = std::env::temp_dir().join(format!(
            "cp2kkit_sheared_alignment_{}_{}.cube", std::process::id(), now.as_nanos()
        ));
        let cube = "Sheared cell\nAngstrom units\n1 0 0 0\n\
            -2 1.25 0 0\n-2 312.5 1.25 0\n-2 0 0 3\n1 0 0.25 0.5 0.75\n0 0 0 0 0 0 0 0\n";
        std::fs::write(&path, cube).unwrap();
        let attached = [0, 1, 2, 3].map(|idx| scene.attach_cube_for_frame(&path, None, idx));
        std::fs::remove_file(&path).unwrap();
        assert!(scene.cube.as_ref().unwrap().periodic);
        for (idx, result) in attached.into_iter().enumerate() {
            let synced = scene.sync_cube_for_frame(idx);
            for result in [result, synced] {
                if idx < 2 {
                    result.unwrap();
                } else {
                    assert!(result.unwrap_err().contains("offset 0.011000 A"));
                }
            }
        }
    }

    #[test]
    fn attach_color_cube_requires_matching_sampling_grid() {
        let text = include_str!("../tests/fixtures/cp2kkit-diff-angstrom.cube");
        let unique = format!(
            "{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let match_path = std::env::temp_dir().join(format!("cp2kkit_color_match_{unique}.cube"));
        let shift_path = std::env::temp_dir().join(format!("cp2kkit_color_shift_{unique}.cube"));
        std::fs::write(&match_path, text).unwrap();
        std::fs::write(&shift_path, text.replacen("1 0 0 0", "1 10 0 0", 1)).unwrap();

        let mut scene = crate::cube::parse_cube_bytes("test.cube", text.as_bytes(), None).unwrap();
        let err = scene.attach_color_cube(&shift_path).unwrap_err();
        assert!(err.contains("must match the primary CUBE sampling grid"), "{err}");
        assert!(scene.color_cube.is_none());

        scene.attach_color_cube(&match_path).unwrap();
        assert!(scene.color_cube.is_some());

        let _ = std::fs::remove_file(&match_path);
        let _ = std::fs::remove_file(&shift_path);
    }

    #[test]
    fn exact_max_display_atoms_is_not_truncated() {
        let mut frame = super::Frame {
            atoms: Vec::new(),
            cell: Some([[10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]]),
            pbc: Some([true; 3]),
        };
        let style = crate::elements::style_or_fallback("H");
        for i in 0..20 {
            frame.atoms.push(super::Atom {
                source_index: i + 1,
                shift: [0, 0, 0],
                symbol: "H".to_string(),
                position: [0.5 + 0.4 * i as f32, 0.5, 0.5],
                rgb: style.rgb,
                covalent_radius: style.covalent_radius,
                fixed: false,
                fixed_components: None,
                magnetization: None,
            });
        }
        let bnd = super::Boundary { min: [0.0; 3], max: [9.9; 3] };
        let cfg = super::BondConfig::default();

        let exact = frame.build_display(Some(bnd), &cfg, true);
        assert_eq!(exact.atoms.len(), super::MAX_DISPLAY_ATOMS);
        assert!(!exact.truncated);

        frame.atoms.push(super::Atom {
            source_index: 21,
            shift: [0, 0, 0],
            symbol: "H".to_string(),
            position: [8.9, 0.5, 0.5],
            rgb: style.rgb,
            covalent_radius: style.covalent_radius,
            fixed: false,
            fixed_components: None,
            magnetization: None,
        });
        let over = frame.build_display(Some(bnd), &cfg, true);
        assert_eq!(over.atoms.len(), super::MAX_DISPLAY_ATOMS);
        assert!(over.truncated);
    }

    #[test]
    fn sync_cube_for_frame_revalidates_each_trajectory_frame() {
        use super::Scene;
        use std::path::Path;

        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp2kkit-diff-angstrom.cube");
        let xyz = "1\naligned\nH 0.25 0.5 0.75\n1\nshifted\nH 2.00 0.5 0.75\n";
        let mut scene = Scene::from_xyz_str("traj.xyz", xyz).unwrap();
        scene.attach_cube_for_frame(&path, None, 0).unwrap();

        assert!(scene.sync_cube_for_frame(0).is_ok());
        let err = scene.sync_cube_for_frame(1).unwrap_err();
        assert!(err.contains("1.750000 A"), "{err}");
        assert!(scene.sync_cube_for_frame(0).is_ok());
    }

    #[test]
    fn build_display_wraps_periodic_cube_atoms_without_boundary() {
        use super::{BondConfig, Scene};
        use std::path::Path;

        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp2kkit-diff-angstrom.cube");
        let shifted = "1\nLattice=\"2 0 0 0 2 0 0 0 2\" pbc=\"T T T\"\nH 10.25 0.5 0.75\n";
        let mut scene = Scene::from_xyz_str("shifted.extxyz", shifted).unwrap();
        scene.attach_cube_for_frame(&path, None, 0).unwrap();
        assert!(scene.cube.as_ref().unwrap().periodic);

        let wrapped = scene.build_display(0, None, &BondConfig::default(), true, true);
        assert_eq!(wrapped.atoms.len(), 1);
        assert_eq!(wrapped.atoms[0].position, [0.25, 0.5, 0.75]);
        assert_eq!(wrapped.atoms[0].shift, [-5, 0, 0]);

        let raw = scene.build_display(0, None, &BondConfig::default(), true, false);
        assert_eq!(raw.atoms[0].position, [10.25, 0.5, 0.75]);
        assert_eq!(raw.atoms[0].shift, [0, 0, 0]);
    }

    #[test]
    fn bond_search_only_truncates_when_a_budget_is_exceeded() {
        use super::{BondConfig, Scene, compute_bonds_with_limits, compute_periodic_bonds_with_limits};

        let scene = Scene::from_xyz_str("hydrogen.xyz", "3\nHydrogen\nH 0 0 0\nH 0.5 0 0\nH 1 0 0\n").unwrap();
        let atoms = &scene.frames[0].atoms;
        let cfg = BondConfig {
            overrides: vec![BondConfig::parse_pair_override("H-H=0.4:1.1").unwrap()],
            ..BondConfig::default()
        };
        let cell = [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 4.0]];
        let singular_cell = [[0.0; 3]; 3];
        for (max_bonds, max_checks, expected_len, expected_truncated) in [
            (3, usize::MAX, 3, false),
            (2, usize::MAX, 2, true),
            (usize::MAX, 3, 3, false),
            (usize::MAX, 2, 2, true),
        ] {
            let raw = compute_bonds_with_limits(atoms, &cfg, max_bonds, max_checks);
            assert_eq!((raw.0.len(), raw.1), (expected_len, expected_truncated));
            assert_eq!(compute_periodic_bonds_with_limits(atoms, &cell, &cfg, max_bonds, max_checks), raw);
            assert_eq!(compute_periodic_bonds_with_limits(atoms, &singular_cell, &cfg, max_bonds, max_checks), raw);
        }
    }

    #[test]
    fn nonperiodic_bond_search_skips_nonfinite_atoms_and_handles_extreme_grid_keys() {
        use super::{Bond, BondConfig, Scene, compute_bonds_bounded};

        let mut scene = Scene::from_xyz_str(
            "hydrogen.xyz", "5\nHydrogen\nH 0 0 0\nH 0.5 0 0\nH 1 0 0\nH 2 0 0\nH 3 0 0\n",
        ).unwrap();
        let atoms = &mut scene.frames[0].atoms;
        atoms[2].position[0] = f32::NAN;
        atoms[3].position[0] = f32::MAX;
        atoms[4].position[0] = -f32::MAX;
        let (bonds, truncated) = compute_bonds_bounded(atoms, &BondConfig::default());
        assert_eq!(bonds, [Bond { a: 0, b: 1, shift: [0; 3] }]);
        assert!(truncated);
    }

    #[test]
    fn capped_periodic_bond_search_prefers_the_home_cell() {
        use super::{Bond, BondConfig, Scene, compute_periodic_bonds_with_limits};

        let scene = Scene::from_xyz_str("pair.xyz", "2\nHydrogen pair\nH 0 0 0\nH 0.5 0 0\n").unwrap();
        let atoms = &scene.frames[0].atoms;
        let cell = [[1.0, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 4.0]];
        let cfg = BondConfig {
            overrides: vec![BondConfig::parse_pair_override("H-H=0.4:1.1").unwrap()],
            ..BondConfig::default()
        };
        for (max_bonds, max_checks) in [(1, usize::MAX), (usize::MAX, 1)] {
            let (bonds, truncated) = compute_periodic_bonds_with_limits(atoms, &cell, &cfg, max_bonds, max_checks);
            assert_eq!(bonds, [Bond { a: 0, b: 1, shift: [0; 3] }]);
            assert!(truncated);
        }
    }

    #[test]
    fn display_can_skip_bonds_on_a_dense_lattice() {
        use super::{BondConfig, MAX_DISPLAY_BONDS, Scene};
        use std::fmt::Write;

        let mut xyz = String::from("1000\nLattice=\"7.5 0 0 0 7.5 0 0 0 7.5\" pbc=\"T T T\"\n");
        for x in 0..10 {
            for y in 0..10 {
                for z in 0..10 {
                    let [x, y, z] = [x, y, z].map(|i| f64::from(i) * 0.75);
                    writeln!(xyz, "H {x} {y} {z}").unwrap();
                }
            }
        }
        let mut scene = Scene::from_xyz_str("dense.extxyz", &xyz).unwrap();
        scene.cube = Some(crate::cube::CubeGrid {
            origin: [0.0; 3],
            dims: [2; 3],
            step: [[3.75, 0.0, 0.0], [0.0, 3.75, 0.0], [0.0, 0.0, 3.75]],
            periodic: true,
            reference_atoms: scene.frames[0].atoms.clone(),
            values: vec![0.0; 8],
            min_val: 0.0,
            max_val: 0.0,
        });
        let cfg = BondConfig {
            overrides: vec![BondConfig::parse_pair_override("H-H=0.4:10").unwrap()],
            ..BondConfig::default()
        };
        let raw = scene.frames[0].build_display_with_bonds(None, None, true);
        assert_eq!(raw.atoms.len(), 1000);
        assert!(raw.bonds.is_empty() && !raw.bonds_truncated);
        for wrap in [false, true] {
            let hidden = scene.build_display_with_bonds(0, None, None, true, wrap);
            assert_eq!(hidden.periodic_cube_wrapped, wrap);
            assert_eq!(hidden.atoms.len(), 1000);
            assert!(hidden.bonds.is_empty() && !hidden.bonds_truncated);

            let drawn = scene.build_display_with_bonds(0, None, Some(&cfg), true, wrap);
            assert_eq!(drawn.bonds.len(), MAX_DISPLAY_BONDS);
            assert!(drawn.bonds_truncated);
        }
    }

    #[test]
    fn lone_element_pair_override_does_not_inflate_nonperiodic_grid() {
        use super::{Bond, BondConfig, MAX_DISPLAY_BONDS, Scene, compute_bonds_with_limits,
            compute_periodic_bonds, max_present_cutoff};
        use std::fmt::Write;

        let mut xyz = String::from("1001\nCubic carbon plus lone helium\n");
        for x in 0..10 {
            for y in 0..10 {
                for z in 0..10 {
                    let [x, y, z] = [x, y, z].map(|i| f64::from(i) * 1.5);
                    writeln!(xyz, "C {x} {y} {z}").unwrap();
                }
            }
        }
        xyz.push_str("He 50.0 50.0 50.0\n");
        let scene = Scene::from_xyz_str("c_he.xyz", &xyz).unwrap();
        let atoms = &scene.frames[0].atoms;
        let cfg = BondConfig {
            overrides: vec![BondConfig::parse_pair_override("He-He=0.4:10").unwrap()],
            ..BondConfig::default()
        };
        assert!(max_present_cutoff(atoms, &cfg, false) < 2.0);
        assert_eq!(max_present_cutoff(atoms, &cfg, true), 10.0);

        let (bonds, truncated) = compute_bonds_with_limits(atoms, &cfg, MAX_DISPLAY_BONDS, 40_000);
        assert_eq!(bonds.len(), 2_700);
        assert!(!truncated);

        let lone_he = Scene::from_xyz_str("he.xyz", "1\nLone He\nHe 0 0 0\n").unwrap();
        let cell = [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 4.0]];
        let (periodic_bonds, periodic_truncated) = compute_periodic_bonds(&lone_he.frames[0].atoms, &cell, &cfg);
        assert!(!periodic_truncated);
        assert!(periodic_bonds.contains(&Bond { a: 0, b: 0, shift: [1, 0, 0] }));
        assert_eq!(periodic_bonds.len(), 40);
    }

    #[test]
    fn periodic_cube_visibility_preserves_cross_boundary_bond() {
        use super::{Bond, BondConfig, Scene};

        let xyz = "2\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T T\"\nH 0.25 1 1\nH -0.45 1 1\n";
        let cube = b"Hydrogen pair\nAngstrom units\n2 0 0 0\n\
            -2 2 0 0\n-2 0 2 0\n-2 0 0 2\n1 1 0.25 1 1\n1 1 3.55 1 1\n0 0 1 1 0 0 1 1\n";
        let mut scene = Scene::from_xyz_str("pair.extxyz", xyz).unwrap();
        scene.cube = crate::cube::parse_cube_bytes("pair.cube", cube, None).unwrap().cube;
        scene.sync_cube_for_frame(0).unwrap();
        assert!(scene.cube.as_ref().unwrap().periodic);
        let cfg = BondConfig::default();

        let raw = scene.build_display(0, None, &cfg, true, false);
        assert_eq!(raw.atoms[1].position, [-0.45, 1.0, 1.0]);
        assert_eq!(raw.bonds, [Bond { a: 0, b: 1, shift: [0; 3] }]);

        let wrapped = scene.build_display(0, None, &cfg, true, true);
        assert_eq!(wrapped.atoms[1].position, [3.55, 1.0, 1.0]);
        assert_eq!(wrapped.bonds, [Bond { a: 0, b: 1, shift: [-1, 0, 0] }]);
        assert_eq!(scene.frames[0].atoms[1].position, raw.atoms[1].position);

        scene.frames[0].atoms[0].position[0] = -1e-9;
        let snapped = scene.build_display(0, None, &cfg, true, true);
        assert_eq!(snapped.atoms[0].position[0], 0.0);
        assert_eq!(snapped.atoms[0].shift, [0; 3]);
    }

    #[test]
    fn periodic_bonds_keep_one_orientation_of_self_images() {
        use super::{Bond, BondConfig, Scene, compute_periodic_bonds};

        let scene = Scene::from_xyz_str("hydrogen.xyz", "1\nHydrogen\nH 0 0 0\n").unwrap();
        let cell = [[0.5, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 4.0]];
        let cfg = BondConfig {
            overrides: vec![BondConfig::parse_pair_override("H-H=0.99:1.01").unwrap()],
            ..BondConfig::default()
        };
        let (bonds, truncated) = compute_periodic_bonds(&scene.frames[0].atoms, &cell, &cfg);
        assert_eq!(bonds, [Bond { a: 0, b: 0, shift: [2, 0, 0] }]);
        assert!(!truncated);
    }

    #[test]
    fn periodic_bonds_match_in_sheared_and_orthogonal_cells() {
        use super::{BondConfig, MAX_PERIODIC_BOND_SEGMENTS, Scene, compute_periodic_bonds,
            distance, dot_f64, frac_to_cart, invert_cell_f64, split_periodic_bond_segments};

        let scene = Scene::from_xyz_str("iron.xyz", "1\nIron\nFe 0 0 0\n").unwrap();
        let atoms = &scene.frames[0].atoms;
        let origin = atoms[0].position;
        let orthogonal = [[2.5, 0.0, 0.0], [0.0, 2.5, 0.0], [0.0, 0.0, 6.0]];
        let sheared = [orthogonal[0], [25.0, 2.5, 0.0], orthogonal[2]];
        let mut lengths = Vec::new();
        for cell in [orthogonal, sheared] {
            let (bonds, truncated) = compute_periodic_bonds(atoms, &cell, &BondConfig::default());
            assert!(!truncated);
            assert_eq!(bonds.len(), 2);
            if cell == sheared {
                assert!(bonds.iter().any(|bond| bond.shift == [10, -1, 0]));
            }
            let inv = invert_cell_f64(&cell).unwrap();
            let mut bond_lengths = Vec::new();
            for bond in bonds {
                let image = frac_to_cart(&cell, bond.shift.map(|x| x as f32));
                let expected = distance(origin, image);
                let (segments, truncated) = split_periodic_bond_segments(
                    origin, origin, bond.shift, &cell, &inv, MAX_PERIODIC_BOND_SEGMENTS,
                );
                assert!(!truncated);
                let total: f32 = segments.iter().map(|&(a, b, _)| distance(a, b)).sum();
                assert!((total - expected).abs() < 1e-5, "{total} != {expected}");
                for (a, b, _) in segments {
                    for p in [a, b] {
                        let f = inv.map(|row| dot_f64(row, p.map(f64::from)));
                        assert!(f.iter().all(|x| (-1e-6..=1.0 + 1e-6).contains(x)), "{f:?}");
                    }
                }
                bond_lengths.push(expected);
            }
            bond_lengths.sort_unstable_by(f32::total_cmp);
            lengths.push(bond_lengths);
        }
        assert_eq!(lengths, [vec![2.5, 2.5], vec![2.5, 2.5]]);
    }

    #[test]
    fn tiny_cell_caps_periodic_bonds_unless_no_pairs_can_bond() {
        use super::{BondConfig, Scene, compute_periodic_bonds};

        let scene = Scene::from_xyz_str("iron.xyz", "1\nIron\nFe 0 0 0\n").unwrap();
        let atoms = &scene.frames[0].atoms;
        let cell = [[0.1, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 4.0]];
        let mut cfg = BondConfig::default();
        let (bonds, truncated) = compute_periodic_bonds(atoms, &cell, &cfg);
        assert!(truncated && !bonds.is_empty());
        cfg.overrides.push(BondConfig::parse_no_bond("Fe-Fe").unwrap());
        assert_eq!(compute_periodic_bonds(atoms, &cell, &cfg), (Vec::new(), false));
    }

    #[test]
    fn extreme_shear_caps_periodic_bond_segments_without_capping_search() {
        use super::{BondConfig, MAX_PERIODIC_BOND_SEGMENTS, Scene, compute_periodic_bonds,
            dot_f64, invert_cell_f64, split_periodic_bond_segments};

        let xyz = "1\nLattice=\"2.5 0 0 25000 2.5 0 0 0 6\" pbc=\"T T T\"\nFe 0 0 0\n";
        let cube = b"Iron cell\nAngstrom units\n1 0 0 0\n\
            -2 1.25 0 0\n-2 12500 1.25 0\n-2 0 0 3\n26 26 0 0 0\n0 0 0 0 0 0 0 0\n";
        let mut scene = Scene::from_xyz_str("iron.extxyz", xyz).unwrap();
        scene.cube = crate::cube::parse_cube_bytes("iron.cube", cube, None).unwrap().cube;
        scene.sync_cube_for_frame(0).unwrap();
        let frame = &scene.frames[0];
        let cell = frame.cell.unwrap();
        let cfg = BondConfig::default();
        let (bonds, search_truncated) = compute_periodic_bonds(&frame.atoms, &cell, &cfg);
        assert!(!search_truncated);
        assert!(bonds.iter().any(|bond| bond.shift == [10_000, -1, 0]));
        let display = scene.build_display(0, None, &cfg, true, true);
        assert!(display.periodic_cube_wrapped && !display.bonds_truncated);
        assert_eq!(display.bonds, bonds);

        let inv = invert_cell_f64(&cell).unwrap();
        for shift in [[10_000, -1, 0], [-10_000, 1, 0]] {
            let (segments, truncated) = split_periodic_bond_segments(
                [0.0; 3], [0.0; 3], shift, &cell, &inv, MAX_PERIODIC_BOND_SEGMENTS,
            );
            assert!(truncated);
            assert_eq!(segments.len(), MAX_PERIODIC_BOND_SEGMENTS);
            for (a, b, first_half) in segments {
                assert!(first_half);
                for p in [a, b] {
                    let f = inv.map(|row| dot_f64(row, p.map(f64::from)));
                    // A Cartesian f32 ulp is amplified by the shear in fractional space.
                    assert!(f.iter().all(|x| (-5e-4..=1.0 + 5e-4).contains(x)), "{f:?}");
                    assert!((if shift[1] > 0 { f[1] } else { 1.0 - f[1] }) < 0.01, "{f:?}");
                }
            }
        }
    }

    #[test]
    fn periodic_bond_segment_limit_distinguishes_exact_cap_from_truncation() {
        use super::{MAX_PERIODIC_BOND_SEGMENTS, invert_cell_f64, split_periodic_bond_segments};

        let cell = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let inv = invert_cell_f64(&cell).unwrap();
        let pos = [0.25, 0.0, 0.0];
        let cap = MAX_PERIODIC_BOND_SEGMENTS;
        let split = |shift, limit| split_periodic_bond_segments(pos, pos, [shift, 0, 0], &cell, &inv, limit);
        assert_eq!(split(1, 0), (Vec::new(), true));
        // Each interior face and the distinct midpoint add one segment.
        let (exact, truncated) = split(62, cap);
        assert_eq!(exact.len(), cap);
        assert!(!truncated);
        let (full, truncated) = split(63, cap + 1);
        assert_eq!(full.len(), cap + 1);
        assert!(!truncated);
        let (capped, truncated) = split(63, cap);
        assert_eq!(capped, full[..cap]);
        assert!(truncated);
    }

    #[test]
    fn periodic_bond_splitting_conserves_length_and_stays_inside_cell() {
        use super::{cart_to_frac, distance, frac_to_cart, invert_cell, invert_cell_f64, split_periodic_bond_segments};

        let cell = [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 4.0]];
        let inv = invert_cell(&cell).unwrap();
        let inv_f64 = invert_cell_f64(&cell).unwrap();
        let cases: &[(_, _, _, &[_])] = &[
            // A single face at the color midpoint.
            ([0.125, 0.25, 0.25], [0.875, 0.25, 0.25], [-1, 0, 0], &[true, false]),
            // Two faces crossed simultaneously, before the color midpoint.
            ([0.125, 0.125, 0.25], [0.625, 0.625, 0.25], [-1, -1, 0], &[true, true, false]),
            // A bond lying on the y=0 face (including small conversion error).
            ([0.125, 0.0, 0.25], [0.875, -1e-7, 0.25], [-1, 0, 0], &[true, false]),
        ];
        for &(fa, fb, shift, halves) in cases {
            let a = frac_to_cart(&cell, fa);
            let b = frac_to_cart(&cell, fb);
            let b_image = frac_to_cart(&cell, std::array::from_fn(|k| fb[k] + shift[k] as f32));
            let (segments, truncated) = split_periodic_bond_segments(a, b, shift, &cell, &inv_f64, halves.len());
            assert!(!truncated);
            assert_eq!(segments.len(), halves.len());
            let mut length = 0.0;
            for ((p0, p1, first_half), &expected_half) in segments.into_iter().zip(halves) {
                assert_eq!(first_half, expected_half);
                length += distance(p0, p1);
                for p in [p0, p1] {
                    let frac = cart_to_frac(&inv, p);
                    assert!(frac.iter().all(|v| (0.0..=1.0).contains(v)), "{frac:?}");
                    if fa[1] == 0.0 {
                        assert_eq!(frac[1], 0.0);
                    }
                }
            }
            assert!((length - distance(a, b_image)).abs() < 1e-5);
        }
    }

    #[test]
    fn partial_pbc_sheared_cell_detects_wrap_jumps_only_for_real_wraps() {
        use super::{BondConfig, Scene, has_periodic_wrap_jump};

        let xyz_2d = concat!(
            "1\nLattice=\"4 0 0 60 4 0 0 0 12\" pbc=\"T T F\"\nO 31.0 2.0 2.0\n",
            "1\nLattice=\"4 0 0 60 4 0 0 0 12\" pbc=\"T T F\"\nO 34.92 2.2 2.0\n",
        );
        let scene_2d = Scene::from_xyz_str("sheared2d.extxyz", xyz_2d).unwrap();
        let cfg = BondConfig::default();
        let d0 = scene_2d.build_display(0, None, &cfg, true, false);
        let d1 = scene_2d.build_display(1, None, &cfg, true, false);
        assert!(has_periodic_wrap_jump(&d0, &d1));
        assert!(has_periodic_wrap_jump(&d1, &d0));

        let xyz_1d = concat!(
            "1\nLattice=\"4 0 0 0 10 0 0 0 10\" pbc=\"T F F\"\nO 3.95 2.0 2.0\n",
            "1\nLattice=\"4 0 0 0 10 0 0 0 10\" pbc=\"T F F\"\nO 0.05 2.0 2.0\n",
        );
        let scene_1d = Scene::from_xyz_str("pbc1d.extxyz", xyz_1d).unwrap();
        let s0 = scene_1d.build_display(0, None, &cfg, true, false);
        let s1 = scene_1d.build_display(1, None, &cfg, true, false);
        assert!(has_periodic_wrap_jump(&s0, &s1));

        let xyz_same_cell = concat!(
            "1\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T T\"\nO 40.9 2.0 2.0\n",
            "1\nLattice=\"4 0 0 0 4 0 0 0 4\" pbc=\"T T T\"\nO 43.1 2.0 2.0\n",
        );
        let scene_same = Scene::from_xyz_str("same.extxyz", xyz_same_cell).unwrap();
        let c0 = scene_same.build_display(0, None, &cfg, true, false);
        let c1 = scene_same.build_display(1, None, &cfg, true, false);
        assert!(!has_periodic_wrap_jump(&c0, &c1));
    }
}
