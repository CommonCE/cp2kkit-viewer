use crate::elements;
use crate::scene::{Atom, Frame, Point, Scene, VibrationMode};
use std::fs;
use std::path::Path;

const BOHR_TO_ANGSTROM: f32 = 0.529177210903;

/// Parses a read-only Molden vibration file (e.g. CP2K `*-VIBRATIONS-1.mol`).
///
/// Supports `[Atoms] AU|Angs`, `[FR-COORD]` (bohr per Molden specification),
/// `[FREQ]` (cm^-1, signed), and `[FR-NORM-COORD]` (`vibration <id>` blocks).
/// Never infers `fixed = true` from zero-displacement atoms (symmetry nodes can
/// also have zero displacement); fixed atoms only come from an explicit `--cell`
/// CP2K input or `--fixed`.
pub fn load_molden_file(path: &Path) -> Result<Scene, String> {
    let text = fs::read_to_string(path)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    let title = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("vibrations.mol");
    parse_molden_str(title, &text)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Section {
    None,
    Atoms(f32),
    Freq,
    FrCoord,
    FrNormCoord,
    Other,
}

pub fn parse_molden_str(title: &str, text: &str) -> Result<Scene, String> {
    let mut has_header = false;
    let mut section = Section::None;
    let mut atoms_from_atoms: Vec<Atom> = Vec::new();
    let mut atoms_from_fr_coord: Vec<Atom> = Vec::new();
    let mut freqs: Vec<f32> = Vec::new();
    let mut mode_blocks: Vec<(usize, Vec<Point>)> = Vec::new();

    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            let Some(end) = line.find(']') else {
                return Err(format!("malformed Molden section header at line {line_no}"));
            };
            let tag = line[1..end].trim().to_ascii_uppercase();
            let rest = line[end + 1..].trim().to_ascii_uppercase();
            match tag.as_str() {
                "MOLDEN FORMAT" => {
                    has_header = true;
                    section = Section::None;
                }
                "ATOMS" => {
                    let factor = match rest.as_str() {
                        "AU" | "BOHR" | "" => BOHR_TO_ANGSTROM,
                        "ANGS" | "ANGSTROM" => 1.0,
                        _ => {
                            return Err(format!(
                                "unsupported Molden [Atoms] unit {rest:?} at line {line_no}"
                            ));
                        }
                    };
                    section = Section::Atoms(factor);
                }
                "FREQ" => section = Section::Freq,
                "FR-COORD" => section = Section::FrCoord,
                "FR-NORM-COORD" => section = Section::FrNormCoord,
                _ => section = Section::Other,
            }
            continue;
        }

        match section {
            Section::Atoms(factor) => {
                // Format: EL index atomic_number x y z
                let fields: Vec<&str> = line.split_whitespace().collect();
                if fields.len() < 6 {
                    return Err(format!(
                        "malformed Molden [Atoms] record at line {line_no}: {line}"
                    ));
                }
                let style = elements::lookup(fields[0]).ok_or_else(|| {
                    format!(
                        "unsupported element {:?} in Molden [Atoms] at line {line_no}",
                        fields[0]
                    )
                })?;
                let x = parse_finite(fields[3], line_no)? * factor;
                let y = parse_finite(fields[4], line_no)? * factor;
                let z = parse_finite(fields[5], line_no)? * factor;
                atoms_from_atoms.push(Atom {
                    source_index: atoms_from_atoms.len() + 1,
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
            Section::FrCoord => {
                // Molden specification: [FR-COORD] coordinates are always in bohr (a.u.).
                let fields: Vec<&str> = line.split_whitespace().collect();
                if fields.len() < 4 {
                    return Err(format!(
                        "malformed Molden [FR-COORD] record at line {line_no}: {line}"
                    ));
                }
                let style = elements::lookup(fields[0]).ok_or_else(|| {
                    format!(
                        "unsupported element {:?} in Molden [FR-COORD] at line {line_no}",
                        fields[0]
                    )
                })?;
                let x = parse_finite(fields[1], line_no)? * BOHR_TO_ANGSTROM;
                let y = parse_finite(fields[2], line_no)? * BOHR_TO_ANGSTROM;
                let z = parse_finite(fields[3], line_no)? * BOHR_TO_ANGSTROM;
                atoms_from_fr_coord.push(Atom {
                    source_index: atoms_from_fr_coord.len() + 1,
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
            Section::Freq => {
                let tok = line
                    .split_whitespace()
                    .next()
                    .ok_or_else(|| format!("empty [FREQ] line at line {line_no}"))?;
                freqs.push(parse_finite(tok, line_no)?);
            }
            Section::FrNormCoord => {
                let fields: Vec<&str> = line.split_whitespace().collect();
                if fields.len() >= 2 && fields[0].eq_ignore_ascii_case("vibration") {
                    let id: usize = fields[1].parse().map_err(|_| {
                        format!("invalid vibration id {:?} at line {line_no}", fields[1])
                    })?;
                    mode_blocks.push((id, Vec::new()));
                } else {
                    let Some((_, vecs)) = mode_blocks.last_mut() else {
                        return Err(format!(
                            "displacement vector before 'vibration' header at line {line_no}"
                        ));
                    };
                    if fields.len() != 3 {
                        return Err(format!(
                            "expected 3 displacement components at line {line_no}: {line}"
                        ));
                    }
                    vecs.push([
                        parse_finite(fields[0], line_no)?,
                        parse_finite(fields[1], line_no)?,
                        parse_finite(fields[2], line_no)?,
                    ]);
                }
            }
            Section::None | Section::Other => {}
        }
    }

    if !has_header {
        return Err("missing [Molden Format] header".to_string());
    }

    let atoms = match (atoms_from_atoms.is_empty(), atoms_from_fr_coord.is_empty()) {
        (false, false) => {
            if atoms_from_atoms.len() != atoms_from_fr_coord.len()
                || atoms_from_atoms
                    .iter()
                    .zip(&atoms_from_fr_coord)
                    .any(|(a, b)| a.symbol != b.symbol)
            {
                return Err(
                    "Molden [Atoms] and [FR-COORD] atom counts or element order do not match"
                        .to_string(),
                );
            }
            atoms_from_fr_coord
        }
        (false, true) => atoms_from_atoms,
        (true, false) => atoms_from_fr_coord,
        (true, true) => return Err("Molden file contains no [Atoms] or [FR-COORD]".to_string()),
    };

    if freqs.is_empty() || mode_blocks.is_empty() {
        return Err("Molden file contains no vibrational modes ([FREQ]/[FR-NORM-COORD])".to_string());
    }
    if freqs.len() != mode_blocks.len() {
        return Err(format!(
            "Molden [FREQ] count ({}) does not match [FR-NORM-COORD] block count ({})",
            freqs.len(),
            mode_blocks.len()
        ));
    }

    let mut modes = Vec::with_capacity(freqs.len());
    for (idx, ((mode_id, displacements), freq)) in mode_blocks.into_iter().zip(freqs).enumerate() {
        if displacements.len() != atoms.len() {
            return Err(format!(
                "Molden vibration #{} has {} vectors, expected {} atoms",
                idx + 1,
                displacements.len(),
                atoms.len()
            ));
        }
        modes.push(VibrationMode {
            mode_id: if mode_id > 0 { mode_id } else { idx + 1 },
            frequency_cm_1: freq,
            displacements,
            synthetic: false,
        });
    }

    Ok(Scene {
        title: title.to_string(),
        frames: vec![Frame {
            atoms,
            cell: None,
            pbc: None,
        }],
        modes,
        cube: None,
        color_cube: None,
    })
}

fn parse_finite(tok: &str, line_no: usize) -> Result<f32, String> {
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
