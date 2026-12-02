use crate::cube::{ColorMap, IsoMesh, IsoPalette, IsoStyle, format_iso_value};
use crate::elements::{DisplayMode, display_radius};
use crate::scene::{
    DisplayFrame, MAX_PERIODIC_BOND_SEGMENTS, MAX_TOTAL_PERIODIC_BOND_SEGMENTS, Point,
    VibrationMode, cell_corners, invert_cell_f64, split_periodic_bond_segments,
};

pub const DEFAULT_WIDTH: usize = 1280;
pub const DEFAULT_HEIGHT: usize = 860;
pub const STATUS_BAR_HEIGHT: usize = 36;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl UiRect {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x as f32
            && py >= self.y as f32
            && px < (self.x + self.w) as f32
            && py < (self.y + self.h) as f32
    }

    pub fn intersects_circle(&self, cx: f32, cy: f32, r: f32) -> bool {
        let closest_x = cx.clamp(self.x as f32, (self.x + self.w) as f32);
        let closest_y = cy.clamp(self.y as f32, (self.y + self.h) as f32);
        let dx = cx - closest_x;
        let dy = cy - closest_y;
        dx * dx + dy * dy < r * r
    }

    pub fn center(&self) -> (f32, f32) {
        (
            self.x as f32 + self.w as f32 * 0.5,
            self.y as f32 + self.h as f32 * 0.5,
        )
    }

    fn nearest_point_to(&self, px: f32, py: f32) -> (f32, f32) {
        (
            px.clamp(self.x as f32, (self.x + self.w) as f32),
            py.clamp(self.y as f32, (self.y + self.h) as f32),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabelPlacement {
    pub rect: UiRect,
    pub leader: Option<([f32; 2], [f32; 2])>,
}

pub fn clear_button_rect(width: usize, height: usize) -> UiRect {
    let label = "Clear (C)";
    let bw = text_width(label, 1) + 18;
    let bh = 22;
    let x = (width as i32 - bw - 10).max(4);
    let y = (height as i32 - STATUS_BAR_HEIGHT as i32) + (STATUS_BAR_HEIGHT as i32 - bh) / 2;
    UiRect { x, y, w: bw, h: bh }
}

fn badge_size(text: &str, rs: f32) -> (i32, i32) {
    let s = rs.round().max(1.0) as i32;
    (text_width(text, s) + 10 * s, 13 * s)
}

fn rect_segment_distance_sq(rect: UiRect, a: [f32; 2], b: [f32; 2]) -> f32 {
    let mut best = f32::INFINITY;
    for i in 0..=8 {
        let t = i as f32 / 8.0;
        let px = a[0] + (b[0] - a[0]) * t;
        let py = a[1] + (b[1] - a[1]) * t;
        let (nx, ny) = rect.nearest_point_to(px, py);
        let d2 = (px - nx) * (px - nx) + (py - ny) * (py - ny);
        best = best.min(d2);
    }
    best
}

fn clamp_badge_to_viewport(
    cx: f32,
    cy: f32,
    bw: i32,
    bh: i32,
    width: usize,
    height: usize,
    top_inset: usize,
    bottom_inset: usize,
) -> UiRect {
    let min_x = 4;
    let max_x = (width as i32 - bw - 4).max(min_x);
    let min_y = top_inset as i32 + 4;
    let max_y = (height as i32 - bottom_inset as i32 - bh - 4).max(min_y);
    UiRect {
        x: (cx - bw as f32 * 0.5).round() as i32,
        y: (cy - bh as f32 * 0.5).round() as i32,
        w: bw,
        h: bh,
    }
    .clamped(min_x, max_x, min_y, max_y)
}

impl UiRect {
    fn clamped(self, min_x: i32, max_x: i32, min_y: i32, max_y: i32) -> Self {
        Self {
            x: self.x.clamp(min_x, max_x),
            y: self.y.clamp(min_y, max_y),
            w: self.w,
            h: self.h,
        }
    }
}

/// Computes an unobstructed screen-space placement for a 2-atom distance badge.
#[cfg_attr(not(test), allow(dead_code))]
pub fn place_distance_label(
    pa: Point,
    pb: Point,
    ra: f32,
    rb: f32,
    text: &str,
    other_circles: &[(f32, f32, f32)],
    width: usize,
    height: usize,
    top_inset: usize,
    bottom_inset: usize,
) -> LabelPlacement {
    place_distance_label_scaled(pa, pb, ra, rb, text, other_circles, width, height, top_inset, bottom_inset, 1.0)
}

fn place_distance_label_scaled(
    pa: Point,
    pb: Point,
    ra: f32,
    rb: f32,
    text: &str,
    other_circles: &[(f32, f32, f32)],
    width: usize,
    height: usize,
    top_inset: usize,
    bottom_inset: usize,
    rs: f32,
) -> LabelPlacement {
    let (bw, bh) = badge_size(text, rs);
    let mx = 0.5 * (pa[0] + pb[0]);
    let my = 0.5 * (pa[1] + pb[1]);
    let dx = pb[0] - pa[0];
    let dy = pb[1] - pa[1];
    let len = dx.hypot(dy);
    let (nx, ny) = if len > 1e-4 {
        (-dy / len, dx / len)
    } else {
        (0.0, -1.0)
    };
    let base_off = (bh as f32 * 0.6 + 10.0 * rs).max(16.0 * rs);
    let mut candidates = Vec::with_capacity(8);
    for &mult in &[1.0_f32, 1.8, 2.8] {
        let d = base_off * mult;
        candidates.push((mx + nx * d, my + ny * d));
        candidates.push((mx - nx * d, my - ny * d));
    }
    candidates.push((mx, my - base_off * 1.5));
    candidates.push((mx, my + base_off * 1.5));

    let sel_circles = [(pa[0], pa[1], ra + 5.0), (pb[0], pb[1], rb + 5.0)];
    let segs = [([pa[0], pa[1]], [pb[0], pb[1]])];
    pick_best_placement(
        &candidates,
        [mx, my],
        bw,
        bh,
        &sel_circles,
        &segs,
        other_circles,
        width,
        height,
        top_inset,
        bottom_inset,
        base_off * 1.6,
    )
}

/// Builds 3D polyline points along the bond-angle arc in the A-B-C plane.
/// Returns `(arc_world_points, midpoint_world)`.
pub fn angle_arc_world_points(
    a: Point,
    b: Point,
    c: Point,
    vertex_world_radius: f32,
) -> Option<(Vec<Point>, Point)> {
    let v1 = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let v2 = [c[0] - b[0], c[1] - b[1], c[2] - b[2]];
    let l1 = dot3(v1, v1).sqrt();
    let l2 = dot3(v2, v2).sqrt();
    if l1 < 1e-5 || l2 < 1e-5 {
        return None;
    }
    let e1 = [v1[0] / l1, v1[1] / l1, v1[2] / l1];
    let u2 = [v2[0] / l2, v2[1] / l2, v2[2] / l2];
    let cos_t = dot3(e1, u2).clamp(-1.0, 1.0);
    let theta = cos_t.acos();
    let perp = [
        u2[0] - cos_t * e1[0],
        u2[1] - cos_t * e1[1],
        u2[2] - cos_t * e1[2],
    ];
    let perp_len = dot3(perp, perp).sqrt();
    if perp_len < 1e-5 {
        return None;
    }
    let e2 = [perp[0] / perp_len, perp[1] / perp_len, perp[2] / perp_len];

    let min_leg = l1.min(l2);
    let lo = (vertex_world_radius + 0.14).min(min_leg * 0.65);
    let hi = (min_leg * 0.68).max(lo);
    let r = (min_leg * 0.44).clamp(lo, hi);

    let steps = 28usize;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = theta * (i as f32 / steps as f32);
        let (st, ct) = t.sin_cos();
        pts.push(std::array::from_fn(|j| b[j] + r * (ct * e1[j] + st * e2[j])));
    }
    let (sh, ch) = (0.5 * theta).sin_cos();
    let mid = std::array::from_fn(|j| b[j] + r * (ch * e1[j] + sh * e2[j]));
    Some((pts, mid))
}

/// Builds 3D geometry for the dihedral A-B-C-D arc centered at the midpoint of B-C
/// in the plane perpendicular to the B -> C axis.
/// Returns `(center_world, arm_start_world, arm_end_world, arc_world_points, midpoint_world)`.
pub fn dihedral_arc_world_geometry(
    a: Point,
    b: Point,
    c: Point,
    d: Point,
) -> Option<(Point, Point, Point, Vec<Point>, Point)> {
    let (u1, v_hat, w_hat, phi) = crate::scene::dihedral_basis(a, b, c, d)?;
    let e1 = v_hat;
    let e2 = normalize3(cross3(u1, e1));
    let mid_axis: Point = std::array::from_fn(|j| 0.5 * (b[j] + c[j]));

    let b0 = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let b2 = [d[0] - c[0], d[1] - c[1], d[2] - c[2]];
    let perp_a = {
        let p = dot3(b0, u1);
        dot3([b0[0] - p * u1[0], b0[1] - p * u1[1], b0[2] - p * u1[2]], [b0[0] - p * u1[0], b0[1] - p * u1[1], b0[2] - p * u1[2]]).sqrt()
    };
    let perp_d = {
        let p = dot3(b2, u1);
        dot3([b2[0] - p * u1[0], b2[1] - p * u1[1], b2[2] - p * u1[2]], [b2[0] - p * u1[0], b2[1] - p * u1[1], b2[2] - p * u1[2]]).sqrt()
    };
    let r = (perp_a.min(perp_d) * 0.58).clamp(0.38, 0.95);

    let arm_start: Point = std::array::from_fn(|j| mid_axis[j] + r * v_hat[j]);
    let arm_end: Point = std::array::from_fn(|j| mid_axis[j] + r * w_hat[j]);

    let steps = ((phi.abs() * 18.0).ceil() as usize).clamp(16, 48);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = phi * (i as f32 / steps as f32);
        let (st, ct) = t.sin_cos();
        pts.push(std::array::from_fn(|j| {
            mid_axis[j] + r * (ct * e1[j] + st * e2[j])
        }));
    }
    let (sh, ch) = (0.5 * phi).sin_cos();
    let mid_arc: Point = std::array::from_fn(|j| mid_axis[j] + r * (ch * e1[j] + sh * e2[j]));
    Some((mid_axis, arm_start, arm_end, pts, mid_arc))
}

/// Computes an unobstructed screen-space placement for a 3-atom angle badge near the arc.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
pub fn place_angle_label(
    pa: Point,
    pb: Point,
    pc: Point,
    ra: f32,
    rb: f32,
    rc: f32,
    arc_mid_screen: Option<Point>,
    text: &str,
    other_circles: &[(f32, f32, f32)],
    width: usize,
    height: usize,
    top_inset: usize,
    bottom_inset: usize,
) -> LabelPlacement {
    place_angle_label_scaled(pa, pb, pc, ra, rb, rc, arc_mid_screen, text, other_circles, width, height, top_inset, bottom_inset, 1.0)
}

fn place_angle_label_scaled(
    pa: Point,
    pb: Point,
    pc: Point,
    ra: f32,
    rb: f32,
    rc: f32,
    arc_mid_screen: Option<Point>,
    text: &str,
    other_circles: &[(f32, f32, f32)],
    width: usize,
    height: usize,
    top_inset: usize,
    bottom_inset: usize,
    rs: f32,
) -> LabelPlacement {
    let (bw, bh) = badge_size(text, rs);
    let half_diag = (bw as f32 * 0.5).hypot(bh as f32 * 0.5);

    let (anchor, bis_x, bis_y, arc_r) = if let Some(mid) = arc_mid_screen {
        let dx = mid[0] - pb[0];
        let dy = mid[1] - pb[1];
        let d = dx.hypot(dy);
        if d > 2.0 {
            ([mid[0], mid[1]], dx / d, dy / d, d)
        } else {
            ([pb[0], pb[1] - rb - 14.0], 0.0, -1.0, rb + 14.0)
        }
    } else {
        ([pb[0], pb[1] - rb - 14.0], 0.0, -1.0, rb + 14.0)
    };
    let perp_x = -bis_y;
    let perp_y = bis_x;

    let mut candidates = Vec::with_capacity(14);
    for &extra in &[10.0_f32, 24.0, 40.0] {
        let d = arc_r + half_diag + extra * rs;
        candidates.push((pb[0] + d * bis_x, pb[1] + d * bis_y));
    }
    for &side in &[-1.0_f32, 1.0] {
        let d = arc_r + half_diag + 16.0;
        candidates.push((
            pb[0] + d * bis_x + side * (half_diag * 0.85) * perp_x,
            pb[1] + d * bis_y + side * (half_diag * 0.85) * perp_y,
        ));
    }
    for &extra in &[12.0_f32, 28.0, 46.0] {
        let d = rb + half_diag + extra * rs;
        candidates.push((pb[0] - d * bis_x, pb[1] - d * bis_y));
    }
    for &side in &[-1.0_f32, 1.0] {
        let d = rb + half_diag + 24.0;
        candidates.push((pb[0] + side * d * perp_x, pb[1] + side * d * perp_y));
    }

    let sel_circles = [
        (pa[0], pa[1], ra + 5.0),
        (pb[0], pb[1], rb + 5.0),
        (pc[0], pc[1], rc + 5.0),
    ];
    let segs = [([pa[0], pa[1]], [pb[0], pb[1]]), ([pb[0], pb[1]], [pc[0], pc[1]])];
    pick_best_placement(
        &candidates,
        anchor,
        bw,
        bh,
        &sel_circles,
        &segs,
        other_circles,
        width,
        height,
        top_inset,
        bottom_inset,
        half_diag + 16.0,
    )
}

