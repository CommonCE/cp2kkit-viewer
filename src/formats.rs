use crate::elements;
use crate::scene::{Atom, BOHR_TO_ANGSTROM_F64, Frame, Point, Scene};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

const CIF_SITE_MERGE_TOL_ANGSTROM: f64 = 0.02;

pub fn load_poscar_file(path: &Path) -> Result<Scene, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read POSCAR file {}: {e}", path.display()))?;
    let title = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("POSCAR");
    parse_poscar_str(title, &text)
}

pub fn load_gjf_file(path: &Path) -> Result<Scene, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read GJF file {}: {e}", path.display()))?;
    let title = path.file_name().and_then(|s| s.to_str()).unwrap_or("gjf");
    parse_gjf_str(title, &text)
}

pub fn load_cif_file(path: &Path) -> Result<Scene, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read CIF file {}: {e}", path.display()))?;
    let title = path.file_name().and_then(|s| s.to_str()).unwrap_or("cif");
    parse_cif_str(title, &text)
}

pub fn load_pdb_file(path: &Path) -> Result<Scene, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read PDB file {}: {e}", path.display()))?;
    let title = path.file_name().and_then(|s| s.to_str()).unwrap_or("pdb");
    parse_pdb_str(title, &text)
}

fn parse_f64_token(tok: &str, ctx: &str) -> Result<f64, String> {
    let normalized = if tok.contains(['D', 'd']) {
        tok.replace(['D', 'd'], "E")
    } else {
        tok.to_string()
    };
    let v: f64 = normalized
        .parse()
        .map_err(|_| format!("invalid numeric value {tok:?} in {ctx}"))?;
    if !v.is_finite() {
        return Err(format!("non-finite numeric value {tok:?} in {ctx}"));
    }
    Ok(v)
}

fn check_cell_f64(cell: &[[f64; 3]; 3], ctx: &str) -> Result<f64, String> {
    let [a, b, c] = *cell;
    let det = a[0] * (b[1] * c[2] - b[2] * c[1])
        - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0]);
    if !det.is_finite() || det.abs() < 1e-12 {
        return Err(format!("singular or invalid cell in {ctx}"));
    }
    Ok(det)
}

fn cell_from_parameters(lengths: [f64; 3], angles: [f64; 3], ctx: &str) -> Result<[[f64; 3]; 3], String> {
    if lengths.iter().any(|&v| !v.is_finite() || v <= 0.0)
        || angles
            .iter()
            .any(|&v| !v.is_finite() || v <= 0.0 || v >= 180.0)
    {
        return Err(format!("invalid cell lengths/angles in {ctx}"));
    }
    let [a, b, c] = lengths;
    let [alpha, beta, gamma] = angles.map(f64::to_radians);
    let sin_g = gamma.sin();
    if sin_g.abs() < 1e-12 {
        return Err(format!("invalid cell gamma angle in {ctx}"));
    }
    let cx = c * beta.cos();
    let cy = c * (alpha.cos() - beta.cos() * gamma.cos()) / sin_g;
    let cz2 = c * c - cx * cx - cy * cy;
    if cz2 <= 0.0 {
        return Err(format!("invalid cell lengths/angles in {ctx}"));
    }
    let cell = [
        [a, 0.0, 0.0],
        [b * gamma.cos(), b * sin_g, 0.0],
        [cx, cy, cz2.sqrt()],
    ];
    check_cell_f64(&cell, ctx)?;
    Ok(cell)
}

fn frac_to_cart(frac: [f64; 3], cell: &[[f64; 3]; 3]) -> [f64; 3] {
    std::array::from_fn(|k| frac[0] * cell[0][k] + frac[1] * cell[1][k] + frac[2] * cell[2][k])
}

fn cell_f64_to_f32(cell: &[[f64; 3]; 3]) -> [Point; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| cell[i][j] as f32))
}

fn make_atom(
    source_index: usize,
    symbol: &str,
    position: Point,
    fixed: bool,
    fixed_components: Option<String>,
) -> Result<Atom, String> {
    let style = elements::lookup(symbol)
        .ok_or_else(|| format!("unsupported element symbol {symbol:?}"))?;
    Ok(Atom {
        source_index,
        shift: [0, 0, 0],
        symbol: style.symbol.to_string(),
        position,
        rgb: style.rgb,
        covalent_radius: style.covalent_radius,
        fixed,
        fixed_components,
        magnetization: None,
    })
}

// ============================================================================
// VASP5 POSCAR / CONTCAR
// ============================================================================

