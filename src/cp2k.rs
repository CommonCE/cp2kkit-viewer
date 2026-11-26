use crate::elements;
use crate::scene::{Atom, Frame, Point, Scene};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const BOHR_TO_ANGSTROM: f32 = 0.529177210903;

/// Parses a CP2K `.inp` or `.restart` file read-only into a `Scene`.
///
/// Supported subset (aligned with cp2kkit's strict reader):
/// - Single `&SUBSYS` with `&CELL` (`A`/`B`/`C` or `ABC` + `ALPHA_BETA_GAMMA`, `PERIODIC`,
///   `[angstrom]` / `[bohr]` / `[a.u.]`), `&KIND <label>` (`ELEMENT`), and either inline
///   `&COORD` (`UNIT`, `SCALED`) or `&TOPOLOGY` (`COORD_FILE_NAME` XYZ/extXYZ relative to the input file).
/// - Zero or more `&MOTION/&CONSTRAINT/&FIXED_ATOMS` blocks with repeated `LIST` lines
///   (single 1-based integers and `a..b` / `a-b` ranges) and `COMPONENTS_TO_FIX`.
/// - Rejects `@` preprocessor directives, unbalanced sections, non-1x1x1 `MULTIPLE_UNIT_CELL`,
///   and non-finite or out-of-range values rather than silently guessing.
pub fn load_cp2k_file(path: &Path) -> Result<Scene, String> {
    let text = fs::read_to_string(path)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    let title = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("cp2k.inp");
    let base_dir = path.parent();
    parse_cp2k_str(title, &text, base_dir)
}

#[derive(Default)]
struct FixedBlock {
    components: String,
    list_tokens: Vec<(usize, String)>,
}