/// Computes an unobstructed screen-space placement for a 4-atom dihedral badge near the dihedral arc.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
pub fn place_dihedral_label(
    selected_pts: [Point; 4],
    selected_radii: [f32; 4],
    center_screen: Point,
    arc_mid_screen: Point,
    text: &str,
    other_circles: &[(f32, f32, f32)],
    width: usize,
    height: usize,
    top_inset: usize,
    bottom_inset: usize,
) -> LabelPlacement {
    place_dihedral_label_scaled(selected_pts, selected_radii, center_screen, arc_mid_screen, text, other_circles, width, height, top_inset, bottom_inset, 1.0)
}

#[allow(clippy::too_many_arguments)]
fn place_dihedral_label_scaled(
    selected_pts: [Point; 4],
    selected_radii: [f32; 4],
    center_screen: Point,
    arc_mid_screen: Point,
    text: &str,
    other_circles: &[(f32, f32, f32)],
    width: usize,
    height: usize,
    top_inset: usize,
    bottom_inset: usize,
    rs: f32,
) -> LabelPlacement {
    let (bw, bh) = badge_size(text, rs);
    let half_diag = (bw as f32 * 0.5).hypot(bh as f32 * 0.5);

    let dx = arc_mid_screen[0] - center_screen[0];
    let dy = arc_mid_screen[1] - center_screen[1];
    let d = dx.hypot(dy);
    let (dir_x, dir_y) = if d > 2.0 { (dx / d, dy / d) } else { (0.0, -1.0) };
    let perp_x = -dir_y;
    let perp_y = dir_x;
    let anchor = [arc_mid_screen[0], arc_mid_screen[1]];

    let mut candidates = Vec::with_capacity(14);
    for &extra in &[12.0_f32, 26.0, 44.0] {
        let dist = half_diag + extra * rs;
        candidates.push((anchor[0] + dist * dir_x, anchor[1] + dist * dir_y));
    }
    for &side in &[-1.0_f32, 1.0] {
        let dist = half_diag + 18.0;
        candidates.push((
            anchor[0] + dist * dir_x + side * (half_diag * 0.9) * perp_x,
            anchor[1] + dist * dir_y + side * (half_diag * 0.9) * perp_y,
        ));
        candidates.push((
            center_screen[0] + side * (half_diag + 26.0) * perp_x,
            center_screen[1] + side * (half_diag + 26.0) * perp_y,
        ));
    }
    for &extra in &[16.0_f32, 34.0] {
        let dist = half_diag + extra * rs;
        candidates.push((
            center_screen[0] - dist * dir_x,
            center_screen[1] - dist * dir_y,
        ));
    }

    let sel_circles = [
        (selected_pts[0][0], selected_pts[0][1], selected_radii[0] + 5.0),
        (selected_pts[1][0], selected_pts[1][1], selected_radii[1] + 5.0),
        (selected_pts[2][0], selected_pts[2][1], selected_radii[2] + 5.0),
        (selected_pts[3][0], selected_pts[3][1], selected_radii[3] + 5.0),
    ];
    let segs = [
        ([selected_pts[0][0], selected_pts[0][1]], [selected_pts[1][0], selected_pts[1][1]]),
        ([selected_pts[1][0], selected_pts[1][1]], [selected_pts[2][0], selected_pts[2][1]]),
        ([selected_pts[2][0], selected_pts[2][1]], [selected_pts[3][0], selected_pts[3][1]]),
    ];
    pick_best_placement(
        &candidates,
        anchor,
        bw,
        bh,
        &sel_circles,
        &segs,
        other_circles,
        width,
        height,
        top_inset,
        bottom_inset,
        half_diag + 16.0,
    )
}

#[allow(clippy::too_many_arguments)]
fn pick_best_placement(
    candidates: &[(f32, f32)],
    anchor: [f32; 2],
    bw: i32,
    bh: i32,
    selected_circles: &[(f32, f32, f32)],
    segments: &[([f32; 2], [f32; 2])],
    other_circles: &[(f32, f32, f32)],
    width: usize,
    height: usize,
    top_inset: usize,
    bottom_inset: usize,
    leader_threshold: f32,
) -> LabelPlacement {
    let mut best_rect = clamp_badge_to_viewport(
        anchor[0],
        anchor[1],
        bw,
        bh,
        width,
        height,
        top_inset,
        bottom_inset,
    );
    let mut best_score = f32::INFINITY;

    for (rank, &(cx, cy)) in candidates.iter().enumerate() {
        let rect = clamp_badge_to_viewport(cx, cy, bw, bh, width, height, top_inset, bottom_inset);
        let mut score = rank as f32 * 2.0;

        // Heavily penalize overlapping any of the measured atoms.
        for &(ax, ay, ar) in selected_circles {
            if rect.intersects_circle(ax, ay, ar) {
                score += 10_000.0;
            }
        }
        // Penalize overlapping measurement guide lines.
        for &(s0, s1) in segments {
            let d2 = rect_segment_distance_sq(rect, s0, s1);
            if d2 < 9.0 {
                score += 1_500.0;
            } else if d2 < 36.0 {
                score += 120.0;
            }
        }
        // Moderately penalize overlapping nearby background atoms.
        for &(ox, oy, or) in other_circles {
            if rect.intersects_circle(ox, oy, or + 2.0) {
                score += 180.0;
            }
        }
        let (rcx, rcy) = rect.center();
        let dist = (rcx - anchor[0]).hypot(rcy - anchor[1]);
        score += dist * 0.4;
        // Penalize being pushed far from requested candidate by viewport clamping.
        score += (rcx - cx).hypot(rcy - cy) * 3.0;

        if score < best_score {
            best_score = score;
            best_rect = rect;
        }
    }

    let (edge_x, edge_y) = best_rect.nearest_point_to(anchor[0], anchor[1]);
    let gap = (edge_x - anchor[0]).hypot(edge_y - anchor[1]);
    let (rcx, rcy) = best_rect.center();
    let center_dist = (rcx - anchor[0]).hypot(rcy - anchor[1]);
    let leader = if center_dist > leader_threshold && gap > 5.0 {
        Some((anchor, [edge_x, edge_y]))
    } else {
        None
    };

    LabelPlacement {
        rect: best_rect,
        leader,
    }
}

const BOND_RADIUS_ANGSTROM: f32 = 0.105;
const MIN_SCALE: f32 = 1e-3;
const MAX_SCALE: f32 = 900.0;

// Unit light vector (top-left-front) and corresponding Blinn-Phong half-vector
// with viewer along +Z: H = normalize(L + (0, 0, 1)).
const LIGHT_DIR: Point = [-0.36, -0.48, 0.80];
const HALF_VEC: Point = [-0.18973666, -0.2529822, 0.9486833];
const SUBPIXEL_OFFSETS: [(f32, f32); 4] = [
    (0.25, 0.25),
    (0.75, 0.25),
    (0.25, 0.75),
    (0.75, 0.75),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
}

impl Theme {
    pub fn toggle(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    pub fn background(self) -> u32 {
        match self {
            // VESTA-like clean light backdrop.
            Self::Light => 0xfafbfd,
            Self::Dark => 0x18212e,
        }
    }

    fn cell_edge_color(self) -> u32 {
        match self {
            Self::Light => 0x5c6878,
            Self::Dark => 0x7c8fa6,
        }
    }

    pub fn axis_color(self, axis: usize) -> u32 {
        match (self, axis) {
            (Self::Light, 0) => 0xd63031,
            (Self::Light, 1) => 0x229954,
            (Self::Light, 2) => 0x2471a3,
            (Self::Dark, 0) => 0xff6b6b,
            (Self::Dark, 1) => 0x51cf66,
            (Self::Dark, 2) => 0x4dabf7,
            _ => self.cell_edge_color(),
        }
    }

    fn axis_rgb(self, axis: usize) -> [u8; 3] {
        let c = self.axis_color(axis);
        [
            ((c >> 16) & 0xff) as u8,
            ((c >> 8) & 0xff) as u8,
            (c & 0xff) as u8,
        ]
    }

    fn selection_color(self) -> u32 {
        match self {
            Self::Light => 0x0077cc,
            Self::Dark => 0x38d9ff,
        }
    }

    fn arrow_rgb(self, imaginary: bool) -> [u8; 3] {
        match (self, imaginary) {
            (Self::Light, false) => [230, 81, 0],
            (Self::Light, true) => [216, 27, 96],
            (Self::Dark, false) => [255, 183, 77],
            (Self::Dark, true) => [255, 92, 141],
        }
    }

    fn iso_rgb(self, palette: IsoPalette, positive: bool) -> [u8; 3] {
        match (palette, self, positive) {
            (IsoPalette::Vesta, Self::Light, true) => [255, 232, 24],
            (IsoPalette::Vesta, Self::Light, false) => [20, 218, 242],
            (IsoPalette::Vesta, Self::Dark, true) => [255, 236, 56],
            (IsoPalette::Vesta, Self::Dark, false) => [56, 232, 255],
            (IsoPalette::MoRb, Self::Light, true) => [218, 48, 55],
            (IsoPalette::MoRb, Self::Light, false) => [43, 98, 220],
            (IsoPalette::MoRb, Self::Dark, true) => [255, 97, 101],
            (IsoPalette::MoRb, Self::Dark, false) => [93, 155, 255],
            (IsoPalette::MoGp, Self::Light, true) => [30, 157, 80],
            (IsoPalette::MoGp, Self::Light, false) => [147, 58, 196],
            (IsoPalette::MoGp, Self::Dark, true) => [85, 220, 133],
            (IsoPalette::MoGp, Self::Dark, false) => [204, 136, 255],
        }
    }

    fn iso_wire_color(self, palette: IsoPalette, positive: bool) -> u32 {
        if palette != IsoPalette::Vesta {
            let [r, g, b] = self.iso_rgb(palette, positive);
            return u32::from_be_bytes([0, r, g, b]);
        }
        match (self, positive) {
            (Self::Light, true) => 0xcfa000,
            (Self::Light, false) => 0x0099c4,
            (Self::Dark, true) => 0xffe848,
            (Self::Dark, false) => 0x3ce4ff,
        }
    }
    fn spin_rgb(self, up: bool) -> [u8; 3] {
        match (self, up) {
            (Self::Light, true) => [226, 46, 40],
            (Self::Light, false) => [30, 110, 224],
            (Self::Dark, true) => [255, 92, 84],
            (Self::Dark, false) => [74, 172, 255],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawStats {
    pub bonds_truncated: bool,
}

pub struct RenderOptions<'a> {
    pub transparent: bool,
    pub render_scale: f32,
    pub show_axes: bool,
    pub show_colorbar: bool,
    pub mode: DisplayMode,
    pub theme: Theme,
    pub top_inset: usize,
    pub bottom_inset: usize,
    pub show_cell: bool,
    pub dim_fixed: bool,
    pub show_spins: bool,
    pub active_mode: Option<&'a VibrationMode>,
    pub phase_offset: f32,
    pub amplitude: f32,
    pub show_arrows: bool,
    pub iso_mesh: Option<&'a IsoMesh>,
    pub iso_style: IsoStyle,
    pub iso_opacity: f32,
    pub iso_flip_sign: bool,
    pub iso_colormap: ColorMap,
    pub colorbar_label: Option<&'a str>,
    pub selected: &'a [usize],
}

#[derive(Clone, Copy, Debug)]
pub struct View {
    pub center: Point,
    pub pan_x: f32,
    pub pan_y: f32,
    // Row-major right-handed orthonormal basis: rows are camera +X (right),
    // +Y (up), and +Z (towards viewer) expressed in world coordinates.
    pub rot: [Point; 3],
    pub scale: f32,
}

fn mat3_mul(a: [Point; 3], b: [Point; 3]) -> [Point; 3] {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c])
    })
}

fn dot3(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize3(v: Point) -> Point {
    let len = dot3(v, v).sqrt();
    if len > 1e-8 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [1.0, 0.0, 0.0]
    }
}

fn orthonormalize(m: [Point; 3]) -> [Point; 3] {
    let r0 = normalize3(m[0]);
    let proj10 = dot3(m[1], r0);
    let r1 = normalize3([
        m[1][0] - proj10 * r0[0],
        m[1][1] - proj10 * r0[1],
        m[1][2] - proj10 * r0[2],
    ]);
    let r2 = cross3(r0, r1);
    [r0, r1, r2]
}