pub fn parse_poscar_str(title: &str, text: &str) -> Result<Scene, String> {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() < 8 {
        return Err("truncated POSCAR file".to_string());
    }
    let scale_toks: Vec<&str> = lines[1].split_whitespace().collect();
    if scale_toks.len() != 1 && scale_toks.len() != 3 {
        return Err("POSCAR requires one nonzero scale or three positive scales".to_string());
    }
    let mut scale_raw = Vec::with_capacity(scale_toks.len());
    for tok in &scale_toks {
        scale_raw.push(parse_f64_token(tok, "POSCAR scale")?);
    }
    if scale_raw.iter().any(|&v| v == 0.0)
        || (scale_raw.len() == 3 && scale_raw.iter().any(|&v| v < 0.0))
    {
        return Err("POSCAR requires one nonzero scale or three positive scales".to_string());
    }

    let mut raw_cell = [[0.0_f64; 3]; 3];
    for row_idx in 0..3 {
        let toks: Vec<&str> = lines[2 + row_idx].split_whitespace().collect();
        if toks.len() != 3 {
            return Err(format!(
                "POSCAR cell vector {} requires 3 values",
                row_idx + 1
            ));
        }
        for k in 0..3 {
            raw_cell[row_idx][k] = parse_f64_token(toks[k], "POSCAR cell")?;
        }
    }
    let raw_det = check_cell_f64(&raw_cell, "POSCAR")?;

    let scale: [f64; 3] = if scale_raw.len() == 1 {
        let v = scale_raw[0];
        let s = if v < 0.0 {
            (v.abs() / raw_det.abs()).cbrt()
        } else {
            v
        };
        [s, s, s]
    } else {
        [scale_raw[0], scale_raw[1], scale_raw[2]]
    };

    let mut cell = [[0.0_f64; 3]; 3];
    for i in 0..3 {
        for k in 0..3 {
            cell[i][k] = raw_cell[i][k] * scale[k];
        }
    }
    check_cell_f64(&cell, "POSCAR scaled cell")?;

    let species: Vec<&str> = lines[5].split_whitespace().collect();
    if species.is_empty() || species.iter().any(|s| elements::lookup(s).is_none()) {
        return Err("POSCAR requires an explicit VASP5 element line; VASP4 is unsupported".to_string());
    }
    let count_toks: Vec<&str> = lines[6].split_whitespace().collect();
    if count_toks.len() != species.len() {
        return Err("POSCAR atom count list does not match species list".to_string());
    }
    let mut counts = Vec::with_capacity(count_toks.len());
    for tok in count_toks {
        let n: usize = tok
            .parse()
            .map_err(|_| format!("invalid POSCAR atom count {tok:?}"))?;
        counts.push(n);
    }
    let total_atoms: usize = counts.iter().sum();
    if total_atoms == 0 {
        return Err("POSCAR has 0 atoms".to_string());
    }

    let mut idx = 7usize;
    let selective = lines
        .get(idx)
        .is_some_and(|l| l.trim_start().to_ascii_lowercase().starts_with('s'));
    if selective {
        idx += 1;
    }
    let mode_line = lines
        .get(idx)
        .ok_or_else(|| "missing POSCAR coordinate mode line".to_string())?
        .trim_start()
        .to_ascii_lowercase();
    let is_direct = if mode_line.starts_with('d') {
        true
    } else if mode_line.starts_with('c') || mode_line.starts_with('k') {
        false
    } else {
        return Err("POSCAR coordinate mode must be Direct or Cartesian".to_string());
    };
    idx += 1;

    if lines.len() < idx + total_atoms {
        return Err("truncated POSCAR coordinates".to_string());
    }

    let mut species_expanded = Vec::with_capacity(total_atoms);
    for (sym, &n) in species.iter().zip(&counts) {
        for _ in 0..n {
            species_expanded.push(*sym);
        }
    }

    let mut atoms = Vec::with_capacity(total_atoms);
    for (atom_i, sym) in species_expanded.iter().enumerate() {
        let row = lines[idx + atom_i];
        let fields: Vec<&str> = row.split_whitespace().collect();
        let expected_min = if selective { 6 } else { 3 };
        if fields.len() < expected_min {
            return Err(format!("malformed POSCAR atom record #{}: {row:?}", atom_i + 1));
        }
        let coords = [
            parse_f64_token(fields[0], "POSCAR coordinate")?,
            parse_f64_token(fields[1], "POSCAR coordinate")?,
            parse_f64_token(fields[2], "POSCAR coordinate")?,
        ];
        let pos: Point = if is_direct {
            frac_to_cart(coords, &cell).map(|v| v as f32)
        } else {
            std::array::from_fn(|k| (coords[k] * scale[k]) as f32)
        };

        let (fixed, fixed_components) = if selective {
            let mut mask = String::new();
            for (axis_i, axis_ch) in ['X', 'Y', 'Z'].into_iter().enumerate() {
                match fields[3 + axis_i].to_ascii_uppercase().as_str() {
                    "T" => {}
                    "F" => mask.push(axis_ch),
                    other => {
                        return Err(format!(
                            "invalid POSCAR selective dynamics flag {other:?} at atom #{}",
                            atom_i + 1
                        ));
                    }
                }
            }
            if mask.is_empty() {
                (false, None)
            } else {
                (true, Some(mask))
            }
        } else {
            (false, None)
        };

        atoms.push(make_atom(atom_i + 1, sym, pos, fixed, fixed_components)?);
    }

    Ok(Scene {
        title: title.to_string(),
        frames: vec![Frame {
            atoms,
            cell: Some(cell_f64_to_f32(&cell)),
            pbc: Some([true, true, true]),
        }],
        modes: Vec::new(),
        cube: None,
        color_cube: None,
        source_paths: Vec::new(),
    })
}