pub fn parse_cp2k_str(title: &str, text: &str, base_dir: Option<&Path>) -> Result<Scene, String> {
    let mut stack: Vec<(String, Vec<String>)> = Vec::new();
    let mut subsystems = 0usize;
    let mut cell_rows: Vec<(usize, Vec<String>)> = Vec::new();
    let mut coord_rows: Vec<(usize, Vec<String>)> = Vec::new();
    let mut topo_rows: Vec<(usize, Vec<String>)> = Vec::new();
    let mut kind_rows: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    let mut fixed_blocks: Vec<FixedBlock> = Vec::new();
    let mut current_fixed: Option<FixedBlock> = None;

    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let stripped = strip_comment(raw).trim();
        if stripped.is_empty() {
            continue;
        }
        if stripped.starts_with('@') {
            return Err(format!(
                "CP2K preprocessor directives are unsupported at line {line_no}"
            ));
        }
        let fields = split_tokens(stripped, line_no)?;
        if fields.is_empty() {
            continue;
        }
        let head = fields[0].to_ascii_uppercase();
        if head == "&END" {
            let Some((open_name, _)) = stack.pop() else {
                return Err(format!("unbalanced &END at line {line_no}"));
            };
            if fields.len() > 1 && fields[1].to_ascii_uppercase() != open_name {
                return Err(format!(
                    "mismatched &END {} for &{} at line {line_no}",
                    fields[1], open_name
                ));
            }
            if open_name == "FIXED_ATOMS"
                && let Some(block) = current_fixed.take()
            {
                fixed_blocks.push(block);
            }
            continue;
        }
        if let Some(sec_raw) = head.strip_prefix('&') {
            let sec = sec_raw.to_string();
            if let Some((parent, _)) = stack.last()
                && matches!(parent.as_str(), "CELL" | "COORD")
            {
                return Err(format!(
                    "nested section &{sec} inside &{parent} is unsupported at line {line_no}"
                ));
            }
            if matches!(sec.as_str(), "CELL" | "COORD") && fields.len() != 1 {
                return Err(format!(
                    "section arguments on &{sec} are unsupported at line {line_no}"
                ));
            }
            if sec == "SUBSYS" {
                subsystems += 1;
            }
            let in_constraint = stack.len() >= 2
                && stack[stack.len() - 1].0 == "CONSTRAINT"
                && stack[stack.len() - 2].0 == "MOTION";
            if sec == "FIXED_ATOMS" && in_constraint {
                current_fixed = Some(FixedBlock {
                    components: "XYZ".to_string(),
                    list_tokens: Vec::new(),
                });
            }
            stack.push((sec, fields[1..].to_vec()));
            continue;
        }

        if let Some(block) = current_fixed.as_mut() {
            let key = head.as_str();
            if key == "COMPONENTS_TO_FIX" {
                if fields.len() != 2 {
                    return Err(format!(
                        "COMPONENTS_TO_FIX expects one value at line {line_no}"
                    ));
                }
                block.components = normalize_components(&fields[1], line_no)?;
            } else if key == "LIST" {
                for tok in &fields[1..] {
                    block.list_tokens.push((line_no, tok.clone()));
                }
            }
            continue;
        }

        if stack.len() >= 2 && stack[stack.len() - 2].0 == "SUBSYS" {
            let section = stack[stack.len() - 1].0.as_str();
            match section {
                "CELL" => cell_rows.push((line_no, fields)),
                "COORD" => coord_rows.push((line_no, fields)),
                "TOPOLOGY" => topo_rows.push((line_no, fields)),
                "KIND" => kind_rows.push((stack[stack.len() - 1].1.clone(), fields)),
                _ => {}
            }
        }
    }

    if let Some((open_name, _)) = stack.last() {
        return Err(format!("truncated CP2K file: unclosed section &{open_name}"));
    }
    if subsystems != 1 {
        return Err(format!(
            "CP2K file must contain exactly one &SUBSYS section (found {subsystems})"
        ));
    }

    let mut kinds: HashMap<String, String> = HashMap::new();
    let mut kind_mags: HashMap<String, f32> = HashMap::new();
    for (kind_args, fields) in kind_rows {
        if kind_args.len() != 1 || fields.len() != 2 {
            continue;
        }
        if fields[0].eq_ignore_ascii_case("ELEMENT") {
            kinds.insert(kind_args[0].clone(), fields[1].clone());
        } else if fields[0].eq_ignore_ascii_case("MAGNETIZATION") {
            let val = parse_f32_token(&fields[1], 0)?;
            kind_mags.insert(kind_args[0].clone(), val);
        }
    }

    let (cell, pbc, periodic_str) = parse_cell_rows(&cell_rows)?;

    let mut atoms = if !coord_rows.is_empty() {
        parse_coord_rows(&coord_rows, &kinds, &kind_mags, cell)?
    } else if !topo_rows.is_empty() {
        load_topology_coords(&topo_rows, &kinds, &kind_mags, base_dir)?
    } else {
        return Err("CP2K &SUBSYS lacks both inline &COORD and &TOPOLOGY COORD_FILE_NAME".to_string());
    };

    if cell.is_none() && periodic_str != "NONE" {
        return Err("periodic CP2K input lacks an explicit &CELL".to_string());
    }

    apply_fixed_blocks(&mut atoms, &fixed_blocks)?;

    Ok(Scene {
        title: title.to_string(),
        frames: vec![Frame { atoms, cell, pbc }],
        modes: Vec::new(),
        cube: None,
        color_cube: None,
    })
}

fn strip_comment(raw: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    for (idx, ch) in raw.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' | '!' if !in_single && !in_double => return &raw[..idx],
            _ => {}
        }
    }
    raw
}

fn split_tokens(line: &str, line_no: usize) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in line.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '\'' || ch == '"' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if quote.is_some() {
        return Err(format!("unclosed quote in CP2K file at line {line_no}"));
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    Ok(tokens)
}