fn axis_angle_matrix(axis: Point, angle: f32) -> [Point; 3] {
    let [ux, uy, uz] = normalize3(axis);
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    [
        [t * ux * ux + c, t * ux * uy - s * uz, t * ux * uz + s * uy],
        [t * ux * uy + s * uz, t * uy * uy + c, t * uy * uz - s * ux],
        [t * ux * uz - s * uy, t * uy * uz + s * ux, t * uz * uz + c],
    ]
}

fn default_rotation() -> [Point; 3] {
    let rx = axis_angle_matrix([1.0, 0.0, 0.0], 0.25);
    let ry = axis_angle_matrix([0.0, 1.0, 0.0], 0.45);
    orthonormalize(mat3_mul(rx, ry))
}

impl View {
    #[allow(dead_code)] // Atom/cell-only compatibility wrapper.
    pub fn fit_frame(
        frame: &DisplayFrame,
        width: usize,
        view_height: usize,
        include_full_cell: bool,
    ) -> Self {
        Self::fit_frame_with_iso(frame, None, width, view_height, include_full_cell)
    }

    pub fn fit_frame_with_iso(
        frame: &DisplayFrame,
        iso_mesh: Option<&IsoMesh>,
        width: usize,
        view_height: usize,
        include_full_cell: bool,
    ) -> Self {
        let mut view = Self {
            center: [0.0, 0.0, 0.0],
            pan_x: 0.0,
            pan_y: 0.0,
            rot: default_rotation(),
            scale: 100.0,
        };
        view.refit_preserving_orientation_with_iso(frame, iso_mesh, width, view_height, include_full_cell);
        view
    }

    #[allow(dead_code)] // Atom/cell-only compatibility wrapper.
    pub fn refit_preserving_orientation(
        &mut self,
        frame: &DisplayFrame,
        width: usize,
        view_height: usize,
        include_full_cell: bool,
    ) {
        self.refit_preserving_orientation_with_iso(frame, None, width, view_height, include_full_cell);
    }

    /// Re-centers and rescales the camera around the frame and visible mesh without resetting rotation.
    pub fn refit_preserving_orientation_with_iso(
        &mut self,
        frame: &DisplayFrame,
        iso_mesh: Option<&IsoMesh>,
        width: usize,
        view_height: usize,
        include_full_cell: bool,
    ) {
        let (center, radius) = match iso_mesh {
            Some(mesh) => frame.bounds_with_iso(include_full_cell, Some(mesh)),
            None => frame.bounds(include_full_cell),
        };
        self.refit_to_bounds(center, radius, width, view_height);
    }

    pub fn refit_to_bounds(
        &mut self,
        center: Point,
        radius: f32,
        width: usize,
        view_height: usize,
    ) {
        let target_px = (width.min(view_height).max(1) as f32) * 0.42;
        self.center = center;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.scale = (target_px / radius.max(0.75)).clamp(MIN_SCALE, MAX_SCALE);
    }

    /// Returns true if the bounding sphere `(center, radius)` projects completely
    /// inside the usable viewport `[0, width] x [0, view_height]`.
    pub fn bounds_fit_viewport(
        &self,
        center: Point,
        radius: f32,
        width: usize,
        view_height: usize,
    ) -> bool {
        let [sx, sy, _] = self.project(center, width, view_height, 0, 0);
        let r_px = self.scale * radius.max(0.0);
        sx - r_px >= 0.0
            && sx + r_px <= width as f32
            && sy - r_px >= 0.0
            && sy + r_px <= view_height as f32
    }

    fn rotate_vec(&self, v: Point) -> Point {
        [
            dot3(self.rot[0], v),
            dot3(self.rot[1], v),
            dot3(self.rot[2], v),
        ]
    }

    pub fn project(
        &self,
        [x, y, z]: Point,
        width: usize,
        height: usize,
        top_inset: usize,
        bottom_inset: usize,
    ) -> Point {
        let [rx, ry, rz] = self.rotate_vec([
            x - self.center[0],
            y - self.center[1],
            z - self.center[2],
        ]);
        let view_h = height.saturating_sub(top_inset + bottom_inset).max(1) as f32;
        [
            width as f32 / 2.0 + self.pan_x + self.scale * rx,
            top_inset as f32 + view_h / 2.0 + self.pan_y - self.scale * ry,
            self.scale * rz,
        ]
    }

    /// Screen-space trackball rotation: dragging right/down always rolls the front
    /// of the model right/down relative to the current screen, with no gimbal lock.
    pub fn rotate(&mut self, dx: f32, dy: f32) -> bool {
        if !dx.is_finite() || !dy.is_finite() {
            return false;
        }
        let dist = dx.hypot(dy);
        if dist < 1e-6 {
            return false;
        }
        let axis = [dy / dist, dx / dist, 0.0];
        let angle = (dist * 0.0065).min(std::f32::consts::FRAC_PI_2);
        let delta = axis_angle_matrix(axis, angle);
        self.rot = orthonormalize(mat3_mul(delta, self.rot));
        true
    }

    /// Incremental rotation by `degrees` around the current screen X (0), Y (1), or Z (2) axis.
    pub fn step_rotate(&mut self, axis: usize, degrees: f32) -> bool {
        if !degrees.is_finite() || degrees.abs() < 1e-6 {
            return false;
        }
        let vec = match axis {
            0 => [1.0, 0.0, 0.0],
            1 => [0.0, 1.0, 0.0],
            _ => [0.0, 0.0, 1.0],
        };
        let delta = axis_angle_matrix(vec, degrees.to_radians());
        self.rot = orthonormalize(mat3_mul(delta, self.rot));
        true
    }

    /// In-plane roll around the viewing (+Z) axis.
    pub fn roll(&mut self, angle: f32) -> bool {
        if !angle.is_finite() || angle.abs() < 1e-6 {
            return false;
        }
        let delta = axis_angle_matrix([0.0, 0.0, 1.0], angle);
        self.rot = orthonormalize(mat3_mul(delta, self.rot));
        true
    }