// ============================================================================
// Gaussian GJF / COM
// ============================================================================

pub fn parse_gjf_str(title: &str, text: &str) -> Result<Scene, String> {
    let lines: Vec<&str> = text.lines().collect();
    if lines
        .iter()
        .any(|l| l.trim().eq_ignore_ascii_case("--link1--"))
    {
        return Err("multiple Gaussian --Link1-- jobs are unsupported".to_string());
    }

    let Some(route_start) = lines.iter().position(|l| l.trim_start().starts_with('#')) else {
        return Err("GJF has no route section starting with '#'".to_string());
    };
    let mut i = route_start;
    let mut route_parts = Vec::new();
    while i < lines.len() && !lines[i].trim().is_empty() {
        route_parts.push(lines[i].trim());
        i += 1;
    }
    let route_lower = route_parts.join(" ").to_ascii_lowercase();
    if has_gjf_keyword_option(&route_lower, "geom", &["check", "allcheck", "connectivity"]) {
        return Err("GJF requires explicit Cartesian geometry without check/connectivity".to_string());
    }
    let unit_factor = parse_gjf_unit_factor(&route_lower)?;

    // Skip blank line(s) after route -> title -> blank line(s)
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }
    while i < lines.len() && !lines[i].trim().is_empty() {
        i += 1;
    }
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }

    let chg_line = lines
        .get(i)
        .ok_or_else(|| "GJF missing charge/multiplicity line".to_string())?;
    let chg_toks: Vec<&str> = chg_line.split_whitespace().collect();
    if chg_toks.len() != 2 {
        return Err(format!(
            "GJF requires one charge/multiplicity pair after title, got {chg_line:?}"
        ));
    }
    let _charge: i32 = chg_toks[0]
        .parse()
        .map_err(|_| format!("invalid GJF charge {:?}", chg_toks[0]))?;
    let mult: i32 = chg_toks[1]
        .parse()
        .map_err(|_| format!("invalid GJF multiplicity {:?}", chg_toks[1]))?;
    if mult < 1 {
        return Err("invalid GJF multiplicity (must be >= 1)".to_string());
    }
    i += 1;

    let mut atoms = Vec::new();
    let mut tv_vectors: Vec<[f64; 3]> = Vec::new();
    while i < lines.len() && !lines[i].trim().is_empty() {
        let cleaned = lines[i].replace(',', " ");
        let toks: Vec<&str> = cleaned.split_whitespace().collect();
        let (sym_tok, freeze_flag, coord_start) = if toks.len() == 4 {
            (toks[0], None, 1usize)
        } else if toks.len() == 5 {
            // Optional Gaussian freeze column: e.g. `C  -1  0.0 0.0 0.0` or `C  0  0.0 0.0 0.0`
            let flag: i32 = toks[1].parse().map_err(|_| {
                format!(
                    "only Cartesian GJF records (4 columns or 5 with freeze flag) are supported: {:?}",
                    lines[i]
                )
            })?;
            (toks[0], Some(flag), 2usize)
        } else {
            return Err(format!(
                "only Cartesian GJF records are supported: {:?}",
                lines[i]
            ));
        };

        let coords = [
            parse_f64_token(toks[coord_start], "GJF coordinate")? * unit_factor,
            parse_f64_token(toks[coord_start + 1], "GJF coordinate")? * unit_factor,
            parse_f64_token(toks[coord_start + 2], "GJF coordinate")? * unit_factor,
        ];

        // Strip optional parenthesized fragment/PDB info if present after element, else exact match
        let base_label = sym_tok.split('(').next().unwrap_or(sym_tok);
        if base_label.eq_ignore_ascii_case("tv") {
            tv_vectors.push(coords);
        } else {
            let symbol = if let Ok(z) = base_label.parse::<usize>() {
                elements::lookup_by_atomic_number(z)
                    .ok_or_else(|| format!("invalid GJF atomic number {base_label:?}"))?
                    .symbol
                    .to_string()
            } else {
                elements::lookup(base_label)
                    .ok_or_else(|| format!("unsupported GJF atom label {sym_tok:?}"))?
                    .symbol
                    .to_string()
            };
            let is_fixed = freeze_flag.is_some_and(|f| f < 0);
            atoms.push(make_atom(
                atoms.len() + 1,
                &symbol,
                [coords[0] as f32, coords[1] as f32, coords[2] as f32],
                is_fixed,
                is_fixed.then(|| "XYZ".to_string()),
            )?);
        }
        i += 1;
    }

    if atoms.is_empty() {
        return Err("GJF contains no atoms".to_string());
    }
    let (cell, pbc) = match tv_vectors.len() {
        0 => (None, Some([false, false, false])),
        3 => {
            let c = [tv_vectors[0], tv_vectors[1], tv_vectors[2]];
            check_cell_f64(&c, "GJF TV vectors")?;
            (Some(cell_f64_to_f32(&c)), Some([true, true, true]))
        }
        n => {
            return Err(format!(
                "GJF requires either 0 or 3 TV translation vectors, got {n}"
            ));
        }
    };

    Ok(Scene {
        title: title.to_string(),
        frames: vec![Frame { atoms, cell, pbc }],
        modes: Vec::new(),
        cube: None,
        color_cube: None,
        source_paths: Vec::new(),
    })
}