fn parse_f32_token(tok: &str, line_no: usize) -> Result<f32, String> {
    let norm = if tok.contains(['D', 'd']) {
        tok.replace(['D', 'd'], "e")
    } else {
        tok.to_string()
    };
    let val: f32 = norm
        .parse()
        .map_err(|_| format!("invalid numeric value {tok:?} at line {line_no}"))?;
    if !val.is_finite() {
        return Err(format!("non-finite numeric value {tok:?} at line {line_no}"));
    }
    Ok(val)
}

fn parse_length_triple(args: &[String], default_unit: &str, line_no: usize) -> Result<Point, String> {
    let (unit, nums) = if let Some(first) = args.first()
        && first.starts_with('[')
        && first.ends_with(']')
    {
        (first.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase(), &args[1..])
    } else {
        (default_unit.to_ascii_lowercase(), args)
    };
    if nums.len() != 3 {
        return Err(format!(
            "expected three coordinate/cell values at line {line_no}, got {}",
            nums.len()
        ));
    }
    let factor = match unit.as_str() {
        "angstrom" => 1.0_f32,
        "bohr" | "a.u." => BOHR_TO_ANGSTROM,
        _ => return Err(format!("unsupported length unit {unit:?} at line {line_no}")),
    };
    Ok([
        parse_f32_token(&nums[0], line_no)? * factor,
        parse_f32_token(&nums[1], line_no)? * factor,
        parse_f32_token(&nums[2], line_no)? * factor,
    ])
}