    pub fn pan(&mut self, dx: f32, dy: f32, width: usize, height: usize) -> bool {
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
            return false;
        }
        let max_pan = (width.max(height).max(1) as f32) * 2.0;
        let next_x = (self.pan_x + dx).clamp(-max_pan, max_pan);
        let next_y = (self.pan_y + dy).clamp(-max_pan, max_pan);
        let changed = next_x != self.pan_x || next_y != self.pan_y;
        self.pan_x = next_x;
        self.pan_y = next_y;
        changed
    }

    pub fn multiply_scale(&mut self, factor: f32) {
        self.scale = (self.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
    }

    pub fn zoom(&mut self, scroll_y: f32) -> bool {
        if !scroll_y.is_finite() || scroll_y == 0.0 {
            return false;
        }
        // minifb's X11 backend increments scroll_y on both ButtonPress and ButtonRelease
        // for wheel ticks, so keep per-unit gain gentle (~12.7% per notch).
        let step = scroll_y.clamp(-4.0, 4.0);
        let next_scale = (self.scale * (0.06 * step).exp()).clamp(MIN_SCALE, MAX_SCALE);
        let changed = next_scale != self.scale;
        self.scale = next_scale;
        changed
    }

    pub fn align_axis(&mut self, axis: usize) -> bool {
        let next_rot = match axis {
            // Side view along +X (+Y right, +Z up)
            0 => [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
            // Side view along +Y (-X right, +Z up)
            1 => [[-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
            // Top-down view along +Z (+X right, +Y up)
            _ => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        };
        let changed = self.rot != next_rot || self.pan_x != 0.0 || self.pan_y != 0.0;
        self.rot = next_rot;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        changed
    }
}

pub fn displaced_position(
    base: Point,
    source_index: usize,
    mode: Option<&VibrationMode>,
    offset: f32,
) -> Point {
    if let Some(m) = mode
        && offset != 0.0
        && let Some(&disp) = m.displacements.get(source_index.saturating_sub(1))
    {
        return std::array::from_fn(|j| base[j] + offset * disp[j]);
    }
    base
}

/// Picks the front-most atom whose projected sphere covers `(mx, my)`.
pub fn pick_atom(
    frame: &DisplayFrame,
    view: &View,
    width: usize,
    height: usize,
    opts: &RenderOptions<'_>,
    mx: f32,
    my: f32,
) -> Option<usize> {
    if my < opts.top_inset as f32 || my >= (height.saturating_sub(opts.bottom_inset)) as f32 {
        return None;
    }
    let unit_scale = opts.active_mode.map_or(0.0, VibrationMode::visual_unit_scale);
    let mut best: Option<(usize, f32)> = None;
    for (idx, atom) in frame.atoms.iter().enumerate() {
        let pos = displaced_position(
            atom.position,
            atom.source_index,
            opts.active_mode,
            opts.phase_offset * opts.amplitude * unit_scale,
        );
        let p = view.project(pos, width, height, opts.top_inset, opts.bottom_inset);
        let r = (view.scale * display_radius(atom.covalent_radius, opts.mode)).max(5.0);
        let dx = mx - p[0];
        let dy = my - p[1];
        let d2 = dx * dx + dy * dy;
        if d2 <= r * r {
            let front_z = p[2] + (r * r - d2).sqrt();
            if best.is_none_or(|(_, z)| front_z > z) {
                best = Some((idx, front_z));
            }
        }
    }
    best.map(|(idx, _)| idx)
}

pub fn clip_line_to_viewport(
    a: Point,
    b: Point,
    width: usize,
    height: usize,
) -> Option<(Point, Point)> {
    if width == 0 || height == 0 || !a.iter().chain(b.iter()).all(|v| v.is_finite()) {
        return None;
    }
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let mut t0 = 0.0_f32;
    let mut t1 = 1.0_f32;
    for (p, q) in [
        (-dx, a[0]),
        (dx, width as f32 - a[0]),
        (-dy, a[1]),
        (dy, height as f32 - a[1]),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let t = q / p;
        if p < 0.0 {
            if t > t1 {
                return None;
            }
            t0 = t0.max(t);
        } else {
            if t < t0 {
                return None;
            }
            t1 = t1.min(t);
        }
    }
    let lerp = |t: f32| std::array::from_fn(|j| a[j] + (b[j] - a[j]) * t);
    Some((lerp(t0), lerp(t1)))
}

fn dim_color(rgb: [u8; 3], theme: Theme) -> [u8; 3] {
    let neutral = match theme {
        Theme::Light => 196.0_f32,
        Theme::Dark => 82.0_f32,
    };
    rgb.map(|c| (c as f32 * 0.32 + neutral * 0.68).round().clamp(0.0, 255.0) as u8)
}

fn fixed_mark_color(theme: Theme) -> u32 {
    match theme {
        Theme::Light => 0x263445,
        Theme::Dark => 0xd8e2ef,
    }
}

/// Returns anti-aliased coverage in [0, 1] for the fixed-atom visual overlay:
/// a crisp silhouette outline ring plus a centered "X" lock mark.
#[inline]
fn fixed_overlay_coverage(nx: f32, ny: f32, radius: f32) -> f32 {
    if radius < 4.0 {
        return 0.0;
    }
    let aa = (1.0 / radius).clamp(0.02, 0.12);

    // Outer silhouette outline ring near r_norm = 1.0
    let r_norm = nx.hypot(ny);
    let ring_w = (1.6 / radius).clamp(0.08, 0.24);
    let ring_cov = ((r_norm - (1.0 - ring_w - aa)) / (2.0 * aa)).clamp(0.0, 1.0) * 0.88;

    // Centered "X" lock mark
    let cross_cov = if radius >= 5.0 {
        let extent = 0.44_f32;
        let max_coord = nx.abs().max(ny.abs());
        if max_coord <= extent + aa {
            let d_diag = (nx - ny).abs().min((nx + ny).abs()) * std::f32::consts::FRAC_1_SQRT_2;
            let half_w = (1.15 / radius).clamp(0.055, 0.15);
            let line_cov = ((half_w + aa - d_diag) / (2.0 * aa)).clamp(0.0, 1.0);
            let end_cov = ((extent + aa - max_coord) / (2.0 * aa)).clamp(0.0, 1.0);
            line_cov * end_cov * 0.90
        } else {
            0.0
        }
    } else {
        0.0
    };

    ring_cov.max(cross_cov)
}

fn shade_surface(rgb: [u8; 3], nx: f32, ny: f32, nz: f32, theme: Theme, matte: bool) -> u32 {
    let diffuse = (LIGHT_DIR[0] * nx + LIGHT_DIR[1] * ny + LIGHT_DIR[2] * nz).max(0.0);
    let specular = if matte {
        0.0
    } else {
        let half_dot = (HALF_VEC[0] * nx + HALF_VEC[1] * ny + HALF_VEC[2] * nz).max(0.0);
        half_dot.powi(24) * 0.28
    };
    let rim = match theme {
        Theme::Light => 0.74 + 0.26 * nz.clamp(0.0, 1.0),
        Theme::Dark => 0.88 + 0.12 * nz.clamp(0.0, 1.0),
    };
    let intensity = (0.34 + 0.66 * diffuse) * rim;
    let [r, g, b] = rgb.map(|c| {
        let v = c as f32 * intensity + 255.0 * specular;
        v.round().clamp(0.0, 255.0) as u32
    });
    (r << 16) | (g << 8) | b
}

/// VESTA-inspired glossy two-light isosurface shader: keeps yellow/cyan luminous
/// in shadow (no muddy olive/brown) with a crisp white Blinn-Phong specular highlight.
#[inline]
fn shade_iso_surface(
    rgb: [u8; 3],
    nx: f32,
    ny: f32,
    nz: f32,
    theme: Theme,
    is_back: bool,
) -> u32 {
    // Primary key light (top-left-front) + soft fill light (bottom-right-front)
    let diff1 = (LIGHT_DIR[0] * nx + LIGHT_DIR[1] * ny + LIGHT_DIR[2] * nz).max(0.0);
    let diff2 = (0.46 * nx + 0.38 * ny + 0.802 * nz).max(0.0);
    let half_dot = (HALF_VEC[0] * nx + HALF_VEC[1] * ny + HALF_VEC[2] * nz).max(0.0);
    let specular = if is_back {
        half_dot.powi(24) * 0.14
    } else {
        half_dot.powi(36) * 0.54
    };
    let (ambient, key_w, fill_w) = match (theme, is_back) {
        (Theme::Light, false) => (0.48_f32, 0.44_f32, 0.16_f32),
        (Theme::Light, true) => (0.40_f32, 0.36_f32, 0.14_f32),
        (Theme::Dark, false) => (0.44_f32, 0.48_f32, 0.16_f32),
        (Theme::Dark, true) => (0.36_f32, 0.38_f32, 0.14_f32),
    };
    let intensity = (ambient + key_w * diff1 + fill_w * diff2).min(1.06);
    let [r, g, b] = rgb.map(|c| {
        let v = c as f32 * intensity + 255.0 * specular;
        v.round().clamp(0.0, 255.0) as u32
    });
    (r << 16) | (g << 8) | b
}

#[inline]
fn blend_rgb(bg: u32, fg: u32, alpha: f32) -> u32 {
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let r = (((bg >> 16) & 0xff) as f32 * inv + ((fg >> 16) & 0xff) as f32 * a).round() as u32;
    let g = (((bg >> 8) & 0xff) as f32 * inv + ((fg >> 8) & 0xff) as f32 * a).round() as u32;
    let b = ((bg & 0xff) as f32 * inv + (fg & 0xff) as f32 * a).round() as u32;
    (r.min(255) << 16) | (g.min(255) << 8) | b.min(255)
}

#[inline]
fn rgb_f32(color: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| ((color >> shift) & 255) as f32)
}

pub struct Canvas {
    width: usize,
    height: usize,
    pub pixels: Vec<u32>,
    // RGB in byte units, alpha in [0, 1]. Allocated only for alpha exports.
    premul: Vec<[f32; 4]>,
    transparent_active: bool,
    render_scale: f32,
    depth: Vec<f32>,
    iso_z0: Vec<f32>,
    iso_c0: Vec<u32>,
    iso_a0: Vec<f32>,
    iso_z1: Vec<f32>,
    iso_c1: Vec<u32>,
    iso_a1: Vec<f32>,
}

impl Canvas {
    pub fn with_size(width: usize, height: usize) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        Self {
            width: w,
            height: h,
            pixels: vec![Theme::Light.background(); w * h],
            premul: Vec::new(),
            transparent_active: false,
            render_scale: 1.0,
            depth: vec![f32::NEG_INFINITY; w * h],
            iso_z0: Vec::new(),
            iso_c0: Vec::new(),
            iso_a0: Vec::new(),
            iso_z1: Vec::new(),
            iso_c1: Vec::new(),
            iso_a1: Vec::new(),
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn resize(&mut self, width: usize, height: usize) -> bool {
        let w = width.max(1);
        let h = height.max(1);
        if w == self.width && h == self.height {
            return false;
        }
        self.width = w;
        self.height = h;
        self.pixels.resize(w * h, Theme::Light.background());
        if self.transparent_active {
            self.premul.resize(w * h, [0.0; 4]);
        }
        self.depth.resize(w * h, f32::NEG_INFINITY);
        if !self.iso_z0.is_empty() {
            self.iso_z0.resize(w * h, f32::NEG_INFINITY);
            self.iso_c0.resize(w * h, 0);
            self.iso_a0.resize(w * h, 0.0);
            self.iso_z1.resize(w * h, f32::NEG_INFINITY);
            self.iso_c1.resize(w * h, 0);
            self.iso_a1.resize(w * h, 0.0);
        }
        true
    }

    pub fn to_rgb_bytes(&self, supersample: usize) -> Vec<u8> {
        let ss = supersample.max(1);
        let (w, h) = (self.width / ss, self.height / ss);
        let mut out = Vec::with_capacity(w * h * 3);
        if w == 0 || h == 0 {
            return out;
        }
        let count = (ss * ss) as u64;
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0_u64; 3];
                for row in y * ss..(y + 1) * ss {
                    let start = row * self.width + x * ss;
                    for &p in &self.pixels[start..start + ss] {
                        sum[0] += u64::from((p >> 16) & 255);
                        sum[1] += u64::from((p >> 8) & 255);
                        sum[2] += u64::from(p & 255);
                    }
                }
                out.extend(sum.map(|c| ((c + count / 2) / count) as u8));
            }
        }
        out
    }

    pub fn to_rgba_bytes(&self, supersample: usize) -> Vec<u8> {
        let ss = supersample.max(1);
        let (w, h) = (self.width / ss, self.height / ss);
        let mut out = Vec::with_capacity(w * h * 4);
        if !self.transparent_active {
            for rgb in self.to_rgb_bytes(ss).chunks_exact(3) {
                out.extend([rgb[0], rgb[1], rgb[2], 255]);
            }
            return out;
        }
        if w == 0 || h == 0 {
            return out;
        }
        let count = (ss * ss) as f32;
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0.0; 4];
                for row in y * ss..(y + 1) * ss {
                    let start = row * self.width + x * ss;
                    for p in &self.premul[start..start + ss] {
                        for (sum, channel) in sum.iter_mut().zip(p) {
                            *sum += channel;
                        }
                    }
                }
                let [pr, pg, pb, pa] = sum.map(|v| v / count);
                let alpha = (pa * 255.0).round().clamp(0.0, 255.0) as u8;
                if pa <= 1e-6 || alpha == 0 {
                    out.extend([0; 4]);
                } else {
                    out.extend([pr, pg, pb].map(|c| (c / pa).round().clamp(0.0, 255.0) as u8));
                    out.push(alpha);
                }
            }
        }
        out
    }

    #[inline]
    fn write_opaque(&mut self, idx: usize, color: u32) {
        if self.transparent_active {
            let [r, g, b] = rgb_f32(color);
            self.premul[idx] = [r, g, b, 1.0];
        } else {
            self.pixels[idx] = color;
        }
    }

    #[inline]
    fn blend_over_idx(&mut self, idx: usize, color: u32, alpha: f32) {
        if self.transparent_active {
            let a = alpha.clamp(0.0, 1.0);
            let inv = 1.0 - a;
            let [r, g, b] = rgb_f32(color);
            let [dr, dg, db, da] = self.premul[idx];
            self.premul[idx] = [r * a + dr * inv, g * a + dg * inv, b * a + db * inv, a + da * inv];
        } else {
            self.pixels[idx] = blend_rgb(self.pixels[idx], color, alpha);
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        if w <= 0 || h <= 0 {
            return;
        }
        let x0 = x.max(0).min(self.width as i32);
        let y0 = y.max(0).min(self.height as i32);
        let x1 = (x + w).max(0).min(self.width as i32);
        let y1 = (y + h).max(0).min(self.height as i32);
        for py in y0..y1 {
            let row = py as usize * self.width;
            for px in x0..x1 {
                self.write_opaque(row + px as usize, color);
            }
        }
    }

    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        if w <= 0 || h <= 0 {
            return;
        }
        let s = self.render_scale.round().max(1.0) as i32;
        self.fill_rect(x, y, w, s, color);
        self.fill_rect(x, y + h - s, w, s, color);
        self.fill_rect(x, y, s, h, color);
        self.fill_rect(x + w - s, y, s, h, color);
    }

    #[inline]
    fn plot(&mut self, x: i32, y: i32, depth: f32, color: u32) {
        if x >= 0 && y >= 0 && x < self.width as i32 && y < self.height as i32 {
            let i = y as usize * self.width + x as usize;
            if depth > self.depth[i] {
                self.depth[i] = depth;
                self.write_opaque(i, color);
            }
        }
    }

    #[inline]
    fn blend_if_closer(&mut self, x: i32, y: i32, depth: f32, color: u32, alpha: f32) {
        if x >= 0 && y >= 0 && x < self.width as i32 && y < self.height as i32 {
            let i = y as usize * self.width + x as usize;
            if depth > self.depth[i] {
                self.blend_over_idx(i, color, alpha);
            }
        }
    }

    pub fn line(&mut self, a: Point, b: Point, color: u32) {
        self.line_dashed(a, b, color, false);
    }

    fn line_dashed(&mut self, a: Point, b: Point, color: u32, dashed: bool) {
        let Some((a, b)) = clip_line_to_viewport(a, b, self.width, self.height) else {
            return;
        };
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let dz = b[2] - a[2];
        let steep = dy.abs() > dx.abs();
        let major = if steep { dy.abs() } else { dx.abs() };
        let steps = major.ceil().max(1.0) as usize;
        for i in 0..=steps {
            if dashed && (i / (6.0 * self.render_scale) as usize) % 2 == 1 {
                continue;
            }
            let t = i as f32 / steps as f32;
            let x = a[0] + dx * t;
            let y = a[1] + dy * t;
            let z = a[2] + dz * t;
            if self.render_scale > 1.0 {
                // Widen the line in the minor direction before box filtering.
                let (major, minor) = if steep { (y, x) } else { (x, y) };
                let lo = minor - self.render_scale * 0.5;
                let hi = minor + self.render_scale * 0.5;
                for p in lo.floor() as i32..hi.ceil() as i32 {
                    let coverage = hi.min(p as f32 + 1.0) - lo.max(p as f32);
                    let major = major.floor() as i32;
                    let (px, py) = if steep { (p, major) } else { (major, p) };
                    self.blend_if_closer(px, py, z, color, coverage);
                }
            } else if steep {
                let py = y.floor() as i32;
                let fx = x - 0.5;
                let px = fx.floor() as i32;
                let frac = fx - px as f32;
                self.blend_if_closer(px, py, z, color, 1.0 - frac);
                self.blend_if_closer(px + 1, py, z, color, frac);
            } else {
                let px = x.floor() as i32;
                let fy = y - 0.5;
                let py = fy.floor() as i32;
                let frac = fy - py as f32;
                self.blend_if_closer(px, py, z, color, 1.0 - frac);
                self.blend_if_closer(px, py + 1, z, color, frac);
            }
        }
    }

    fn ring_overlay(&mut self, [cx, cy, _cz]: Point, radius: f32, color: u32) {
        if !cx.is_finite() || !cy.is_finite() || !radius.is_finite() || radius <= 0.0 {
            return;
        }
        let r_out = radius + 3.0 * self.render_scale;
        let r_in = (radius + 0.6 * self.render_scale).max(0.0);
        let min_x = (cx - r_out - 1.0).floor().max(0.0);
        let max_x = (cx + r_out + 1.0).ceil().min((self.width - 1) as f32);
        let min_y = (cy - r_out - 1.0).floor().max(0.0);
        let max_y = (cy + r_out + 1.0).ceil().min((self.height - 1) as f32);
        if min_x > max_x || min_y > max_y {
            return;
        }
        for y in min_y as i32..=max_y as i32 {
            let dy = y as f32 + 0.5 - cy;
            for x in min_x as i32..=max_x as i32 {
                let dx = x as f32 + 0.5 - cx;
                let d = dx.hypot(dy);
                if d >= r_in - 0.8 && d <= r_out + 0.8 {
                    let cov_in = (d - (r_in - 0.5)).clamp(0.0, 1.0);
                    let cov_out = ((r_out + 0.5) - d).clamp(0.0, 1.0);
                    let alpha = cov_in.min(cov_out);
                    if alpha > 0.0 {
                        let idx = y as usize * self.width + x as usize;
                        self.blend_over_idx(idx, color, alpha);
                    }
                }
            }
        }
    }

    pub fn sphere(&mut self, center: Point, radius: f32, rgb: [u8; 3], theme: Theme) {
        self.sphere_styled(center, radius, rgb, theme, false, false);
    }

    fn sphere_styled(
        &mut self,
        [cx, cy, cz]: Point,
        radius: f32,
        rgb: [u8; 3],
        theme: Theme,
        matte: bool,
        fixed_mark: bool,
    ) {
        if !cx.is_finite()
            || !cy.is_finite()
            || !cz.is_finite()
            || !radius.is_finite()
            || radius <= 0.0
        {
            return;
        }
        let min_x = (cx - radius - 1.0).floor().max(0.0);
        let max_x = (cx + radius + 1.0).ceil().min((self.width - 1) as f32);
        let min_y = (cy - radius - 1.0).floor().max(0.0);
        let max_y = (cy + radius + 1.0).ceil().min((self.height - 1) as f32);
        if min_x > max_x || min_y > max_y {
            return;
        }

        let inv_r = 1.0 / radius;
        let inner_r = (radius - 0.85).max(0.0);
        let inner_r2 = inner_r * inner_r;
        let outer_r = radius + 0.85;
        let outer_r2 = outer_r * outer_r;
        let cross_col = if fixed_mark { fixed_mark_color(theme) } else { 0 };

        for y in min_y as i32..=max_y as i32 {
            let dy_c = y as f32 + 0.5 - cy;
            let dy_c2 = dy_c * dy_c;
            for x in min_x as i32..=max_x as i32 {
                let dx_c = x as f32 + 0.5 - cx;
                let dist2 = dx_c * dx_c + dy_c2;
                if dist2 > outer_r2 {
                    continue;
                }
                if dist2 <= inner_r2 {
                    let nx = dx_c * inv_r;
                    let ny = dy_c * inv_r;
                    let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
                    let mut color = shade_surface(rgb, nx, ny, nz, theme, matte);
                    if fixed_mark {
                        let cov = fixed_overlay_coverage(nx, ny, radius / self.render_scale);
                        if cov > 0.0 {
                            color = blend_rgb(color, cross_col, cov);
                        }
                    }
                    self.plot(x, y, cz + radius * nz, color);
                    continue;
                }
                let mut hits = 0u32;
                let mut nx_sum = 0.0_f32;
                let mut ny_sum = 0.0_f32;
                let mut nz_sum = 0.0_f32;
                let mut z_max = f32::NEG_INFINITY;
                for (ox, oy) in SUBPIXEL_OFFSETS {
                    let nx = (x as f32 + ox - cx) * inv_r;
                    let ny = (y as f32 + oy - cy) * inv_r;
                    let nz2 = 1.0 - nx * nx - ny * ny;
                    if nz2 >= 0.0 {
                        let nz = nz2.sqrt();
                        hits += 1;
                        nx_sum += nx;
                        ny_sum += ny;
                        nz_sum += nz;
                        z_max = z_max.max(cz + radius * nz);
                    }
                }
                if hits == 0 {
                    continue;
                }
                let inv_hits = 1.0 / hits as f32;
                let nx_avg = nx_sum * inv_hits;
                let ny_avg = ny_sum * inv_hits;
                let nz_avg = nz_sum * inv_hits;
                let mut color = shade_surface(rgb, nx_avg, ny_avg, nz_avg, theme, matte);
                if fixed_mark {
                    let cov = fixed_overlay_coverage(nx_avg, ny_avg, radius / self.render_scale);
                    if cov > 0.0 {
                        color = blend_rgb(color, cross_col, cov);
                    }
                }
                if hits == 4 {
                    self.plot(x, y, z_max, color);
                } else {
                    self.blend_if_closer(x, y, z_max, color, hits as f32 * 0.25);
                }
            }
        }
    }

    pub fn cylinder(&mut self, a: Point, b: Point, radius: f32, rgb: [u8; 3], theme: Theme) {
        self.tapered_cylinder(a, b, radius, radius, rgb, theme, false);
    }

    fn tapered_cylinder(
        &mut self,
        a: Point,
        b: Point,
        r_start: f32,
        r_end: f32,
        rgb: [u8; 3],
        theme: Theme,
        matte: bool,
    ) {
        if !a.iter().chain(b.iter()).all(|v| v.is_finite())
            || !r_start.is_finite()
            || !r_end.is_finite()
            || (r_start <= 0.0 && r_end <= 0.0)
        {
            return;
        }
        let max_r = r_start.max(r_end);
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let dz = b[2] - a[2];
        let len2d = dx.hypot(dy);
        if len2d < 1e-4 {
            return;
        }
        let len3d = len2d.hypot(dz);
        let ux = dx / len2d;
        let uy = dy / len2d;
        let vx = -uy;
        let vy = ux;
        let wx = -(dz / len3d) * ux;
        let wy = -(dz / len3d) * uy;
        let wz = len2d / len3d;

        let min_x = (a[0].min(b[0]) - max_r - 1.0).floor().max(0.0);
        let max_x = (a[0].max(b[0]) + max_r + 1.0)
            .ceil()
            .min((self.width - 1) as f32);
        let min_y = (a[1].min(b[1]) - max_r - 1.0).floor().max(0.0);
        let max_y = (a[1].max(b[1]) + max_r + 1.0)
            .ceil()
            .min((self.height - 1) as f32);
        if min_x > max_x || min_y > max_y {
            return;
        }

        let uniform = (r_start - r_end).abs() < 1e-4;
        let inner_r = (r_start.min(r_end) - 0.85).max(0.0);
        let outer_r = max_r + 0.85;

        for y in min_y as i32..=max_y as i32 {
            let py_c = y as f32 + 0.5 - a[1];
            for x in min_x as i32..=max_x as i32 {
                let px_c = x as f32 + 0.5 - a[0];
                let s_c = px_c * ux + py_c * uy;
                if s_c < -0.85 || s_c > len2d + 0.85 {
                    continue;
                }
                let d_c = px_c * vx + py_c * vy;
                if d_c.abs() > outer_r {
                    continue;
                }
                if uniform && s_c >= 0.85 && s_c <= len2d - 0.85 && d_c.abs() <= inner_r {
                    let w = d_c / r_start;
                    let nz_cyl = (1.0 - w * w).max(0.0).sqrt();
                    let t = s_c / len2d;
                    let color = shade_surface(
                        rgb,
                        w * vx + nz_cyl * wx,
                        w * vy + nz_cyl * wy,
                        nz_cyl * wz,
                        theme,
                        matte,
                    );
                    self.plot(x, y, a[2] + dz * t + r_start * nz_cyl, color);
                    continue;
                }
                let mut hits = 0u32;
                let mut nx_sum = 0.0_f32;
                let mut ny_sum = 0.0_f32;
                let mut nz_sum = 0.0_f32;
                let mut z_max = f32::NEG_INFINITY;
                for (ox, oy) in SUBPIXEL_OFFSETS {
                    let px = x as f32 + ox - a[0];
                    let py = y as f32 + oy - a[1];
                    let s = px * ux + py * uy;
                    if s < 0.0 || s > len2d {
                        continue;
                    }
                    let t = s / len2d;
                    let r = r_start + (r_end - r_start) * t;
                    if r <= 1e-4 {
                        continue;
                    }
                    let w = (px * vx + py * vy) / r;
                    let nz_cyl2 = 1.0 - w * w;
                    if nz_cyl2 >= 0.0 {
                        let nz_cyl = nz_cyl2.sqrt();
                        hits += 1;
                        nx_sum += w * vx + nz_cyl * wx;
                        ny_sum += w * vy + nz_cyl * wy;
                        nz_sum += nz_cyl * wz;
                        z_max = z_max.max(a[2] + dz * t + r * nz_cyl);
                    }
                }
                if hits == 0 {
                    continue;
                }
                let inv_hits = 1.0 / hits as f32;
                let color = shade_surface(
                    rgb,
                    nx_sum * inv_hits,
                    ny_sum * inv_hits,
                    nz_sum * inv_hits,
                    theme,
                    matte,
                );
                if hits == 4 {
                    self.plot(x, y, z_max, color);
                } else {
                    self.blend_if_closer(x, y, z_max, color, hits as f32 * 0.25);
                }
            }
        }
    }

    pub fn arrow(&mut self, start: Point, tip: Point, rgb: [u8; 3], theme: Theme) {
        self.arrow_scaled(start, tip, rgb, theme, 1.0);
    }

    fn arrow_scaled(&mut self, start: Point, tip: Point, rgb: [u8; 3], theme: Theme, rs: f32) {
        let dx = tip[0] - start[0];
        let dy = tip[1] - start[1];
        let dz = tip[2] - start[2];
        let len = (dx * dx + dy * dy + dz * dz).sqrt();
        if len < 4.0 * rs {
            return;
        }
        let head_frac = (14.0 * rs / len).clamp(0.22, 0.45);
        let neck: Point = std::array::from_fn(|j| start[j] + (tip[j] - start[j]) * (1.0 - head_frac));
        let shaft_r = (len * 0.05).clamp(2.0 * rs, 4.0 * rs);
        let head_r = shaft_r * 2.3;
        self.tapered_cylinder(start, neck, shaft_r, shaft_r, rgb, theme, false);
        self.tapered_cylinder(neck, tip, head_r, 0.2 * rs, rgb, theme, false);
    }

    fn scene_arrow(&mut self, start: Point, tip: Point, rgb: [u8; 3], theme: Theme) {
        if self.render_scale == 1.0 {
            self.arrow(start, tip, rgb, theme);
        } else {
            self.arrow_scaled(start, tip, rgb, theme, self.render_scale);
        }
    }

    fn draw_isosurface(&mut self, mesh: &IsoMesh, view: &View, opts: &RenderOptions<'_>) {
        let w = self.width;
        let h = self.height;
        let min_y_clip = opts.top_inset as i32;
        let max_y_clip = (h.saturating_sub(opts.bottom_inset) as i32) - 1;
        let max_x_clip = w as i32 - 1;
        if max_x_clip < 0 || max_y_clip < min_y_clip {
            return;
        }

        if opts.iso_style == IsoStyle::Wireframe {
            let pos_wire = opts.theme.iso_wire_color(mesh.palette, true);
            let neg_wire = opts.theme.iso_wire_color(mesh.palette, false);
            let inv_span = 1.0 / (mesh.color_max - mesh.color_min).max(1e-12);
            for tri in &mesh.triangles {
                let p0 = view.project(tri.p[0], w, h, opts.top_inset, opts.bottom_inset);
                let p1 = view.project(tri.p[1], w, h, opts.top_inset, opts.bottom_inset);
                let p2 = view.project(tri.p[2], w, h, opts.top_inset, opts.bottom_inset);
                let area2 = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p1[1] - p0[1]) * (p2[0] - p0[0]);
                if area2 >= -1e-4 {
                    continue;
                }
                let col = if mesh.has_color_map {
                    let t = if mesh.custom_color_range {
                        let avg = tri.color_val.map(f64::from).into_iter().sum::<f64>() / 3.0;
                        custom_color_position(mesh, avg)
                    } else {
                        let avg = (tri.color_val[0] + tri.color_val[1] + tri.color_val[2]) * (1.0 / 3.0);
                        (avg - mesh.color_min) * inv_span
                    };
                    let [r, g, b] = opts.iso_colormap.sample(t);
                    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
                } else if tri.positive {
                    pos_wire
                } else {
                    neg_wire
                };
                self.line_dashed(p0, p1, col, false);
                self.line_dashed(p1, p2, col, false);
                self.line_dashed(p2, p0, col, false);
            }
            if mesh.has_color_map && opts.show_colorbar {
                self.draw_color_scale_bar(mesh, opts);
            }
            return;
        }

        let pos_rgb = opts.theme.iso_rgb(mesh.palette, true);
        let neg_rgb = opts.theme.iso_rgb(mesh.palette, false);
        let smooth = opts.iso_style == IsoStyle::Smooth;
        let base_opacity = opts.iso_opacity.clamp(0.15, 0.96);

        if smooth {
            let n_px = w * h;
            if self.iso_z0.len() != n_px {
                self.iso_z0.resize(n_px, f32::NEG_INFINITY);
                self.iso_c0.resize(n_px, 0);
                self.iso_a0.resize(n_px, 0.0);
                self.iso_z1.resize(n_px, f32::NEG_INFINITY);
                self.iso_c1.resize(n_px, 0);
                self.iso_a1.resize(n_px, 0.0);
            }
            let start = min_y_clip as usize * w;
            let end = (max_y_clip as usize + 1) * w;
            self.iso_z0[start..end].fill(f32::NEG_INFINITY);
            self.iso_z1[start..end].fill(f32::NEG_INFINITY);
        }

        for tri in &mesh.triangles {
            let p0 = view.project(tri.p[0], w, h, opts.top_inset, opts.bottom_inset);
            let p1 = view.project(tri.p[1], w, h, opts.top_inset, opts.bottom_inset);
            let p2 = view.project(tri.p[2], w, h, opts.top_inset, opts.bottom_inset);
            let area2 = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p1[1] - p0[1]) * (p2[0] - p0[0]);
            if !area2.is_finite() || area2.abs() < 1e-4 {
                continue;
            }
            let bx0 = p0[0].min(p1[0]).min(p2[0]);
            let bx1 = p0[0].max(p1[0]).max(p2[0]);
            let by0 = p0[1].min(p1[1]).min(p2[1]);
            let by1 = p0[1].max(p1[1]).max(p2[1]);
            if bx1 < 0.0
                || bx0 > max_x_clip as f32
                || by1 < min_y_clip as f32
                || by0 > max_y_clip as f32
            {
                continue;
            }
            let is_back = area2 > 0.0;
            let n0 = view.rotate_vec(tri.n[0]);
            let n1 = view.rotate_vec(tri.n[1]);
            let n2 = view.rotate_vec(tri.n[2]);
            let rgb = if tri.positive { pos_rgb } else { neg_rgb };
            let cmap = if mesh.has_color_map {
                Some((tri.color_val, mesh, opts.iso_colormap))
            } else {
                None
            };
            self.rasterize_iso_triangle(
                [p0, p1, p2],
                [n0, n1, n2],
                area2,
                is_back,
                rgb,
                cmap,
                opts.theme,
                smooth,
                base_opacity,
                min_y_clip,
                max_y_clip,
            );
        }

        if smooth {
            for py in min_y_clip..=max_y_clip {
                let row = py as usize * w;
                for px in 0..w {
                    let idx = row + px;
                    if self.iso_z0[idx].is_finite() {
                        if self.iso_z1[idx].is_finite() {
                            self.blend_over_idx(idx, self.iso_c1[idx], self.iso_a1[idx] * 0.68);
                        }
                        self.blend_over_idx(idx, self.iso_c0[idx], self.iso_a0[idx]);
                    }
                }
            }
        }

        if mesh.has_color_map && opts.show_colorbar {
            self.draw_color_scale_bar(mesh, opts);
        }
    }

    fn draw_color_scale_bar(&mut self, mesh: &IsoMesh, opts: &RenderOptions<'_>) {
        let s = self.render_scale.round().max(1.0) as i32;
        let mut bar_w = 184 * s;
        let bar_h = 12 * s;
        let pad_x = 16 * s;
        if let Some(label) = opts.colorbar_label {
            bar_w = bar_w.max(text_width(label, s)).min((self.width as i32 - 24 * s).max(1));
        }
        let x0 = (self.width as i32 - bar_w - pad_x).max(8 * s);
        let y0 = (self.height.saturating_sub(opts.bottom_inset) as i32 - 34 * s).max(8 * s);
        let colormap = opts.iso_colormap;
        let (panel_bg, border, fg, muted) = match opts.theme {
            Theme::Light => (0xfafbfd_u32, 0xcfd7e0_u32, 0x1f2937_u32, 0x526071_u32),
            Theme::Dark => (0x1c2736_u32, 0x3a4c64_u32, 0xe6edf5_u32, 0x9fb0c5_u32),
        };
        self.fill_rect(x0 - 8 * s, y0 - 16 * s, bar_w + 16 * s, bar_h + 38 * s, panel_bg);
        self.stroke_rect(x0 - 8 * s, y0 - 16 * s, bar_w + 16 * s, bar_h + 38 * s, border);
        if let Some(label) = opts.colorbar_label {
            draw_colorbar_label(self, x0, y0 - 12 * s, label, muted, s, bar_w);
        } else if opts.iso_flip_sign {
            draw_text(self, x0, y0 - 12 * s, &format!("{} (-V)", colormap.label()), muted, s);
        } else {
            draw_text(self, x0, y0 - 12 * s, colormap.label(), muted, s);
        }
        for dx in 0..bar_w {
            let t = dx as f32 / (bar_w - 1).max(1) as f32;
            let [r, g, b] = colormap.sample(t);
            let col = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
            self.fill_rect(x0 + dx, y0, 1, bar_h, col);
        }
        self.stroke_rect(x0, y0, bar_w, bar_h, border);
        let fmt = |v: f32| -> String {
            if !v.is_finite() || v == 0.0 || (!mesh.custom_color_range && v.abs() < 1e-12) {
                "0".to_string()
            } else {
                let s = if v < 0.0 { "-" } else { "" };
                format!("{s}{}", format_iso_value(v.abs()))
            }
        };
        let lo_txt = fmt(mesh.color_min);
        let hi_txt = fmt(mesh.color_max);
        draw_text(self, x0, y0 + bar_h + 5 * s, &lo_txt, fg, s);
        let hw = text_width(&hi_txt, s);
        draw_text(self, x0 + bar_w - hw, y0 + bar_h + 5 * s, &hi_txt, fg, s);
    }

    #[allow(clippy::too_many_arguments)]
    fn rasterize_iso_triangle(
        &mut self,
        p: [Point; 3],
        n: [Point; 3],
        area2: f32,
        is_back: bool,
        rgb: [u8; 3],
        color_map: Option<([f32; 3], &IsoMesh, ColorMap)>,
        theme: Theme,
        smooth_peel: bool,
        base_opacity: f32,
        min_y_clip: i32,
        max_y_clip: i32,
    ) {
        let [p0, p1, p2] = p;
        let inv_area = 1.0 / area2;

        let min_x = (p0[0].min(p1[0]).min(p2[0]).floor() as i32).max(0);
        let max_x = (p0[0].max(p1[0]).max(p2[0]).ceil() as i32).min(self.width as i32 - 1);
        let min_y = (p0[1].min(p1[1]).min(p2[1]).floor() as i32).max(min_y_clip);
        let max_y = (p0[1].max(p1[1]).max(p2[1]).ceil() as i32).min(max_y_clip);
        if min_x > max_x || min_y > max_y {
            return;
        }

        let e12_dx = p2[0] - p1[0];
        let e12_dy = p2[1] - p1[1];
        let e20_dx = p0[0] - p2[0];
        let e20_dy = p0[1] - p2[1];
        let e01_dx = p1[0] - p0[0];
        let e01_dy = p1[1] - p0[1];
        let flip = if is_back { -1.0_f32 } else { 1.0_f32 };

        for py in min_y..=max_y {
            let fy = py as f32 + 0.5;
            let row = py as usize * self.width;
            for px in min_x..=max_x {
                let fx = px as f32 + 0.5;
                // Tiny negative edge tolerance closes 1px cracks cleanly with zero seams under Z-peel
                let w0 = (e12_dx * (fy - p1[1]) - e12_dy * (fx - p1[0])) * inv_area;
                if w0 < -1e-4 {
                    continue;
                }
                let w1 = (e20_dx * (fy - p2[1]) - e20_dy * (fx - p2[0])) * inv_area;
                if w1 < -1e-4 {
                    continue;
                }
                let w2 = (e01_dx * (fy - p0[1]) - e01_dy * (fx - p0[0])) * inv_area;
                if w2 < -1e-4 {
                    continue;
                }

                let z = w0 * p0[2] + w1 * p1[2] + w2 * p2[2];
                let idx = row + px as usize;
                if z <= self.depth[idx] {
                    continue;
                }

                // Interpolate camera-space normal (invert Y to match screen-space LIGHT_DIR)
                let nx = flip * (w0 * n[0][0] + w1 * n[1][0] + w2 * n[2][0]);
                let ny = flip * -(w0 * n[0][1] + w1 * n[1][1] + w2 * n[2][1]);
                let nz = flip * (w0 * n[0][2] + w1 * n[1][2] + w2 * n[2][2]);
                let nlen = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-6);
                let ux = nx / nlen;
                let uy = ny / nlen;
                let uz = (nz / nlen).abs();

                let frag_rgb = if let Some((cv, mesh, cm)) = color_map {
                    let t = if mesh.custom_color_range {
                        let [a, b, c] = cv.map(f64::from);
                        custom_color_position(mesh, f64::from(w0) * a + f64::from(w1) * b + f64::from(w2) * c)
                    } else {
                        let c = w0 * cv[0] + w1 * cv[1] + w2 * cv[2];
                        (c - mesh.color_min) / (mesh.color_max - mesh.color_min).max(1e-12)
                    };
                    cm.sample(t)
                } else {
                    rgb
                };

                let color = shade_iso_surface(frag_rgb, ux, uy, uz, theme, is_back);
                if smooth_peel {
                    let fresnel = (1.0 - uz).powi(2);
                    let alpha = if is_back {
                        (base_opacity * 0.62).clamp(0.10, 0.80)
                    } else {
                        (base_opacity + (1.0 - base_opacity) * 0.42 * fresnel).clamp(0.15, 0.96)
                    };
                    let z0 = self.iso_z0[idx];
                    let peel_gap = 1.25 * self.render_scale;
                    if z > z0 {
                        if z0.is_finite() && (z - z0) > peel_gap && z0 > self.iso_z1[idx] {
                            self.iso_z1[idx] = z0;
                            self.iso_c1[idx] = self.iso_c0[idx];
                            self.iso_a1[idx] = self.iso_a0[idx];
                        }
                        self.iso_z0[idx] = z;
                        self.iso_c0[idx] = color;
                        self.iso_a0[idx] = alpha;
                    } else if (z0 - z) > peel_gap && z > self.iso_z1[idx] {
                        self.iso_z1[idx] = z;
                        self.iso_c1[idx] = color;
                        self.iso_a1[idx] = alpha;
                    }
                } else {
                    self.depth[idx] = z;
                    self.write_opaque(idx, color);
                }
            }
        }
    }

    fn draw_orientation_axes(&mut self, view: &View, theme: Theme, bottom_inset: usize) {
        let usable_h = self.height.saturating_sub(bottom_inset).max(1);
        let rs = self.render_scale;
        let margin = (52.0 * rs)
            .min(self.width as f32 * 0.25)
            .min(usable_h as f32 * 0.25);
        let origin = [margin, usable_h as f32 - margin, 1.0e5_f32];
        let axis_len = (margin * 0.60).clamp(14.0 * rs, 34.0 * rs);
        let unit_axes: [Point; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let mut items: [(usize, Point); 3] = std::array::from_fn(|idx| {
            let [rx, ry, rz] = view.rotate_vec(unit_axes[idx]);
            (
                idx,
                [
                    origin[0] + axis_len * rx,
                    origin[1] - axis_len * ry,
                    origin[2] + axis_len * rz,
                ],
            )
        });
        items.sort_by(|a, b| a.1[2].total_cmp(&b.1[2]));
        for (idx, tip) in items {
            let rgb = theme.axis_rgb(idx);
            self.cylinder(origin, tip, 2.2 * rs, rgb, theme);
            self.sphere(tip, 4.5 * rs, rgb, theme);
        }
        let hub_rgb = match theme {
            Theme::Light => [92, 104, 120],
            Theme::Dark => [160, 174, 192],
        };
        self.sphere(origin, 3.8 * rs, hub_rgb, theme);
    }

    fn draw_badge_rect(&mut self, rect: UiRect, text: &str, theme: Theme, accent: u32) {
        if text.is_empty() {
            return;
        }
        let (bg, fg) = match theme {
            Theme::Light => (0xffffff_u32, 0x162230_u32),
            Theme::Dark => (0x16202d_u32, 0xf1f5f9_u32),
        };
        self.fill_rect(rect.x, rect.y, rect.w, rect.h, bg);
        self.stroke_rect(rect.x, rect.y, rect.w, rect.h, accent);
        let s = self.render_scale.round().max(1.0) as i32;
        draw_text(self, rect.x + 5 * s, rect.y + 3 * s, text, fg, s);
    }

    fn draw_polyline_overlay(&mut self, pts: &[Point], color: u32, thick: bool) {
        for seg in pts.windows(2) {
            let p0 = [seg[0][0], seg[0][1], 5.0e4];
            let p1 = [seg[1][0], seg[1][1], 5.0e4];
            self.line_dashed(p0, p1, color, false);
            if thick {
                let dx = p1[0] - p0[0];
                let dy = p1[1] - p0[1];
                let len = dx.hypot(dy);
                if len > 1e-4 {
                    let nx = -dy / len * 0.75 * self.render_scale;
                    let ny = dx / len * 0.75 * self.render_scale;
                    self.line_dashed(
                        [p0[0] + nx, p0[1] + ny, 5.0e4],
                        [p1[0] + nx, p1[1] + ny, 5.0e4],
                        color,
                        false,
                    );
                    self.line_dashed(
                        [p0[0] - nx, p0[1] - ny, 5.0e4],
                        [p1[0] - nx, p1[1] - ny, 5.0e4],
                        color,
                        false,
                    );
                }
            }
        }
    }

    fn draw_arc_endpoint_dot(&mut self, cx: f32, cy: f32, r: f32, color: u32) {
        let min_x = (cx - r - 1.0).floor().max(0.0) as i32;
        let max_x = (cx + r + 1.0).ceil().min((self.width - 1) as f32) as i32;
        let min_y = (cy - r - 1.0).floor().max(0.0) as i32;
        let max_y = (cy + r + 1.0).ceil().min((self.height - 1) as f32) as i32;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                if d <= r + 0.5 {
                    let alpha = (r + 0.5 - d).clamp(0.0, 1.0);
                    let idx = y as usize * self.width + x as usize;
                    self.blend_over_idx(idx, color, alpha);
                }
            }
        }
    }

    pub fn draw_status_bar(
        &mut self,
        primary: &str,
        secondary: &str,
        theme: Theme,
        highlight: bool,
        show_clear_btn: bool,
        clear_hovered: bool,
        clear_pressed: bool,
    ) {
        let w = self.width as i32;
        let h = STATUS_BAR_HEIGHT as i32;
        let y0 = (self.height as i32 - h).max(0);
        let (bg, border, fg, muted, btn_bg, btn_hover, btn_press) = match theme {
            Theme::Light => (
                0xf1f4f8_u32,
                0xcfd7e0_u32,
                0x162230_u32,
                0x5d6b7c_u32,
                0xffffff_u32,
                0xe6eef8_u32,
                0xd5e3f5_u32,
            ),
            Theme::Dark => (
                0x1f2a3a_u32,
                0x36465d_u32,
                0xf1f5f9_u32,
                0x94a6bc_u32,
                0x28364a_u32,
                0x334660_u32,
                0x3e5676_u32,
            ),
        };
        self.fill_rect(0, y0, w, h, bg);
        self.fill_rect(0, y0, w, 1, border);

        let mut right_edge = w - 12;
        if show_clear_btn {
            let r = clear_button_rect(self.width, self.height);
            let fill = if clear_pressed {
                btn_press
            } else if clear_hovered {
                btn_hover
            } else {
                btn_bg
            };
            self.fill_rect(r.x, r.y, r.w, r.h, fill);
            self.stroke_rect(r.x, r.y, r.w, r.h, border);
            let label = "Clear (C)";
            let lw = text_width(label, 1);
            draw_text(self, r.x + (r.w - lw) / 2, r.y + (r.h - 7) / 2, label, fg, 1);
            right_edge = r.x - 12;
        }

        let sec_w = if secondary.is_empty() {
            0
        } else {
            text_width(secondary, 1) + 16
        };
        let avail_primary = (right_edge - 12 - sec_w).max(80);
        let primary_scale = if highlight && text_width(primary, 2) <= avail_primary {
            2
        } else {
            1
        };
        let primary_col = if highlight { fg } else { muted };
        let py = y0 + (h - 7 * primary_scale) / 2;
        draw_text(self, 12, py, primary, primary_col, primary_scale);

        if !secondary.is_empty() {
            let sw = text_width(secondary, 1);
            let sx = right_edge - sw;
            if sx > 12 + text_width(primary, primary_scale) + 16 {
                let sy = y0 + (h - 7) / 2;
                draw_text(self, sx, sy, secondary, muted, 1);
            }
        }
    }

    pub fn draw(&mut self, frame: &DisplayFrame, view: &View, opts: &RenderOptions<'_>) -> DrawStats {
        let mut bonds_truncated = false;
        self.transparent_active = opts.transparent;
        if opts.transparent {
            self.pixels.fill(0);
            self.premul.resize(self.width * self.height, [0.0; 4]);
            self.premul.fill([0.0; 4]);
        } else {
            if !self.premul.is_empty() {
                self.premul = Vec::new();
            }
            self.pixels.fill(opts.theme.background());
        }
        let rs = opts.render_scale.max(1.0);
        self.render_scale = rs;
        self.depth.fill(f32::NEG_INFINITY);

        let w = self.width;
        let h = self.height;

        if opts.show_cell
            && let Some(cell) = &frame.cell
        {
            let corners: [Point; 8] = cell_corners(cell)
                .map(|pt| view.project(pt, w, h, opts.top_inset, opts.bottom_inset));
            let neutral = opts.theme.cell_edge_color();
            for (i, &corner) in corners.iter().enumerate() {
                for (axis_idx, bit) in [1_usize, 2, 4].iter().enumerate() {
                    if i & bit == 0 {
                        let color = if i == 0 {
                            opts.theme.axis_color(axis_idx)
                        } else {
                            neutral
                        };
                        self.line(corner, corners[i | bit], color);
                    }
                }
            }
        }

        let unit_scale = opts.active_mode.map_or(0.0, VibrationMode::visual_unit_scale);
        let eff_offset = opts.phase_offset * opts.amplitude * unit_scale;
        let projected: Vec<Point> = frame
            .atoms
            .iter()
            .map(|atom| {
                let pos = displaced_position(
                    atom.position,
                    atom.source_index,
                    opts.active_mode,
                    eff_offset,
                );
                view.project(pos, w, h, opts.top_inset, opts.bottom_inset)
            })
            .collect();

        if opts.mode == DisplayMode::BallAndStick {
            bonds_truncated = frame.bonds_truncated;
            let bond_r = (view.scale * BOND_RADIUS_ANGSTROM).clamp(1.2 * rs, 28.0 * rs);
            let mut half_bonds: Vec<(f32, Point, Point, [u8; 3], bool)> =
                Vec::with_capacity(frame.bonds.len() * 2);
            let inv_cell = if frame.bonds.iter().any(|bond| bond.shift != [0; 3]) {
                frame.cell.as_ref().and_then(invert_cell_f64)
            } else {
                None
            };
            let mut remaining_segments = MAX_TOTAL_PERIODIC_BOND_SEGMENTS;
            for bond in &frame.bonds {
                if remaining_segments == 0 && bond.shift != [0; 3] {
                    bonds_truncated = true;
                    continue;
                }
                let a = &frame.atoms[bond.a];
                let b = &frame.atoms[bond.b];
                let dim_a = opts.dim_fixed && a.fixed;
                let dim_b = opts.dim_fixed && b.fixed;
                let col_a = if dim_a {
                    dim_color(a.rgb, opts.theme)
                } else {
                    a.rgb
                };
                let col_b = if dim_b {
                    dim_color(b.rgb, opts.theme)
                } else {
                    b.rgb
                };
                if bond.shift == [0; 3] {
                    let pa = projected[bond.a];
                    let pb = projected[bond.b];
                    let mid: Point = std::array::from_fn(|j| 0.5 * (pa[j] + pb[j]));
                    half_bonds.push((0.5 * (pa[2] + mid[2]), pa, mid, col_a, dim_a));
                    half_bonds.push((0.5 * (mid[2] + pb[2]), mid, pb, col_b, dim_b));
                } else if let (Some(cell), Some(inv_cell)) = (&frame.cell, &inv_cell) {
                    let pos_a = displaced_position(a.position, a.source_index, opts.active_mode, eff_offset);
                    let pos_b = displaced_position(b.position, b.source_index, opts.active_mode, eff_offset);
                    let (segments, seg_truncated) = split_periodic_bond_segments(
                        pos_a,
                        pos_b,
                        bond.shift,
                        cell,
                        inv_cell,
                        remaining_segments.min(MAX_PERIODIC_BOND_SEGMENTS),
                    );
                    remaining_segments -= segments.len();
                    bonds_truncated |= seg_truncated;
                    for (w0, w1, is_first_half) in segments {
                        let p0 = view.project(w0, w, h, opts.top_inset, opts.bottom_inset);
                        let p1 = view.project(w1, w, h, opts.top_inset, opts.bottom_inset);
                        let (col, matte) = if is_first_half { (col_a, dim_a) } else { (col_b, dim_b) };
                        half_bonds.push((0.5 * (p0[2] + p1[2]), p0, p1, col, matte));
                    }
                }
            }
            half_bonds.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, p0, p1, rgb, matte) in half_bonds {
                self.tapered_cylinder(p0, p1, bond_r, bond_r, rgb, opts.theme, matte);
            }
        }

        let mut atom_order: Vec<usize> = (0..frame.atoms.len()).collect();
        atom_order.sort_by(|&i, &j| projected[i][2].total_cmp(&projected[j][2]));
        for idx in atom_order {
            let atom = &frame.atoms[idx];
            let r = view.scale * display_radius(atom.covalent_radius, opts.mode);
            let show_fixed = opts.dim_fixed && atom.fixed;
            let rgb = if show_fixed {
                dim_color(atom.rgb, opts.theme)
            } else {
                atom.rgb
            };
            self.sphere_styled(projected[idx], r, rgb, opts.theme, show_fixed, show_fixed);
        }

        // Collinear initial magnetic moment arrows (from CP2K &KIND MAGNETIZATION)
        if opts.show_spins {
            let max_m = frame
                .atoms
                .iter()
                .filter_map(|a| a.magnetization.map(f32::abs))
                .fold(0.0_f32, f32::max);
            if max_m > 1e-4 {
                for atom in &frame.atoms {
                    let Some(m) = atom.magnetization else {
                        continue;
                    };
                    if m.abs() < 1e-4 {
                        continue;
                    }
                    let half_len = (0.72 * (m.abs() / max_m).sqrt()).clamp(0.32, 0.85);
                    let dir = if m >= 0.0 { 1.0_f32 } else { -1.0_f32 };
                    let p_start = view.project(
                        [atom.position[0], atom.position[1], atom.position[2] - dir * half_len],
                        w,
                        h,
                        opts.top_inset,
                        opts.bottom_inset,
                    );
                    let p_tip = view.project(
                        [atom.position[0], atom.position[1], atom.position[2] + dir * half_len],
                        w,
                        h,
                        opts.top_inset,
                        opts.bottom_inset,
                    );
                    self.scene_arrow(p_start, p_tip, opts.theme.spin_rgb(m >= 0.0), opts.theme);
                }
            }
        }

        // Vibrational displacement vector arrows
        if opts.show_arrows
            && let Some(mode) = opts.active_mode
        {
            let arrow_col = opts.theme.arrow_rgb(mode.frequency_cm_1 < 0.0);
            let arrow_scale = 2.4 * opts.amplitude * mode.visual_unit_scale();
            let max_d = mode.max_displacement();
            let disp_thresh = (max_d * 0.02).max(1e-4);
            for (idx, atom) in frame.atoms.iter().enumerate() {
                let Some(&disp) = mode.displacements.get(atom.source_index.saturating_sub(1))
                else {
                    continue;
                };
                let mag = (disp[0] * disp[0] + disp[1] * disp[1] + disp[2] * disp[2]).sqrt();
                if mag < disp_thresh {
                    continue;
                }
                let start = projected[idx];
                let tip_world: Point =
                    std::array::from_fn(|j| atom.position[j] + arrow_scale * disp[j]);
                let tip = view.project(tip_world, w, h, opts.top_inset, opts.bottom_inset);
                self.scene_arrow(start, tip, arrow_col, opts.theme);
            }
        }

        // Volumetric CUBE isosurface mesh (drawn over opaque Z-buffer)
        if let Some(mesh) = opts.iso_mesh
            && !mesh.triangles.is_empty()
        {
            self.draw_isosurface(mesh, view, opts);
        }

        // Selection outer rings, thin measurement lines, angle arc, and unobstructed single label
        let sel_col = opts.theme.selection_color();
        for pair in opts.selected.windows(2) {
            if let (Some(&pa), Some(&pb)) = (projected.get(pair[0]), projected.get(pair[1])) {
                let a_front = [pa[0], pa[1], 5.0e4];
                let b_front = [pb[0], pb[1], 5.0e4];
                self.line_dashed(a_front, b_front, sel_col, false);
            }
        }
        for &idx in opts.selected {
            if let (Some(atom), Some(&p)) = (frame.atoms.get(idx), projected.get(idx)) {
                let r = view.scale * display_radius(atom.covalent_radius, opts.mode);
                self.ring_overlay(p, r, sel_col);
            }
        }

        if (2..=4).contains(&opts.selected.len()) {
            let other_circles: Vec<(f32, f32, f32)> = frame
                .atoms
                .iter()
                .enumerate()
                .filter(|(idx, _)| !opts.selected.contains(idx))
                .map(|(idx, atom)| {
                    let p = projected[idx];
                    let r = view.scale * display_radius(atom.covalent_radius, opts.mode);
                    (p[0], p[1], r)
                })
                .collect();

            match opts.selected {
                [i, j] => {
                    if let (Some(a), Some(b), Some(&pa), Some(&pb)) = (
                        frame.atoms.get(*i),
                        frame.atoms.get(*j),
                        projected.get(*i),
                        projected.get(*j),
                    ) {
                        let d = crate::scene::distance(a.position, b.position);
                        let text = format!("{d:.3} \u{00C5}");
                        let ra = view.scale * display_radius(a.covalent_radius, opts.mode);
                        let rb = view.scale * display_radius(b.covalent_radius, opts.mode);
                        let placement = place_distance_label_scaled(
                            pa,
                            pb,
                            ra,
                            rb,
                            &text,
                            &other_circles,
                            w,
                            h,
                            opts.top_inset,
                            opts.bottom_inset,
                            rs,
                        );
                        if let Some((l0, l1)) = placement.leader {
                            self.line_dashed(
                                [l0[0], l0[1], 5.0e4],
                                [l1[0], l1[1], 5.0e4],
                                sel_col,
                                false,
                            );
                        }
                        self.draw_badge_rect(placement.rect, &text, opts.theme, sel_col);
                    }
                }
                [i, j, k] => {
                    if let (Some(a), Some(b), Some(c), Some(&pa), Some(&pb), Some(&pc)) = (
                        frame.atoms.get(*i),
                        frame.atoms.get(*j),
                        frame.atoms.get(*k),
                        projected.get(*i),
                        projected.get(*j),
                        projected.get(*k),
                    ) && let Some(ang) =
                        crate::scene::angle_deg(a.position, b.position, c.position)
                    {
                        let pos_a = displaced_position(
                            a.position,
                            a.source_index,
                            opts.active_mode,
                            eff_offset,
                        );
                        let pos_b = displaced_position(
                            b.position,
                            b.source_index,
                            opts.active_mode,
                            eff_offset,
                        );
                        let pos_c = displaced_position(
                            c.position,
                            c.source_index,
                            opts.active_mode,
                            eff_offset,
                        );
                        let rb_world = display_radius(b.covalent_radius, opts.mode);
                        let ra = view.scale * display_radius(a.covalent_radius, opts.mode);
                        let rb = view.scale * rb_world;
                        let rc = view.scale * display_radius(c.covalent_radius, opts.mode);
                        let arc_mid_screen = angle_arc_world_points(pos_a, pos_b, pos_c, rb_world)
                            .map(|(arc_pts, mid_world)| {
                                let proj_pts: Vec<Point> = arc_pts
                                    .into_iter()
                                    .map(|pt| {
                                        view.project(pt, w, h, opts.top_inset, opts.bottom_inset)
                                    })
                                    .collect();
                                self.draw_polyline_overlay(&proj_pts, sel_col, true);
                                view.project(mid_world, w, h, opts.top_inset, opts.bottom_inset)
                            });
                        let text = format!("{ang:.2}\u{00B0}");
                        let placement = place_angle_label_scaled(
                            pa,
                            pb,
                            pc,
                            ra,
                            rb,
                            rc,
                            arc_mid_screen,
                            &text,
                            &other_circles,
                            w,
                            h,
                            opts.top_inset,
                            opts.bottom_inset,
                            rs,
                        );
                        if let Some((l0, l1)) = placement.leader {
                            self.line_dashed(
                                [l0[0], l0[1], 5.0e4],
                                [l1[0], l1[1], 5.0e4],
                                sel_col,
                                false,
                            );
                        }
                        self.draw_badge_rect(placement.rect, &text, opts.theme, sel_col);
                    }
                }
                [i, j, k, l] => {
                    if let (
                        Some(a),
                        Some(b),
                        Some(c),
                        Some(d),
                        Some(&pa),
                        Some(&pb),
                        Some(&pc),
                        Some(&pd),
                    ) = (
                        frame.atoms.get(*i),
                        frame.atoms.get(*j),
                        frame.atoms.get(*k),
                        frame.atoms.get(*l),
                        projected.get(*i),
                        projected.get(*j),
                        projected.get(*k),
                        projected.get(*l),
                    ) {
                        let pos_a = displaced_position(
                            a.position,
                            a.source_index,
                            opts.active_mode,
                            eff_offset,
                        );
                        let pos_b = displaced_position(
                            b.position,
                            b.source_index,
                            opts.active_mode,
                            eff_offset,
                        );
                        let pos_c = displaced_position(
                            c.position,
                            c.source_index,
                            opts.active_mode,
                            eff_offset,
                        );
                        let pos_d = displaced_position(
                            d.position,
                            d.source_index,
                            opts.active_mode,
                            eff_offset,
                        );
                        if let (
                            Some(phi),
                            Some((center_w, arm0_w, arm1_w, arc_pts, mid_w)),
                        ) = (
                            crate::scene::dihedral_deg(pos_a, pos_b, pos_c, pos_d),
                            dihedral_arc_world_geometry(pos_a, pos_b, pos_c, pos_d),
                        ) {
                            let center_s =
                                view.project(center_w, w, h, opts.top_inset, opts.bottom_inset);
                            let arm0_s =
                                view.project(arm0_w, w, h, opts.top_inset, opts.bottom_inset);
                            let arm1_s =
                                view.project(arm1_w, w, h, opts.top_inset, opts.bottom_inset);
                            let mid_s =
                                view.project(mid_w, w, h, opts.top_inset, opts.bottom_inset);
                            let proj_pts: Vec<Point> = arc_pts
                                .into_iter()
                                .map(|pt| view.project(pt, w, h, opts.top_inset, opts.bottom_inset))
                                .collect();
                            // Reference arms from the B-C midpoint to the A-B-C and B-C-D half-planes
                            self.line_dashed(
                                [center_s[0], center_s[1], 5.0e4],
                                [arm0_s[0], arm0_s[1], 5.0e4],
                                sel_col,
                                true,
                            );
                            self.line_dashed(
                                [center_s[0], center_s[1], 5.0e4],
                                [arm1_s[0], arm1_s[1], 5.0e4],
                                sel_col,
                                true,
                            );
                            // Crisp thick 3D dihedral arc and endpoint indicator
                            self.draw_polyline_overlay(&proj_pts, sel_col, true);
                            self.draw_arc_endpoint_dot(arm1_s[0], arm1_s[1], 2.8 * rs, sel_col);

                            let radii = [
                                view.scale * display_radius(a.covalent_radius, opts.mode),
                                view.scale * display_radius(b.covalent_radius, opts.mode),
                                view.scale * display_radius(c.covalent_radius, opts.mode),
                                view.scale * display_radius(d.covalent_radius, opts.mode),
                            ];
                            let text = format!("{phi:.2}\u{00B0}");
                            let placement = place_dihedral_label_scaled(
                                [pa, pb, pc, pd],
                                radii,
                                center_s,
                                mid_s,
                                &text,
                                &other_circles,
                                w,
                                h,
                                opts.top_inset,
                                opts.bottom_inset,
                                rs,
                            );
                            if let Some((l0, l1)) = placement.leader {
                                self.line_dashed(
                                    [l0[0], l0[1], 5.0e4],
                                    [l1[0], l1[1], 5.0e4],
                                    sel_col,
                                    false,
                                );
                            }
                            self.draw_badge_rect(placement.rect, &text, opts.theme, sel_col);
                        }
                    }
                }
                _ => {}
            }
        }

        if opts.show_axes {
            self.draw_orientation_axes(view, opts.theme, opts.bottom_inset);
        }
        DrawStats { bonds_truncated }
    }
}