// An unclosed parenthesized option carries its contents in Err so geometry
// checks can still detect forbidden options in it.
fn gjf_keyword_options<'a>(
    route_lower: &'a str,
    keyword: &'a str,
) -> impl Iterator<Item = Result<&'a str, &'a str>> {
    route_lower.match_indices(keyword).filter_map(move |(pos, _)| {
        if pos > 0 {
            let prev = route_lower.as_bytes()[pos - 1];
            if prev.is_ascii_alphanumeric() || matches!(prev, b'_' | b'-') {
                return None;
            }
        }
        let suffix = route_lower[pos + keyword.len()..].trim_start();
        let after_eq = suffix.strip_prefix('=').map(str::trim_start);
        if let Some(inner) = after_eq.unwrap_or(suffix).strip_prefix('(') {
            Some(inner.split_once(')').map(|(options, _)| options).ok_or(inner))
        } else {
            after_eq.map(|value| Ok(value.split_whitespace().next().unwrap_or("")))
        }
    })
}

fn gjf_option_tokens(options: &str) -> impl Iterator<Item = &str> {
    options.split(|c: char| c == ',' || c.is_whitespace()).filter(|tok| !tok.is_empty())
}

fn has_gjf_keyword_option(route_lower: &str, keyword: &str, bad_vals: &[&str]) -> bool {
    gjf_keyword_options(route_lower, keyword).any(|options| {
        gjf_option_tokens(options.unwrap_or_else(|inner| inner)).any(|tok| bad_vals.contains(&tok))
    })
}

fn parse_gjf_unit_factor(route_lower: &str) -> Result<f64, String> {
    let mut factor = None;
    for options in gjf_keyword_options(route_lower, "units") {
        let options = options.map_err(|_| "unclosed GJF Units option list".to_string())?;
        let mut count = 0usize;
        for tok in gjf_option_tokens(options) {
            count += 1;
            let unit = match tok {
                "au" | "bohr" => BOHR_TO_ANGSTROM_F64,
                "angstrom" | "ang" => 1.0,
                "deg" | "rad" => continue,
                other => return Err(format!("unsupported GJF coordinate unit {other:?}")),
            };
            if factor.is_some_and(|previous| previous != unit) {
                return Err("conflicting GJF coordinate units".to_string());
            }
            factor = Some(unit);
        }
        if count == 0 {
            return Err("empty GJF Units option list".to_string());
        }
    }
    Ok(factor.unwrap_or(1.0))
}

// ============================================================================
// CIF (Explicit symmetry expansion or declared P1)
// ============================================================================