fn parse_cell_rows(
    cell_rows: &[(usize, Vec<String>)],
) -> Result<(Option<[Point; 3]>, Option<[bool; 3]>, String), String> {
    let mut vec_a: Option<Point> = None;
    let mut vec_b: Option<Point> = None;
    let mut vec_c: Option<Point> = None;
    let mut abc: Option<Point> = None;
    let mut angles: Point = [90.0, 90.0, 90.0];
    let mut angles_set = false;
    let mut periodic = "XYZ".to_string();

    for (line_no, fields) in cell_rows {
        let key = fields[0].to_ascii_uppercase();
        let args = &fields[1..];
        match key.as_str() {
            "A" => {
                if vec_a.is_some() {
                    return Err(format!("duplicate CELL vector A at line {line_no}"));
                }
                vec_a = Some(parse_length_triple(args, "angstrom", *line_no)?);
            }
            "B" => {
                if vec_b.is_some() {
                    return Err(format!("duplicate CELL vector B at line {line_no}"));
                }
                vec_b = Some(parse_length_triple(args, "angstrom", *line_no)?);
            }
            "C" => {
                if vec_c.is_some() {
                    return Err(format!("duplicate CELL vector C at line {line_no}"));
                }
                vec_c = Some(parse_length_triple(args, "angstrom", *line_no)?);
            }
            "ABC" => {
                abc = Some(parse_length_triple(args, "angstrom", *line_no)?);
            }
            "ALPHA_BETA_GAMMA" => {
                let nums = if let Some(first) = args.first()
                    && first.starts_with('[')
                    && first.ends_with(']')
                {
                    if !first.eq_ignore_ascii_case("[deg]") {
                        return Err(format!(
                            "only [deg] cell angles supported at line {line_no}"
                        ));
                    }
                    &args[1..]
                } else {
                    args
                };
                if nums.len() != 3 {
                    return Err(format!(
                        "ALPHA_BETA_GAMMA requires three values at line {line_no}"
                    ));
                }
                angles = [
                    parse_f32_token(&nums[0], *line_no)?,
                    parse_f32_token(&nums[1], *line_no)?,
                    parse_f32_token(&nums[2], *line_no)?,
                ];
                if angles.iter().any(|&a| a <= 0.0 || a >= 180.0) {
                    return Err(format!("invalid cell angles at line {line_no}"));
                }
                angles_set = true;
            }
            "PERIODIC" => {
                if args.len() != 1 {
                    return Err(format!("PERIODIC expects one value at line {line_no}"));
                }
                periodic = args[0].to_ascii_uppercase();
            }
            "MULTIPLE_UNIT_CELL" => {
                if args != ["1", "1", "1"] {
                    return Err(format!(
                        "non-1x1x1 MULTIPLE_UNIT_CELL is unsupported at line {line_no}"
                    ));
                }
            }
            "SYMMETRY" | "CELL_FILE_FORMAT" | "CELL_FILE_NAME" => {
                if key != "SYMMETRY" {
                    return Err(format!("unsupported CELL keyword {key} at line {line_no}"));
                }
            }
            _ => {
                return Err(format!("unsupported CELL keyword {key} at line {line_no}"));
            }
        }
    }

    let has_vectors = vec_a.is_some() || vec_b.is_some() || vec_c.is_some();
    if has_vectors && (vec_a.is_none() || vec_b.is_none() || vec_c.is_none() || abc.is_some() || angles_set) {
        return Err("ambiguous or incomplete &CELL specification".to_string());
    }

    let lattice = if let (Some(a), Some(b), Some(c)) = (vec_a, vec_b, vec_c) {
        Some([a, b, c])
    } else if let Some([a, b, c]) = abc {
        if a <= 0.0 || b <= 0.0 || c <= 0.0 {
            return Err("CELL ABC lengths must be positive".to_string());
        }
        let alpha = angles[0].to_radians();
        let beta = angles[1].to_radians();
        let gamma = angles[2].to_radians();
        let cx = c * beta.cos();
        let cy = c * (alpha.cos() - beta.cos() * gamma.cos()) / gamma.sin();
        let cz2 = c * c - cx * cx - cy * cy;
        if cz2 <= 0.0 {
            return Err("invalid CELL lengths and angles".to_string());
        }
        Some([
            [a, 0.0, 0.0],
            [b * gamma.cos(), b * gamma.sin(), 0.0],
            [cx, cy, cz2.sqrt()],
        ])
    } else {
        None
    };

    if let Some(cell) = &lattice {
        let [a, b, c] = *cell;
        let det = a[0] * (b[1] * c[2] - b[2] * c[1])
            - a[1] * (b[0] * c[2] - b[2] * c[0])
            + a[2] * (b[0] * c[1] - b[1] * c[0]);
        if !det.is_finite() || det.abs() < 1e-12 {
            return Err("singular or invalid &CELL matrix".to_string());
        }
    }

    if !matches!(
        periodic.as_str(),
        "XYZ" | "XY" | "XZ" | "YZ" | "X" | "Y" | "Z" | "NONE"
    ) {
        return Err(format!("unsupported PERIODIC value: {periodic:?}"));
    }

    let pbc = lattice.map(|_| {
        [
            periodic.contains('X'),
            periodic.contains('Y'),
            periodic.contains('Z'),
        ]
    });
    Ok((lattice, pbc, periodic))
}

fn resolve_element(kind_label: &str, kinds: &HashMap<String, String>) -> Option<&'static elements::ElementStyle> {
    let mapped = kinds.get(kind_label).map(String::as_str).unwrap_or(kind_label);
    elements::lookup(mapped)
}

