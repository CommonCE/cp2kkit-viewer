/// VESTA-inspired crystallographic element palette and Cordero (2008) covalent radii.
///
/// RGB colors are independently chosen to match familiar VESTA-style visual
/// conventions without copying proprietary VESTA data files.
///
/// Covalent radii (in angstrom) for Z = 1..=96 follow:
///   B. Cordero, V. Gómez, A. E. Platero-Prats, M. Revés, J. Echeverría,
///   E. Cremades, F. Barragán, and S. Alvarez,
///   "Covalent radii revisited", Dalton Trans., 2008, 2832-2838.
///   DOI: 10.1039/B801115J
///
/// Single-value conventions for multi-state entries in Cordero (2008):
///   - C: sp3 value 0.76 A (sp2 = 0.73 A, sp = 0.69 A)
///   - Mn: 1.50 A midpoint of low-spin (1.39 A) and high-spin (1.61 A)
///   - Fe: 1.42 A midpoint of low-spin (1.32 A) and high-spin (1.52 A)
///   - Co: 1.38 A midpoint of low-spin (1.26 A) and high-spin (1.50 A)
///
/// Elements Z = 97..=118 (Bk-Og) are outside Cordero (2008) and store `None`
/// for `covalent_radius` rather than inventing bond radii. Bond perception is
/// purely a geometric visualization heuristic, not chemical bond-order analysis.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ElementStyle {
    pub symbol: &'static str,
    pub rgb: [u8; 3],
    pub covalent_radius: Option<f32>,
}

pub const FALLBACK_STYLE: ElementStyle = ElementStyle {
    symbol: "?",
    rgb: [255, 0, 255],
    covalent_radius: None,
};

const FALLBACK_DISPLAY_COVALENT_RADIUS: f32 = 1.50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayMode {
    BallAndStick,
    SpaceFilling,
    AtomsOnly,
}

impl DisplayMode {
    pub fn next(self) -> Self {
        match self {
            Self::BallAndStick => Self::SpaceFilling,
            Self::SpaceFilling => Self::AtomsOnly,
            Self::AtomsOnly => Self::BallAndStick,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::BallAndStick => "Ball-and-stick",
            Self::SpaceFilling => "Space-filling",
            Self::AtomsOnly => "Atoms-only",
        }
    }
}

pub fn display_radius(covalent_radius: Option<f32>, mode: DisplayMode) -> f32 {
    let base = covalent_radius.unwrap_or(FALLBACK_DISPLAY_COVALENT_RADIUS);
    match mode {
        DisplayMode::BallAndStick | DisplayMode::AtomsOnly => (base * 0.42).clamp(0.20, 0.56),
        DisplayMode::SpaceFilling => (base * 1.15).clamp(0.42, 1.55),
    }
}

pub fn lookup(symbol: &str) -> Option<&'static ElementStyle> {
    ELEMENTS.iter().find(|entry| entry.symbol == symbol)
}

pub fn lookup_ignore_ascii_case(symbol: &str) -> Option<&'static ElementStyle> {
    ELEMENTS.iter().find(|entry| entry.symbol.eq_ignore_ascii_case(symbol))
}

pub fn lookup_by_atomic_number(z: usize) -> Option<&'static ElementStyle> {
    z.checked_sub(1).and_then(|index| ELEMENTS.get(index))
}

pub(crate) fn infer_from_label(label: &str) -> Option<&'static ElementStyle> {
    let prefix = label
        .split_once(['_', '-'])
        .map_or(label, |(prefix, _)| prefix)
        .trim_end_matches(|c: char| c.is_ascii_digit());
    // Element table symbols are all nonempty ASCII letters.
    lookup_ignore_ascii_case(prefix)
}

pub fn style_or_fallback(symbol: &str) -> ElementStyle {
    lookup(symbol).copied().unwrap_or(FALLBACK_STYLE)
}

const fn el(symbol: &'static str, rgb: [u8; 3], covalent_radius: f32) -> ElementStyle {
    ElementStyle {
        symbol,
        rgb,
        covalent_radius: Some(covalent_radius),
    }
}

const fn el_no_radius(symbol: &'static str, rgb: [u8; 3]) -> ElementStyle {
    ElementStyle {
        symbol,
        rgb,
        covalent_radius: None,
    }
}