pub fn parse_cif_str(title: &str, text: &str) -> Result<Scene, String> {
    let tokens = tokenize_cif(text)?;
    let mut tags: HashMap<String, String> = HashMap::new();
    let mut loops: Vec<Vec<HashMap<String, String>>> = Vec::new();
    let mut blocks = 0usize;

    let mut i = 0usize;
    while i < tokens.len() {
        let lower = tokens[i].to_ascii_lowercase();
        if lower.starts_with("data_") {
            blocks += 1;
            i += 1;
        } else if lower == "loop_" {
            i += 1;
            let mut names = Vec::new();
            let mut seen_names = HashSet::new();
            while i < tokens.len() && tokens[i].starts_with('_') {
                let name = tokens[i].to_ascii_lowercase();
                if !seen_names.insert(name.clone()) {
                    return Err(format!("duplicate CIF loop tag {name:?}"));
                }
                names.push(name);
                i += 1;
            }
            if names.is_empty() {
                return Err("malformed CIF loop (no column tags)".to_string());
            }
            let mut values = Vec::new();
            while i < tokens.len() && !is_cif_reserved(&tokens[i]) {
                values.push(tokens[i].clone());
                i += 1;
            }
            if values.len() % names.len() != 0 {
                return Err("malformed CIF loop (value count not a multiple of tag count)".to_string());
            }
            let mut rows = Vec::with_capacity(values.len() / names.len());
            for chunk in values.chunks_exact(names.len()) {
                let mut row = HashMap::with_capacity(names.len());
                for (k, v) in names.iter().zip(chunk.iter()) {
                    row.insert(k.clone(), v.clone());
                }
                rows.push(row);
            }
            loops.push(rows);
        } else if lower.starts_with('_') {
            if tags.contains_key(&lower) || i + 1 >= tokens.len() || is_cif_reserved(&tokens[i + 1])
            {
                return Err(format!("missing or duplicate CIF tag value for {lower:?}"));
            }
            tags.insert(lower, tokens[i + 1].clone());
            i += 2;
        } else {
            return Err(format!("unsupported CIF token {:?}", tokens[i]));
        }
    }

    if blocks != 1 {
        return Err(format!(
            "CIF requires exactly one data_ block (found {blocks})"
        ));
    }

    let get_cell_tag = |name: &str| -> Result<f64, String> {
        let raw = tags
            .get(name)
            .ok_or_else(|| format!("missing CIF cell parameter {name}"))?;
        parse_cif_number(raw)
    };
    let cell = cell_from_parameters(
        [
            get_cell_tag("_cell_length_a")?,
            get_cell_tag("_cell_length_b")?,
            get_cell_tag("_cell_length_c")?,
        ],
        [
            get_cell_tag("_cell_angle_alpha")?,
            get_cell_tag("_cell_angle_beta")?,
            get_cell_tag("_cell_angle_gamma")?,
        ],
        "CIF",
    )?;

    let atom_loops: Vec<&Vec<HashMap<String, String>>> = loops
        .iter()
        .filter(|lp| lp.first().is_some_and(|r| r.contains_key("_atom_site_fract_x")))
        .collect();
    if atom_loops.len() != 1 {
        return Err("CIF requires exactly one fractional atom-site loop".to_string());
    }

    let sym_keys = ["_space_group_symop_operation_xyz", "_symmetry_equiv_pos_as_xyz"];
    let mut raw_ops: Vec<String> = Vec::new();
    for lp in &loops {
        for row in lp {
            for key in sym_keys {
                if let Some(op) = row.get(key) {
                    raw_ops.push(op.clone());
                }
            }
        }
    }
    for key in sym_keys {
        if let Some(op) = tags.get(key) {
            raw_ops.push(op.clone());
        }
    }
    if raw_ops.is_empty() {
        let sg_num = tags
            .get("_space_group_it_number")
            .or_else(|| tags.get("_symmetry_int_tables_number"))
            .map(|s| s.trim());
        let sg_name = tags
            .get("_space_group_name_h-m_alt")
            .or_else(|| tags.get("_symmetry_space_group_name_h-m"))
            .map(|s| s.replace(' ', "").to_ascii_uppercase())
            .unwrap_or_default();
        if sg_num != Some("1") && sg_name != "P1" {
            return Err(
                "CIF requires explicit symmetry operations (or declared P1); cannot infer full unit cell"
                    .to_string(),
            );
        }
        raw_ops.push("x,y,z".to_string());
    }

    let mut ops: Vec<[String; 3]> = Vec::with_capacity(raw_ops.len());
    for op in &raw_ops {
        let parts: Vec<&str> = op.split(',').collect();
        if parts.len() != 3 {
            return Err(format!("invalid CIF symmetry operation {op:?}"));
        }
        ops.push([
            parts[0].to_string(),
            parts[1].to_string(),
            parts[2].to_string(),
        ]);
    }

    let mut atoms: Vec<Atom> = Vec::new();
    let mut fractional: Vec<[f64; 3]> = Vec::new();
    for row in atom_loops[0] {
        if let Some(occ) = row.get("_atom_site_occupancy") {
            let v = parse_cif_number(occ)?;
            if (v - 1.0).abs() > 1e-8 {
                return Err(format!(
                    "CIF partial occupancy/disorder ({occ}) is unsupported"
                ));
            }
        }
        if let Some(dg) = row.get("_atom_site_disorder_group")
            && !matches!(dg.as_str(), "." | "?" | "0")
        {
            return Err(format!("CIF disorder group {dg:?} is unsupported"));
        }

        let label = row
            .get("_atom_site_type_symbol")
            .or_else(|| row.get("_atom_site_label"))
            .map(String::as_str)
            .unwrap_or("");
        let symbol = parse_cif_element_label(label)?;
        let fx = parse_cif_number(
            row.get("_atom_site_fract_x")
                .ok_or_else(|| "incomplete CIF fractional coordinates".to_string())?,
        )?;
        let fy = parse_cif_number(
            row.get("_atom_site_fract_y")
                .ok_or_else(|| "incomplete CIF fractional coordinates".to_string())?,
        )?;
        let fz = parse_cif_number(
            row.get("_atom_site_fract_z")
                .ok_or_else(|| "incomplete CIF fractional coordinates".to_string())?,
        )?;
        let pt = [fx, fy, fz];

        for op in &ops {
            let frac = [
                eval_cif_sym_expr(&op[0], pt)?,
                eval_cif_sym_expr(&op[1], pt)?,
                eval_cif_sym_expr(&op[2], pt)?,
            ];
            let dup = fractional.iter().position(|old| {
                let df = std::array::from_fn(|k| {
                    let d = frac[k] - old[k];
                    d - d.round()
                });
                let dist2: f64 = frac_to_cart(df, &cell).into_iter().map(|d| d * d).sum();
                dist2 < CIF_SITE_MERGE_TOL_ANGSTROM * CIF_SITE_MERGE_TOL_ANGSTROM
            });
            if let Some(dup_idx) = dup {
                if atoms[dup_idx].symbol != symbol {
                    return Err("CIF overlapping species/disorder is unsupported".to_string());
                }
                continue;
            }
            fractional.push(frac);
            atoms.push(make_atom(
                atoms.len() + 1,
                &symbol,
                frac_to_cart(frac, &cell).map(|v| v as f32),
                false,
                None,
            )?);
        }
    }

    if atoms.is_empty() {
        return Err("CIF contains no atoms".to_string());
    }

    Ok(Scene {
        title: title.to_string(),
        frames: vec![Frame {
            atoms,
            cell: Some(cell_f64_to_f32(&cell)),
            pbc: Some([true, true, true]),
        }],
        modes: Vec::new(),
        cube: None,
        color_cube: None,
        source_paths: Vec::new(),
    })
}