// Custom bounds can span the entire finite f32 domain or be much closer than
// the legacy auto-range floor. Wider arithmetic handles both and maps 0 to
// exactly 0.5 for symmetric bounds.
fn custom_color_position(mesh: &IsoMesh, value: f64) -> f32 {
    let min = f64::from(mesh.color_min);
    ((value - min) / (f64::from(mesh.color_max) - min)) as f32
}

#[cfg(test)]
#[test]
fn symmetric_color_position_maps_zero_to_exact_midpoint() {
    for bound in [f32::from_bits(1), 1e-6, f32::MAX] {
        let mesh = IsoMesh { color_min: -bound, color_max: bound, ..IsoMesh::default() };
        assert_eq!(custom_color_position(&mesh, 0.0), 0.5);
        assert_eq!(custom_color_position(&mesh, f64::from(-bound)), 0.0);
        assert_eq!(custom_color_position(&mesh, f64::from(bound)), 1.0);
    }
}

fn draw_colorbar_label(
    canvas: &mut Canvas,
    x: i32,
    y: i32,
    text: &str,
    color: u32,
    scale: i32,
    max_width: i32,
) {
    let width = text_width(text, scale);
    let fit = max_width.min(width);
    for (i, ch) in text.chars().enumerate() {
        for (row, &bits) in colorbar_glyph(ch).iter().enumerate() {
            for col in 0..5 {
                if bits & (1 << (4 - col)) != 0 {
                    let left = (i as i32 * 6 + col) * scale;
                    let x0 = left * fit / width;
                    let x1 = (left + scale) * fit / width;
                    canvas.fill_rect(x + x0, y + row as i32 * scale, x1 - x0, scale, color);
                }
            }
        }
    }
}