fn parse_coord_rows(
    coord_rows: &[(usize, Vec<String>)],
    kinds: &HashMap<String, String>,
    kind_mags: &HashMap<String, f32>,
    cell: Option<[Point; 3]>,
) -> Result<Vec<Atom>, String> {
    let mut unit = "angstrom".to_string();
    let mut scaled = false;
    let mut raw_atoms: Vec<(usize, &'static elements::ElementStyle, Option<f32>, Vec<String>)> =
        Vec::new();

    for (line_no, fields) in coord_rows {
        let key = fields[0].to_ascii_uppercase();
        if key == "UNIT" && fields.len() == 2 {
            unit = fields[1]
                .trim_matches(|c| c == '[' || c == ']')
                .to_ascii_lowercase();
        } else if key == "SCALED" {
            if fields.len() > 2 {
                return Err(format!("invalid SCALED directive at line {line_no}"));
            }
            scaled = if fields.len() == 1 {
                true
            } else {
                match fields[1].to_ascii_uppercase().as_str() {
                    "T" | "TRUE" | ".TRUE." => true,
                    "F" | "FALSE" | ".FALSE." => false,
                    _ => return Err(format!("invalid SCALED value at line {line_no}")),
                }
            };
        } else {
            if fields.len() != 4 {
                return Err(format!("unsupported &COORD record at line {line_no}"));
            }
            let style = resolve_element(&fields[0], kinds).ok_or_else(|| {
                format!(
                    "unknown KIND {:?} at line {line_no}; supply &KIND/ELEMENT mapping",
                    fields[0]
                )
            })?;
            let mag = resolve_magnetization(&fields[0], kind_mags);
            raw_atoms.push((*line_no, style, mag, fields[1..].to_vec()));
        }
    }

    if raw_atoms.is_empty() {
        return Err("no atoms found in &COORD".to_string());
    }
    if !matches!(unit.as_str(), "angstrom" | "bohr" | "a.u.") {
        return Err(format!("unsupported &COORD UNIT {unit:?}"));
    }
    if scaled && cell.is_none() {
        return Err("SCALED &COORD requires an explicit &CELL".to_string());
    }

    let mut atoms = Vec::with_capacity(raw_atoms.len());
    for (idx, (line_no, style, magnetization, tokens)) in raw_atoms.into_iter().enumerate() {
        let pos = if scaled {
            let f = [
                parse_f32_token(&tokens[0], line_no)?,
                parse_f32_token(&tokens[1], line_no)?,
                parse_f32_token(&tokens[2], line_no)?,
            ];
            let lat = cell.unwrap();
            std::array::from_fn(|j| f[0] * lat[0][j] + f[1] * lat[1][j] + f[2] * lat[2][j])
        } else {
            parse_length_triple(&tokens, &unit, line_no)?
        };
        atoms.push(Atom {
            source_index: idx + 1,
            shift: [0, 0, 0],
            symbol: style.symbol.to_string(),
            position: pos,
            rgb: style.rgb,
            covalent_radius: style.covalent_radius,
            fixed: false,
            fixed_components: None,
            magnetization,
        });
    }
    Ok(atoms)
}

fn resolve_magnetization(label: &str, kind_mags: &HashMap<String, f32>) -> Option<f32> {
    if let Some(&v) = kind_mags.get(label) {
        return Some(v);
    }
    kind_mags
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(label))
        .map(|(_, &v)| v)
}