fn is_cif_reserved(tok: &str) -> bool {
    let lower = tok.to_ascii_lowercase();
    tok.starts_with('_')
        || lower == "loop_"
        || lower.starts_with("data_")
        || lower.starts_with("save_")
}

fn tokenize_cif(text: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut line_idx = 0usize;
    while line_idx < lines.len() {
        let line = lines[line_idx];
        if let Some(rest) = line.strip_prefix(';') {
            let mut field = String::from(rest);
            line_idx += 1;
            let mut closed = false;
            while line_idx < lines.len() {
                let l = lines[line_idx];
                if let Some(after) = l.strip_prefix(';') {
                    if !after.trim().is_empty() {
                        return Err("invalid CIF semicolon closing delimiter".to_string());
                    }
                    closed = true;
                    line_idx += 1;
                    break;
                }
                field.push('\n');
                field.push_str(l);
                line_idx += 1;
            }
            if !closed {
                return Err("unclosed CIF semicolon text field".to_string());
            }
            tokens.push(field);
            continue;
        }

        let bytes = line.as_bytes();
        let mut p = 0usize;
        while p < bytes.len() {
            while p < bytes.len() && bytes[p].is_ascii_whitespace() {
                p += 1;
            }
            if p >= bytes.len() || bytes[p] == b'#' {
                break;
            }
            if bytes[p] == b'\'' || bytes[p] == b'"' {
                let quote = bytes[p];
                p += 1;
                let start = p;
                let mut end = None;
                while p < bytes.len() {
                    if bytes[p] == quote
                        && (p + 1 == bytes.len() || bytes[p + 1].is_ascii_whitespace())
                    {
                        end = Some(p);
                        p += 1;
                        break;
                    }
                    p += 1;
                }
                let Some(e) = end else {
                    return Err(format!("unterminated CIF quote on line {}", line_idx + 1));
                };
                tokens.push(line[start..e].to_string());
            } else {
                let start = p;
                while p < bytes.len() && !bytes[p].is_ascii_whitespace() {
                    p += 1;
                }
                tokens.push(line[start..p].to_string());
            }
        }
        line_idx += 1;
    }
    Ok(tokens)
}

fn parse_cif_number(tok: &str) -> Result<f64, String> {
    // Strip standard crystallographic uncertainty suffix, e.g. 5.4307(2) -> 5.4307
    let cleaned = if let Some(lp) = tok.find('(')
        && let Some(rp) = tok[lp..].find(')')
    {
        let inner = &tok[lp + 1..lp + rp];
        if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit()) {
            format!("{}{}", &tok[..lp], &tok[lp + rp + 1..])
        } else {
            tok.to_string()
        }
    } else {
        tok.to_string()
    };
    parse_f64_token(&cleaned, "CIF numeric field")
}

fn parse_cif_element_label(label: &str) -> Result<String, String> {
    let mut chars = label.chars();
    let Some(first) = chars.next() else {
        return Err("empty CIF element label".to_string());
    };
    if !first.is_ascii_uppercase() {
        return Err(format!("unsupported CIF element label {label:?}"));
    }
    let mut sym = String::new();
    sym.push(first);
    let rest: String = chars.collect();
    let mut rest_iter = rest.chars().peekable();
    if let Some(&second) = rest_iter.peek()
        && second.is_ascii_lowercase()
    {
        sym.push(second);
        rest_iter.next();
    }
    let suffix: String = rest_iter.collect();
    // Allow optional oxidation state / numeric index suffix like 1, 2+, 3-, +, -
    let valid_suffix = suffix.is_empty()
        || suffix == "+"
        || suffix == "-"
        || {
            let trimmed = suffix.strip_suffix(['+', '-']).unwrap_or(&suffix);
            !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit())
        };
    if !valid_suffix || elements::lookup(&sym).is_none() {
        return Err(format!("unsupported CIF element label {label:?}"));
    }
    Ok(sym)
}