// Supplement the UI font for printable ASCII in user-supplied labels.
fn colorbar_glyph(ch: char) -> [u8; 7] {
    match ch {
        '!' => [4, 4, 4, 4, 4, 0, 4],
        '"' => [10, 10, 10, 0, 0, 0, 0],
        '$' => [4, 15, 20, 14, 5, 30, 4],
        '&' => [12, 18, 20, 8, 21, 18, 13],
        '\'' => [4, 4, 8, 0, 0, 0, 0],
        ';' => [0, 12, 12, 0, 12, 4, 8],
        '?' => [14, 17, 1, 2, 4, 0, 4],
        '@' => [14, 17, 23, 21, 23, 16, 14],
        '\\' => [16, 8, 8, 4, 2, 2, 1],
        '_' => [0, 0, 0, 0, 0, 0, 31],
        '`' => [8, 4, 2, 0, 0, 0, 0],
        '{' => [2, 4, 4, 8, 4, 4, 2],
        '}' => [8, 4, 4, 2, 4, 4, 8],
        '~' => [0, 0, 9, 22, 0, 0, 0],
        _ => glyph_5x7(ch),
    }
}

pub fn text_width(text: &str, scale: i32) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let count = text.chars().count() as i32;
    (count * 6 - 1) * scale
}