// Complete periodic table (Z = 1..=118); Cordero (2008) radii for Z = 1..=96 (angstrom).
pub const ELEMENTS: [ElementStyle; 118] = [
    // Period 1
    el("H", [255, 204, 204], 0.31),
    el("He", [217, 255, 255], 0.28),
    // Period 2
    el("Li", [134, 224, 116], 1.28),
    el("Be", [194, 255, 0], 0.96),
    el("B", [32, 162, 15], 0.84),
    el("C", [128, 73, 41], 0.76),
    el("N", [176, 185, 230], 0.71),
    el("O", [255, 13, 13], 0.66),
    el("F", [176, 230, 176], 0.57),
    el("Ne", [179, 227, 245], 0.58),
    // Period 3
    el("Na", [249, 220, 60], 1.66),
    el("Mg", [252, 124, 22], 1.41),
    el("Al", [129, 179, 214], 1.21),
    el("Si", [53, 102, 180], 1.11),
    el("P", [193, 155, 217], 1.07),
    el("S", [255, 224, 51], 1.05),
    el("Cl", [31, 240, 31], 1.02),
    el("Ar", [128, 209, 227], 1.06),
    // Period 4
    el("K", [161, 33, 247], 2.03),
    el("Ca", [91, 151, 219], 1.76),
    el("Sc", [182, 102, 210], 1.70),
    el("Ti", [120, 202, 255], 1.60),
    el("V", [214, 72, 54], 1.53),
    el("Cr", [60, 105, 205], 1.39),
    el("Mn", [169, 9, 158], 1.50), // Cordero 2008 LS=1.39, HS=1.61 midpoint
    el("Fe", [181, 113, 30], 1.42), // Cordero 2008 LS=1.32, HS=1.52 midpoint
    el("Co", [46, 98, 210], 1.38),  // Cordero 2008 LS=1.26, HS=1.50 midpoint
    el("Ni", [176, 186, 188], 1.24),
    el("Cu", [204, 112, 58], 1.32),
    el("Zn", [143, 143, 178], 1.22),
    el("Ga", [159, 227, 115], 1.22),
    el("Ge", [126, 110, 168], 1.20),
    el("As", [117, 208, 88], 1.19),
    el("Se", [154, 239, 15], 1.20),
    el("Br", [166, 41, 41], 1.20),
    el("Kr", [92, 184, 209], 1.16),
    // Period 5
    el("Rb", [164, 46, 176], 2.20),
    el("Sr", [0, 220, 48], 1.95),
    el("Y", [104, 162, 168], 1.90),
    el("Zr", [86, 204, 130], 1.75),
    el("Nb", [76, 178, 120], 1.64),
    el("Mo", [120, 186, 196], 1.54),
    el("Tc", [204, 176, 180], 1.47),
    el("Ru", [170, 195, 185], 1.46),
    el("Rh", [198, 214, 222], 1.42),
    el("Pd", [193, 196, 196], 1.39),
    el("Ag", [184, 184, 198], 1.45),
    el("Cd", [242, 31, 172], 1.44),
    el("In", [214, 128, 186], 1.42),
    el("Sn", [155, 143, 184], 1.39),
    el("Sb", [216, 131, 80], 1.39),
    el("Te", [173, 162, 82], 1.38),
    el("I", [148, 0, 148], 1.39),
    el("Xe", [66, 158, 176], 1.40),
    // Period 6 & Lanthanides
    el("Cs", [64, 214, 178], 2.44),
    el("Ba", [30, 239, 44], 2.15),
    el("La", [90, 186, 230], 2.07),
    el("Ce", [235, 232, 132], 2.04),
    el("Pr", [253, 224, 156], 2.03),
    el("Nd", [252, 142, 7], 2.01),
    el("Pm", [0, 0, 246], 1.99),
    el("Sm", [252, 6, 126], 1.98),
    el("Eu", [250, 8, 253], 1.98),
    el("Gd", [192, 255, 192], 1.96),
    el("Tb", [113, 117, 178], 1.94),
    el("Dy", [48, 200, 160], 1.92),
    el("Ho", [0, 192, 156], 1.92),
    el("Er", [86, 114, 114], 1.89),
    el("Tm", [0, 212, 82], 1.90),
    el("Yb", [38, 222, 252], 1.87),
    el("Lu", [38, 180, 180], 1.87),
    el("Hf", [180, 180, 89], 1.75),
    el("Ta", [183, 154, 85], 1.70),
    el("W", [138, 170, 214], 1.62),
    el("Re", [179, 177, 142], 1.51),
    el("Os", [201, 178, 119], 1.44),
    el("Ir", [196, 204, 214], 1.41),
    el("Pt", [204, 204, 214], 1.36),
    el("Au", [254, 178, 56], 1.36),
    el("Hg", [210, 184, 200], 1.32),
    el("Tl", [150, 137, 111], 1.45),
    el("Pb", [120, 124, 136], 1.46),
    el("Bi", [210, 48, 240], 1.48),
    el("Po", [0, 0, 255], 1.40),
    el("At", [117, 79, 69], 1.50),
    el("Rn", [66, 130, 150], 1.50),
    // Period 7 & Actinides (up to Cm, Z=96 in Cordero 2008)
    el("Fr", [66, 0, 102], 2.60),
    el("Ra", [108, 168, 86], 2.21),
    el("Ac", [112, 171, 250], 2.15),
    el("Th", [38, 252, 180], 2.06),
    el("Pa", [0, 161, 255], 2.00),
    el("U", [124, 160, 176], 1.96),
    el("Np", [0, 128, 255], 1.90),
    el("Pu", [0, 107, 255], 1.87),
    el("Am", [84, 92, 242], 1.80),
    el("Cm", [120, 92, 227], 1.69),
    // Z = 97..=118: outside Cordero (2008); no covalent bond radius assigned.
    el_no_radius("Bk", [138, 79, 227]),
    el_no_radius("Cf", [161, 54, 212]),
    el_no_radius("Es", [179, 31, 212]),
    el_no_radius("Fm", [179, 31, 186]),
    el_no_radius("Md", [179, 13, 166]),
    el_no_radius("No", [189, 13, 135]),
    el_no_radius("Lr", [199, 0, 102]),
    el_no_radius("Rf", [204, 0, 89]),
    el_no_radius("Db", [209, 0, 79]),
    el_no_radius("Sg", [217, 0, 69]),
    el_no_radius("Bh", [224, 0, 56]),
    el_no_radius("Hs", [230, 0, 46]),
    el_no_radius("Mt", [235, 0, 38]),
    el_no_radius("Ds", [235, 0, 38]),
    el_no_radius("Rg", [235, 0, 38]),
    el_no_radius("Cn", [235, 0, 38]),
    el_no_radius("Nh", [235, 0, 38]),
    el_no_radius("Fl", [235, 0, 38]),
    el_no_radius("Mc", [235, 0, 38]),
    el_no_radius("Lv", [235, 0, 38]),
    el_no_radius("Ts", [235, 0, 38]),
    el_no_radius("Og", [235, 0, 38]),
];