fn eval_cif_sym_expr(expr: &str, pt: [f64; 3]) -> Result<f64, String> {
    let s: String = expr
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if s.is_empty() {
        return Err("empty CIF symmetry expression".to_string());
    }
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut acc = 0.0_f64;
    while i < bytes.len() {
        let sign = if bytes[i] == b'+' {
            i += 1;
            1.0
        } else if bytes[i] == b'-' {
            i += 1;
            -1.0
        } else {
            1.0
        };
        let start = i;
        while i < bytes.len() && bytes[i] != b'+' && bytes[i] != b'-' {
            i += 1;
        }
        let term = &s[start..i];
        if term.is_empty() {
            return Err(format!("invalid CIF symmetry expression {expr:?}"));
        }
        let val = match term {
            "x" => pt[0],
            "y" => pt[1],
            "z" => pt[2],
            other => {
                if let Some((num_s, den_s)) = other.split_once('/') {
                    let num: f64 = num_s
                        .parse()
                        .map_err(|_| format!("invalid CIF symmetry term {other:?}"))?;
                    let den: f64 = den_s
                        .parse()
                        .map_err(|_| format!("invalid CIF symmetry term {other:?}"))?;
                    if !num.is_finite() || !den.is_finite() || den == 0.0 {
                        return Err(format!("invalid CIF symmetry fraction {other:?}"));
                    }
                    num / den
                } else {
                    let v: f64 = other
                        .parse()
                        .map_err(|_| format!("unsupported CIF symmetry term {other:?}"))?;
                    if !v.is_finite() {
                        return Err(format!("non-finite CIF symmetry term {other:?}"));
                    }
                    v
                }
            }
        };
        acc += sign * val;
    }
    Ok(acc.rem_euclid(1.0))
}

// ============================================================================
// PDB (Single-frame and multi-frame MODEL/ENDMDL trajectories)
// ============================================================================

fn normalize_element_symbol(raw: &str) -> Option<&'static str> {
    let raw = raw.trim();
    if !(1..=2).contains(&raw.len()) || !raw.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let mut norm = raw.to_ascii_lowercase();
    norm[..1].make_ascii_uppercase();
    elements::lookup(&norm).map(|style| style.symbol)
}

fn infer_pdb_element(raw_name: &str) -> Option<&'static str> {
    let letters: String = raw_name.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    if letters.len() == 2 && let Some(style) = elements::lookup(&letters) {
        return Some(style.symbol);
    }
    // PDB v3 four-character hydrogen names (e.g. "HG11", "HE21", "HO2'") overflow into column 13.
    let bytes = raw_name.as_bytes();
    if bytes.len() == 4
        && bytes[0] == b'H'
        && !bytes[1].is_ascii_lowercase()
        && bytes.iter().all(|b| !b.is_ascii_whitespace())
        && bytes[1..].iter().any(|b| b.is_ascii_digit() || matches!(b, b'\'' | b'*'))
    {
        return Some("H");
    }
    let one = letters.get(..1).and_then(normalize_element_symbol);
    let two = letters.get(..2).and_then(normalize_element_symbol);
    if raw_name.as_bytes()[0].is_ascii_alphabetic() {
        two.or(one)
    } else {
        one.or(two)
    }
}