pub fn draw_text(canvas: &mut Canvas, x: i32, y: i32, text: &str, color: u32, scale: i32) {
    let mut cursor = x;
    for ch in text.chars() {
        let glyph = glyph_5x7(ch);
        for (row, &bits) in glyph.iter().enumerate() {
            for col in 0..5 {
                if (bits >> (4 - col)) & 1 != 0 {
                    canvas.fill_rect(
                        cursor + col * scale,
                        y + row as i32 * scale,
                        scale,
                        scale,
                        color,
                    );
                }
            }
        }
        cursor += 6 * scale;
    }
}

#[cfg(test)]
pub fn has_glyph(ch: char) -> bool {
    ch == ' ' || glyph_5x7(ch).iter().any(|&row| row != 0)
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '-' | '\u{2013}' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '=' => [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '*' => [0x00, 0x04, 0x15, 0x0E, 0x15, 0x04, 0x00],
        '#' => [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '[' => [0x0E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0E],
        ']' => [0x0E, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0E],
        '<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '>' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        '^' => [0x04, 0x0A, 0x11, 0x00, 0x00, 0x00, 0x00],
        '\u{00B0}' => [0x0E, 0x0A, 0x0E, 0x00, 0x00, 0x00, 0x00], // °
        '\u{00C5}' => [0x0E, 0x0A, 0x04, 0x0A, 0x11, 0x1F, 0x11], // Å
        '\u{00D7}' => [0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x00], // ×
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0E],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        'a' => [0x00, 0x00, 0x0E, 0x01, 0x0F, 0x11, 0x0F],
        'b' => [0x10, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x1E],
        'c' => [0x00, 0x00, 0x0E, 0x10, 0x10, 0x10, 0x0E],
        'd' => [0x01, 0x01, 0x0F, 0x11, 0x11, 0x11, 0x0F],
        'e' => [0x00, 0x00, 0x0E, 0x11, 0x1F, 0x10, 0x0E],
        'f' => [0x06, 0x08, 0x1E, 0x08, 0x08, 0x08, 0x08],
        'g' => [0x00, 0x00, 0x0F, 0x11, 0x0F, 0x01, 0x0E],
        'h' => [0x10, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x11],
        'i' => [0x04, 0x00, 0x0C, 0x04, 0x04, 0x04, 0x0E],
        'j' => [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0C],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'l' => [0x0C, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'm' => [0x00, 0x00, 0x1A, 0x15, 0x15, 0x11, 0x11],
        'n' => [0x00, 0x00, 0x1E, 0x11, 0x11, 0x11, 0x11],
        'o' => [0x00, 0x00, 0x0E, 0x11, 0x11, 0x11, 0x0E],
        'p' => [0x00, 0x00, 0x1E, 0x11, 0x1E, 0x10, 0x10],
        'q' => [0x00, 0x00, 0x0F, 0x11, 0x0F, 0x01, 0x01],
        'r' => [0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10],
        's' => [0x00, 0x00, 0x0F, 0x10, 0x0E, 0x01, 0x1E],
        't' => [0x08, 0x08, 0x1E, 0x08, 0x08, 0x09, 0x06],
        'u' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0D],
        'v' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'w' => [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0A],
        'x' => [0x00, 0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11],
        'y' => [0x00, 0x00, 0x11, 0x11, 0x0F, 0x01, 0x0E],
        'z' => [0x00, 0x00, 0x1F, 0x02, 0x04, 0x08, 0x1F],
        _ => [0x00; 7],
    }
}