fn load_topology_coords(
    topo_rows: &[(usize, Vec<String>)],
    kinds: &HashMap<String, String>,
    kind_mags: &HashMap<String, f32>,
    base_dir: Option<&Path>,
) -> Result<Vec<Atom>, String> {
    let mut format: Option<String> = None;
    let mut file_name: Option<(usize, String)> = None;
    for (line_no, fields) in topo_rows {
        let key = fields[0].to_ascii_uppercase();
        if key == "COORD_FILE_FORMAT" && fields.len() >= 2 {
            format = Some(fields[1].to_ascii_uppercase());
        } else if key == "COORD_FILE_NAME" && fields.len() >= 2 {
            file_name = Some((*line_no, fields[1].clone()));
        } else if key == "MULTIPLE_UNIT_CELL" && fields[1..] != ["1", "1", "1"] {
            return Err(format!(
                "non-1x1x1 &TOPOLOGY MULTIPLE_UNIT_CELL is unsupported at line {line_no}"
            ));
        }
    }
    let Some((line_no, rel)) = file_name else {
        return Err("CP2K &TOPOLOGY lacks COORD_FILE_NAME".to_string());
    };
    if let Some(fmt) = &format
        && !matches!(fmt.as_str(), "XYZ" | "EXTXYZ")
    {
        return Err(format!(
            "unsupported &TOPOLOGY COORD_FILE_FORMAT {fmt:?} at line {line_no} (only XYZ/EXTXYZ supported)"
        ));
    }
    let path = if Path::new(&rel).is_absolute() {
        PathBuf::from(&rel)
    } else if let Some(dir) = base_dir {
        dir.join(&rel)
    } else {
        PathBuf::from(&rel)
    };
    let text = fs::read_to_string(&path).map_err(|err| {
        format!(
            "failed to read COORD_FILE_NAME {} (from line {line_no}): {err}",
            path.display()
        )
    })?;
    let mut xyz_scene = Scene::from_xyz_str(&rel, &text)?;
    let mut frame = xyz_scene.frames.pop().ok_or_else(|| {
        format!("COORD_FILE_NAME {} contains no XYZ frames", path.display())
    })?;
    // Apply KIND -> ELEMENT mapping if needed (standard XYZ already validated elements).
    for atom in &mut frame.atoms {
        let mag = resolve_magnetization(&atom.symbol, kind_mags);
        if let Some(style) = resolve_element(&atom.symbol, kinds) {
            atom.symbol = style.symbol.to_string();
            atom.rgb = style.rgb;
            atom.covalent_radius = style.covalent_radius;
        }
        if mag.is_some() {
            atom.magnetization = mag;
        }
    }
    Ok(frame.atoms)
}

fn normalize_components(raw: &str, line_no: usize) -> Result<String, String> {
    let up = raw.to_ascii_uppercase();
    if up.is_empty() || !up.chars().all(|c| matches!(c, 'X' | 'Y' | 'Z')) {
        return Err(format!(
            "invalid COMPONENTS_TO_FIX {raw:?} at line {line_no}"
        ));
    }
    let mut out = String::new();
    for axis in ['X', 'Y', 'Z'] {
        if up.contains(axis) {
            out.push(axis);
        }
    }
    Ok(out)
}

fn merge_components(existing: Option<&str>, added: &str) -> String {
    let mut out = String::new();
    for axis in ['X', 'Y', 'Z'] {
        if existing.is_some_and(|s| s.contains(axis)) || added.contains(axis) {
            out.push(axis);
        }
    }
    out
}

fn apply_fixed_blocks(atoms: &mut [Atom], blocks: &[FixedBlock]) -> Result<(), String> {
    let count = atoms.len();
    for block in blocks {
        for (line_no, raw_tok) in &block.list_tokens {
            for part in raw_tok.split(',') {
                let tok = part.trim();
                if tok.is_empty() {
                    continue;
                }
                let (start, end) = if let Some((a, b)) = tok.split_once("..") {
                    (parse_pos_index(a, *line_no)?, parse_pos_index(b, *line_no)?)
                } else if let Some((a, b)) = tok.split_once('-') {
                    (parse_pos_index(a, *line_no)?, parse_pos_index(b, *line_no)?)
                } else {
                    let idx = parse_pos_index(tok, *line_no)?;
                    (idx, idx)
                };
                if start > end || end > count {
                    return Err(format!(
                        "&FIXED_ATOMS index/range {tok:?} at line {line_no} out of 1..={count}"
                    ));
                }
                for idx in start..=end {
                    let atom = &mut atoms[idx - 1];
                    let merged = merge_components(atom.fixed_components.as_deref(), &block.components);
                    atom.fixed = true;
                    atom.fixed_components = Some(merged);
                }
            }
        }
    }
    Ok(())
}

fn parse_pos_index(tok: &str, line_no: usize) -> Result<usize, String> {
    let val: usize = tok
        .trim()
        .parse()
        .map_err(|_| format!("invalid &FIXED_ATOMS index {tok:?} at line {line_no}"))?;
    if val == 0 {
        return Err(format!(
            "&FIXED_ATOMS indices are 1-based; got 0 at line {line_no}"
        ));
    }
    Ok(val)
}
