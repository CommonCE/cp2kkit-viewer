use crate::cube::{CubeGrid, LengthUnit};
use crate::elements;
use crate::json::{self, JsonValue};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

pub type Point = [f32; 3];

pub const DEFAULT_BOND_TOLERANCE: f32 = 1.20;
pub const DEFAULT_MIN_BOND_LENGTH: f32 = 0.40;
pub const DEFAULT_MAX_BOND_LENGTH: f32 = 3.80;
pub const MAX_DISPLAY_ATOMS: usize = 20_000;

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

    fn max_possible_cutoff(&self) -> f32 {
        let mut m = self.max_length;
        for rule in &self.overrides {
            if let Some((_, hi)) = rule.range {
                m = m.max(hi);
            }
        }
        m.max(0.5)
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
    pub cell: Option<[Point; 3]>,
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
fn invert_cell(cell: &[Point; 3]) -> Option<[Point; 3]> {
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

impl Frame {
    pub fn formula(&self) -> String {
        formula_from_atoms(&self.atoms)
    }

    pub fn pbc_label(&self) -> &'static str {
        pbc_label_of(self.pbc)
    }

    pub fn build_display(
        &self,
        boundary: Option<Boundary>,
        bond_cfg: &BondConfig,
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
                                    out.push(img);
                                    if out.len() >= MAX_DISPLAY_ATOMS {
                                        truncated = true;
                                        break 'outer;
                                    }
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
        let bonds = compute_bonds(&atoms, bond_cfg);
        DisplayFrame {
            atoms,
            bonds,
            cell: self.cell,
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
        // If no atoms are visible inside an active boundary box, fall back to the boundary box corners.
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
        self.update_cube_periodicity();
        Ok(())
    }

    fn update_cube_periodicity(&mut self) {
        if let Some(cube) = &mut self.cube {
            cube.periodic = !self.frames.is_empty()
                && self.frames.iter().all(|frame| {
                    frame.pbc == Some([true; 3])
                        && frame.cell.as_ref().is_some_and(|cell| cube.matches_periodic_cell(cell))
                });
        }
    }

    /// Attaches a volumetric CUBE grid to an already loaded structure.
    pub fn attach_cube(&mut self, cube_path: &Path, length_unit: Option<LengthUnit>) -> Result<(), String> {
        let (cube_atoms, cube_grid) = crate::cube::load_cube_grid_only(cube_path, length_unit)?;
        if let Some(frame) = self.frames.first() {
            if frame.atoms.len() != cube_atoms.len() {
                return Err(format!(
                    "--cube file {} has {} atoms, expected {} to match loaded structure",
                    cube_path.display(),
                    cube_atoms.len(),
                    frame.atoms.len()
                ));
            }
            for (idx, (a, ca)) in frame.atoms.iter().zip(&cube_atoms).enumerate() {
                if a.symbol != ca.symbol {
                    return Err(format!(
                        "--cube file {} element mismatch at atom #{}: {} vs {}",
                        cube_path.display(),
                        idx + 1,
                        ca.symbol,
                        a.symbol
                    ));
                }
            }
        }
        self.cube = Some(cube_grid);
        self.color_cube = None;
        self.update_cube_periodicity();
        Ok(())
    }

    /// Attaches a second CUBE scalar field (e.g., ESP / `v_hartree`) to color-map onto
    /// the primary CUBE isosurface. Requires an already loaded primary CUBE grid.
    pub fn attach_color_cube(&mut self, cube_path: &Path) -> Result<(), String> {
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
        if let Some(frame) = self.frames.first() {
            if frame.atoms.len() != cube_atoms.len() {
                return Err(format!(
                    "--color-cube file {} has {} atoms, expected {} to match loaded structure",
                    cube_path.display(),
                    cube_atoms.len(),
                    frame.atoms.len()
                ));
            }
            for (idx, (a, ca)) in frame.atoms.iter().zip(&cube_atoms).enumerate() {
                if a.symbol != ca.symbol {
                    return Err(format!(
                        "--color-cube file {} element mismatch at atom #{}: {} vs {}",
                        cube_path.display(),
                        idx + 1,
                        ca.symbol,
                        a.symbol
                    ));
                }
            }
        }
        self.color_cube = Some(color_grid);
        Ok(())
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
                let style = elements::lookup(fields[species]).ok_or_else(|| {
                    format!("unsupported element symbol {:?} at line {line_no}", fields[species])
                })?;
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
                    magnetization: None,
                });
            }
            frames.push(Frame { atoms, cell, pbc });
            i += 2 + count;
        }
        if frames.is_empty() {
            return Err("no XYZ frames found".to_string());
        }
        Ok(Self {
            title: title.to_string(),
            frames,
            modes: Vec::new(),
            cube: None,
            color_cube: None,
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

/// Spatial-grid bond perception using Cordero (2008) radii and optional pair overrides.
pub fn compute_bonds(atoms: &[Atom], cfg: &BondConfig) -> Vec<Bond> {
    if atoms.len() < 2 {
        return Vec::new();
    }
    let cell_size = cfg.max_possible_cutoff();
    let inv_cell = 1.0 / cell_size;
    let mut grid: HashMap<(i32, i32, i32), Vec<usize>> = HashMap::new();
    for (idx, atom) in atoms.iter().enumerate() {
        let key = (
            (atom.position[0] * inv_cell).floor() as i32,
            (atom.position[1] * inv_cell).floor() as i32,
            (atom.position[2] * inv_cell).floor() as i32,
        );
        grid.entry(key).or_default().push(idx);
    }

    let mut bonds = Vec::new();
    for (i, ai) in atoms.iter().enumerate() {
        let gx = (ai.position[0] * inv_cell).floor() as i32;
        let gy = (ai.position[1] * inv_cell).floor() as i32;
        let gz = (ai.position[2] * inv_cell).floor() as i32;
        for ox in -1..=1 {
            for oy in -1..=1 {
                for oz in -1..=1 {
                    let Some(bucket) = grid.get(&(gx + ox, gy + oy, gz + oz)) else {
                        continue;
                    };
                    for &j in bucket {
                        if j <= i {
                            continue;
                        }
                        let aj = &atoms[j];
                        let Some((lo, hi)) = cfg.effective_range(ai, aj) else {
                            continue;
                        };
                        let dx = aj.position[0] - ai.position[0];
                        let dy = aj.position[1] - ai.position[1];
                        let dz = aj.position[2] - ai.position[2];
                        let d2 = dx * dx + dy * dy + dz * dz;
                        if d2 >= lo * lo && d2 <= hi * hi {
                            bonds.push(Bond { a: i, b: j });
                        }
                    }
                }
            }
        }
    }
    bonds.sort_unstable_by_key(|b| (b.a, b.b));
    bonds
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
}