pub fn parse_pdb_str(title: &str, text: &str) -> Result<Scene, String> {
    let mut frames: Vec<Frame> = Vec::new();
    let mut current_atoms: Vec<Atom> = Vec::new();
    let mut current_cell: Option<[Point; 3]> = None;
    let mut shared_cell: Option<[Point; 3]> = None;

    for (line_idx, line) in text.lines().enumerate() {
        let line_no = line_idx + 1;
        if let Some(record) = line.strip_prefix("CRYST1") {
            let fields: Vec<&str> = record.split_whitespace().collect();
            if fields.len() >= 6 {
                let lengths = [
                    parse_f64_token(fields[0], &format!("PDB CRYST1 line {line_no}"))?,
                    parse_f64_token(fields[1], &format!("PDB CRYST1 line {line_no}"))?,
                    parse_f64_token(fields[2], &format!("PDB CRYST1 line {line_no}"))?,
                ];
                let angles = [
                    parse_f64_token(fields[3], &format!("PDB CRYST1 line {line_no}"))?,
                    parse_f64_token(fields[4], &format!("PDB CRYST1 line {line_no}"))?,
                    parse_f64_token(fields[5], &format!("PDB CRYST1 line {line_no}"))?,
                ];
                let c = cell_f64_to_f32(&cell_from_parameters(
                    lengths,
                    angles,
                    &format!("PDB CRYST1 line {line_no}"),
                )?);
                current_cell = Some(c);
                shared_cell = Some(c);
            }
        } else if line.starts_with("ATOM  ") || line.starts_with("HETATM") {
            if !line.is_ascii() {
                return Err(format!("non-ASCII PDB ATOM/HETATM record at line {line_no}"));
            }
            let column = |range: std::ops::Range<usize>| {
                line.get(range).ok_or_else(|| {
                    format!("truncated PDB ATOM/HETATM record at line {line_no}")
                })
            };
            let context = format!("PDB line {line_no}");
            let x = parse_f64_token(column(30..38)?.trim(), &context)? as f32;
            let y = parse_f64_token(column(38..46)?.trim(), &context)? as f32;
            let z = parse_f64_token(column(46..54)?.trim(), &context)? as f32;

            let elem_col = line.get(76..line.len().min(78)).map(str::trim).unwrap_or("");
            let symbol = if elem_col.is_empty() {
                infer_pdb_element(column(12..16)?).ok_or_else(|| {
                    format!("unable to determine element from PDB line {line_no}: {line:?}")
                })?
            } else {
                normalize_element_symbol(elem_col).ok_or_else(|| {
                    format!("invalid explicit PDB element {elem_col:?} at line {line_no}")
                })?
            };

            current_atoms.push(make_atom(
                current_atoms.len() + 1,
                symbol,
                [x, y, z],
                false,
                None,
            )?);
        } else if line.starts_with("ENDMDL") && !current_atoms.is_empty() {
            let cell = current_cell.or(shared_cell);
            frames.push(Frame {
                atoms: std::mem::take(&mut current_atoms),
                cell,
                pbc: cell.map(|_| [true, true, true]),
            });
            current_cell = None;
        }
    }

    if !current_atoms.is_empty() {
        let cell = current_cell.or(shared_cell);
        frames.push(Frame {
            atoms: current_atoms,
            cell,
            pbc: cell.map(|_| [true, true, true]),
        });
    }

    if frames.is_empty() {
        return Err("PDB file contains no ATOM/HETATM records".to_string());
    }

    Ok(Scene {
        title: title.to_string(),
        frames,
        modes: Vec::new(),
        cube: None,
        color_cube: None,
        source_paths: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gjf(route: &str) -> Result<Scene, String> {
        parse_gjf_str("test.gjf", &format!("# {route}\n\ntest\n\n0 1\nH 1 0 0\n"))
    }

    #[test]
    fn gjf_accepts_route_unit_syntaxes() {
        for route in ["Units(AU)", "Units = (Bohr, Deg)", "Units=(Bohr,Deg)", "Units=AU"] {
            let scene = gjf(route).unwrap();
            assert_eq!(scene.frames[0].atoms[0].position[0], BOHR_TO_ANGSTROM_F64 as f32);
        }
        for route in ["Units(Angstrom)", "Units(Rad,Deg)", "myunits=foo mygeom=check", "foo-units(AU) foo_geom(Check)"] {
            let scene = gjf(route).unwrap();
            assert_eq!(scene.frames[0].atoms[0].position[0], 1.0);
        }
    }

    #[test]
    fn gjf_rejects_invalid_units_and_external_geometry_options() {
        for route in ["Units(AU,Angstrom)", "Units=AU Units=Ang"] {
            assert!(gjf(route).unwrap_err().contains("conflicting GJF coordinate units"));
        }
        assert!(gjf("Units(Bohr,Foo)").unwrap_err().contains("unsupported GJF coordinate unit"));
        assert!(gjf("Units(AU").unwrap_err().contains("unclosed GJF Units"));
        for route in ["Units=", "Units()"] {
            assert!(gjf(route).unwrap_err().contains("empty GJF Units"));
        }
        for route in ["Geom(Check)", "Geom (AllCheck)", "Geom(AllCheck)", "Geom(Connectivity)"] {
            assert!(gjf(route).unwrap_err().contains("requires explicit Cartesian geometry"));
        }
    }

    fn cif(symmetry: &str, sites: &str) -> Result<Scene, String> {
        let text = format!(
            "data_test\n_cell_length_a 10\n_cell_length_b 10\n_cell_length_c 10\n\
             _cell_angle_alpha 90\n_cell_angle_beta 90\n_cell_angle_gamma 120\n\
             _space_group_IT_number 1\n{symmetry}\n\
             loop_\n_atom_site_type_symbol\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\n{sites}"
        );
        parse_cif_str("test.cif", &text)
    }

    #[test]
    fn cif_merges_rounded_special_positions_and_periodic_images() {
        let symmetry = "loop_\n_space_group_symop_operation_xyz\n'x,y,z'\n'-y,x-y,z'\n'y-x,-x,z'";
        let special = cif(symmetry, "C 0.3333 0.6667 0.25").unwrap();
        assert_eq!(special.frames[0].atoms.len(), 1);
        let wrapped = cif("", "C 0.00001 0 0\nC 0.99999 0 0").unwrap();
        assert_eq!(wrapped.frames[0].atoms.len(), 1);
    }

    #[test]
    fn cif_preserves_distinct_atoms_and_rejects_overlapping_species() {
        let h2 = cif("", "H 0 0 0\nH 0.074 0 0").unwrap();
        assert_eq!(h2.frames[0].atoms.len(), 2);
        let overlap = cif("", "C 0.00001 0 0\nO 0.99999 0 0").unwrap_err();
        assert_eq!(overlap, "CIF overlapping species/disorder is unsupported");
    }
}
