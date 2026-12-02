use crate::cube::{
    ColorMap, ColorRange, DEFAULT_ISO_OPACITY, IsoPalette, IsoSettings, IsoSign, IsoStyle,
    format_iso_value,
};
use crate::elements::DisplayMode;
use crate::render::{Canvas, Theme, UiRect, draw_text, text_width};
use crate::scene::{Boundary, VibrationMode};
use minifb::Key;

pub const TOOLBAR_HEIGHT: usize = 44;

const DEFAULT_ANGLE_DEG: f32 = 15.0;
const MIN_ANGLE_DEG: f32 = 0.01;
const MAX_ANGLE_DEG: f32 = 360.0;
const MAX_INPUT_CHARS: usize = 7;
const MAX_ISO_INPUT_CHARS: usize = 10;
const MAX_VISIBLE_MODES: usize = 9;
const MODE_ROW_HEIGHT: i32 = 24;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ToolbarAction {
    AlignAxis(usize),
    StepRotate { axis: usize, degrees: f32 },
    SetBoundary(Option<Boundary>),
    ToggleCell,
    ToggleShowFixed,
    ToggleMarkFixed,
    CycleDisplayMode,
    ToggleTheme,
    ResetView,
    StepMode(isize),
    SelectMode(usize),
    TogglePlay,
    ScaleAmplitude(f32),
    FocusMoving,
    ToggleArrows,
    ToggleIso,
    CycleIsoStyle,
    AdjustIsoOpacity(f32),
    ToggleFlipColorSign,
    CycleColorMap,
    ToggleSpins,
    SetIsoSign(IsoSign),
    SetIsoValue(f32),
    ScaleIsoValue(f32),
    ExportPng { transparent: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMenu {
    None,
    Display,
    Boundary,
    Modes,
    Iso,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ControlId {
    MenuDisplay,
    MenuBoundary,
    MenuModes,
    MenuIso,
    AlignX,
    AlignY,
    AlignZ,
    RotXNeg,
    RotXPos,
    RotYNeg,
    RotYPos,
    RotZNeg,
    RotZPos,
    AngleInput,
    ModePrev,
    ModeNext,
    // Display dropdown items
    ItemCell,
    ItemShowFixed,
    ItemMarkFixed,
    ItemStyle,
    ItemTheme,
    ItemFit,
    ItemArrows,
    ItemSpins,
    ItemExportPng,
    ItemExportPngTransparent,
    // Boundary dropdown items
    BndEnable,
    BndMin(usize),
    BndMax(usize),
    BndApply,
    BndReset,
    // Modes dropdown items
    ModePlay,
    ModeArrows,
    ModeFocus,
    ModeAmpDec,
    ModeAmpInc,
    ModeItem(usize),
    ModeScrollUp,
    ModeScrollDown,
    // Isosurface dropdown items
    IsoToggle,
    IsoStyle,
    IsoSignPos,
    IsoSignBoth,
    IsoSignNeg,
    IsoHalf,
    IsoInput,
    IsoDouble,
    IsoOpacityDec,
    IsoOpacityInc,
    IsoColorMap,
    IsoFlipColor,
    IsoPreset(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditField {
    Angle,
    BndMin(usize),
    BndMax(usize),
    IsoValue,
}

#[derive(Clone, Copy, Debug)]
struct ControlSpec {
    id: ControlId,
    rect: UiRect,
    label: &'static str,
    accent: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
pub struct DisplayMenuState<'a> {
    pub show_cell: bool,
    pub show_fixed: bool,
    pub mark_fixed: bool,
    pub mode: DisplayMode,
    pub theme: Theme,
    pub arrows_on: bool,
    pub spins_on: bool,
    pub playing: bool,
    pub amplitude: f32,
    pub mode_idx: usize,
    pub modes: &'a [VibrationMode],
    pub iso: Option<IsoSettings>,
    pub cube_range: Option<(f32, f32)>,
}

pub struct Toolbar {
    angle_deg: f32,
    angle_text: String,
    boundary_enabled: bool,
    boundary: Boundary,
    bnd_min_texts: [String; 3],
    bnd_max_texts: [String; 3],
    iso_value: f32,
    iso_text: String,
    iso_presets: [f32; 8],
    editing: Option<EditField>,
    open_menu: OpenMenu,
    hovered: Option<ControlId>,
    pressed: Option<ControlId>,
    has_cell: bool,
    mode_count: usize,
    mode_scroll: usize,
    has_cube: bool,
    has_color_cube: bool,
    has_spins: bool,
}

impl Toolbar {
    pub fn new(
        has_cell: bool,
        initial_boundary: Option<Boundary>,
        mode_count: usize,
        initial_iso: Option<(f32, [f32; 8])>,
        has_color_cube: bool,
        has_spins: bool,
    ) -> Self {
        let boundary = initial_boundary.unwrap_or_else(Boundary::default_periodic);
        let bnd_min_texts = std::array::from_fn(|k| format_number(boundary.min[k]));
        let bnd_max_texts = std::array::from_fn(|k| format_number(boundary.max[k]));
        let (iso_value, iso_presets) = initial_iso.unwrap_or((
            0.005,
            [0.0005, 0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1],
        ));
        Self {
            angle_deg: DEFAULT_ANGLE_DEG,
            angle_text: format_number(DEFAULT_ANGLE_DEG),
            boundary_enabled: has_cell && initial_boundary.is_some(),
            boundary,
            bnd_min_texts,
            bnd_max_texts,
            iso_value,
            iso_text: format_iso_value(iso_value),
            iso_presets,
            editing: None,
            open_menu: OpenMenu::None,
            hovered: None,
            pressed: None,
            has_cell,
            mode_count,
            mode_scroll: 0,
            has_cube: initial_iso.is_some(),
            has_color_cube,
            has_spins,
        }
    }

    pub fn sync_iso_value(&mut self, val: f32) {
        if val.is_finite() && val > 0.0 {
            self.iso_value = val;
            if self.editing != Some(EditField::IsoValue) {
                self.iso_text = format_iso_value(val);
            }
        }
    }

    fn has_modes(&self) -> bool {
        self.mode_count > 0
    }

    fn max_mode_scroll(&self) -> usize {
        self.mode_count.saturating_sub(MAX_VISIBLE_MODES)
    }

    pub fn ensure_mode_visible(&mut self, mode_idx: usize) {
        if self.mode_count <= MAX_VISIBLE_MODES {
            self.mode_scroll = 0;
            return;
        }
        let idx = mode_idx.min(self.mode_count - 1);
        if idx < self.mode_scroll {
            self.mode_scroll = idx;
        } else if idx >= self.mode_scroll + MAX_VISIBLE_MODES {
            self.mode_scroll = (idx + 1).saturating_sub(MAX_VISIBLE_MODES);
        }
        self.mode_scroll = self.mode_scroll.min(self.max_mode_scroll());
    }

    pub fn scroll_modes(&mut self, delta: f32) -> bool {
        if self.open_menu != OpenMenu::Modes
            || self.mode_count <= MAX_VISIBLE_MODES
            || !delta.is_finite()
            || delta == 0.0
        {
            return false;
        }
        let max_scroll = self.max_mode_scroll();
        let next = if delta < 0.0 {
            (self.mode_scroll + 1).min(max_scroll)
        } else {
            self.mode_scroll.saturating_sub(1)
        };
        if next != self.mode_scroll {
            self.mode_scroll = next;
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub fn mode_scroll(&self) -> usize {
        self.mode_scroll
    }

    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    pub fn open_menu(&self) -> OpenMenu {
        self.open_menu
    }

    pub fn close_menus(&mut self) -> (bool, Option<ToolbarAction>) {
        let (edit_dirty, act) = self.commit_edit();
        let menu_dirty = self.open_menu != OpenMenu::None;
        self.open_menu = OpenMenu::None;
        (edit_dirty || menu_dirty, act)
    }

    pub fn active_boundary(&self) -> Option<Boundary> {
        if self.has_cell && self.boundary_enabled {
            Some(self.boundary)
        } else {
            None
        }
    }

    #[cfg(test)]
    pub fn angle_deg(&self) -> f32 {
        self.angle_deg
    }

    #[cfg(test)]
    pub fn angle_text(&self) -> &str {
        &self.angle_text
    }

    pub fn contains_point(&self, px: f32, py: f32) -> bool {
        if py >= 0.0 && py < TOOLBAR_HEIGHT as f32 {
            return true;
        }
        if let Some(panel) = self.dropdown_panel_rect()
            && panel.contains(px, py)
        {
            return true;
        }
        false
    }

    fn base_x(&self) -> i32 {
        if self.has_cell { 216 } else { 114 }
    }

    fn iso_button_x(&self) -> i32 {
        let mx = self.base_x() + 654;
        if self.has_modes() { mx + 160 } else { mx }
    }

    fn dropdown_panel_rect(&self) -> Option<UiRect> {
        match self.open_menu {
            OpenMenu::None => None,
            OpenMenu::Display => {
                let rows = 8 + usize::from(self.has_modes()) + usize::from(self.has_spins);
                Some(UiRect {
                    x: 10,
                    y: TOOLBAR_HEIGHT as i32,
                    w: 224,
                    h: rows as i32 * 28 + 10,
                })
            }
            OpenMenu::Boundary => Some(UiRect {
                x: 100,
                y: TOOLBAR_HEIGHT as i32,
                w: 254,
                h: 178,
            }),
            OpenMenu::Modes => {
                if !self.has_modes() {
                    return None;
                }
                let visible = self.mode_count.min(MAX_VISIBLE_MODES) as i32;
                let footer_h = if self.mode_count > MAX_VISIBLE_MODES {
                    28
                } else {
                    0
                };
                Some(UiRect {
                    x: self.base_x() + 654,
                    y: TOOLBAR_HEIGHT as i32,
                    w: 248,
                    h: 75 + visible * MODE_ROW_HEIGHT + 6 + footer_h,
                })
            }
            OpenMenu::Iso => {
                if !self.has_cube {
                    return None;
                }
                let extra_h = if self.has_color_cube { 30 } else { 0 };
                Some(UiRect {
                    x: self.iso_button_x().min(1018),
                    y: TOOLBAR_HEIGHT as i32,
                    w: 252,
                    h: 234 + extra_h,
                })
            }
        }
    }

    fn top_controls(&self) -> Vec<ControlSpec> {
        let y = 8;
        let h = 28;
        let mut list = Vec::with_capacity(18);

        list.push(ControlSpec {
            id: ControlId::MenuDisplay,
            rect: UiRect { x: 10, y, w: 84, h },
            label: "Display",
            accent: None,
        });
        if self.has_cell {
            list.push(ControlSpec {
                id: ControlId::MenuBoundary,
                rect: UiRect { x: 100, y, w: 94, h },
                label: "Boundary",
                accent: None,
            });
        }
        let base_x = self.base_x();

        let align_w = 34;
        let rot_w = 42;
        let gap = 6;
        let mut x = base_x + 34;
        for (id, label, axis) in [
            (ControlId::AlignX, "X", 0),
            (ControlId::AlignY, "Y", 1),
            (ControlId::AlignZ, "Z", 2),
        ] {
            list.push(ControlSpec {
                id,
                rect: UiRect { x, y, w: align_w, h },
                label,
                accent: Some(axis),
            });
            x += align_w + gap;
        }

        x = base_x + 194;
        for (idx, (id, label, axis)) in [
            (ControlId::RotXNeg, "X-", 0),
            (ControlId::RotXPos, "X+", 0),
            (ControlId::RotYNeg, "Y-", 1),
            (ControlId::RotYPos, "Y+", 1),
            (ControlId::RotZNeg, "Z-", 2),
            (ControlId::RotZPos, "Z+", 2),
        ]
        .into_iter()
        .enumerate()
        {
            list.push(ControlSpec {
                id,
                rect: UiRect { x, y, w: rot_w, h },
                label,
                accent: Some(axis),
            });
            x += rot_w + gap + if idx % 2 == 1 { 4 } else { 0 };
        }

        list.push(ControlSpec {
            id: ControlId::AngleInput,
            rect: UiRect {
                x: base_x + 534,
                y,
                w: 68,
                h,
            },
            label: "",
            accent: None,
        });

        if self.has_modes() {
            let mx = base_x + 654;
            list.push(ControlSpec {
                id: ControlId::MenuModes,
                rect: UiRect { x: mx, y, w: 84, h },
                label: "Modes",
                accent: None,
            });
            list.push(ControlSpec {
                id: ControlId::ModePrev,
                rect: UiRect { x: mx + 90, y, w: 28, h },
                label: "<",
                accent: None,
            });
            list.push(ControlSpec {
                id: ControlId::ModeNext,
                rect: UiRect { x: mx + 124, y, w: 28, h },
                label: ">",
                accent: None,
            });
        }

        if self.has_cube {
            list.push(ControlSpec {
                id: ControlId::MenuIso,
                rect: UiRect {
                    x: self.iso_button_x(),
                    y,
                    w: 78,
                    h,
                },
                label: "Iso",
                accent: None,
            });
        }

        list
    }

    fn dropdown_controls(&self) -> Vec<ControlSpec> {
        let mut list = Vec::new();
        let Some(panel) = self.dropdown_panel_rect() else {
            return list;
        };
        match self.open_menu {
            OpenMenu::None => {}
            OpenMenu::Display => {
                let mut items = vec![
                    (ControlId::ItemCell, ""),
                    (ControlId::ItemShowFixed, ""),
                    (ControlId::ItemMarkFixed, ""),
                    (ControlId::ItemStyle, ""),
                    (ControlId::ItemTheme, ""),
                    (ControlId::ItemFit, ""),
                ];
                if self.has_modes() {
                    items.push((ControlId::ItemArrows, ""));
                }
                if self.has_spins {
                    items.push((ControlId::ItemSpins, ""));
                }
                items.push((ControlId::ItemExportPng, ""));
                items.push((ControlId::ItemExportPngTransparent, ""));
                for (idx, (id, label)) in items.into_iter().enumerate() {
                    list.push(ControlSpec {
                        id,
                        rect: UiRect {
                            x: panel.x + 5,
                            y: panel.y + 5 + idx as i32 * 28,
                            w: panel.w - 10,
                            h: 26,
                        },
                        label,
                        accent: None,
                    });
                }
            }
            OpenMenu::Boundary => {
                list.push(ControlSpec {
                    id: ControlId::BndEnable,
                    rect: UiRect {
                        x: panel.x + 8,
                        y: panel.y + 8,
                        w: panel.w - 16,
                        h: 26,
                    },
                    label: "Enable periodic boundary",
                    accent: None,
                });
                for axis in 0..3usize {
                    let row_y = panel.y + 42 + axis as i32 * 32;
                    list.push(ControlSpec {
                        id: ControlId::BndMin(axis),
                        rect: UiRect {
                            x: panel.x + 36,
                            y: row_y,
                            w: 88,
                            h: 26,
                        },
                        label: "",
                        accent: Some(axis),
                    });
                    list.push(ControlSpec {
                        id: ControlId::BndMax(axis),
                        rect: UiRect {
                            x: panel.x + 152,
                            y: row_y,
                            w: 88,
                            h: 26,
                        },
                        label: "",
                        accent: Some(axis),
                    });
                }
                let btn_y = panel.y + 142;
                list.push(ControlSpec {
                    id: ControlId::BndApply,
                    rect: UiRect {
                        x: panel.x + 8,
                        y: btn_y,
                        w: 118,
                        h: 26,
                    },
                    label: "Apply & Fit",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::BndReset,
                    rect: UiRect {
                        x: panel.x + 132,
                        y: btn_y,
                        w: 114,
                        h: 26,
                    },
                    label: "Reset 0..1",
                    accent: None,
                });
            }
            OpenMenu::Modes => {
                list.push(ControlSpec {
                    id: ControlId::ModePlay,
                    rect: UiRect {
                        x: panel.x + 8,
                        y: panel.y + 8,
                        w: 74,
                        h: 26,
                    },
                    label: "Play",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::ModeArrows,
                    rect: UiRect {
                        x: panel.x + 88,
                        y: panel.y + 8,
                        w: 74,
                        h: 26,
                    },
                    label: "Arrows",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::ModeFocus,
                    rect: UiRect {
                        x: panel.x + 168,
                        y: panel.y + 8,
                        w: 72,
                        h: 26,
                    },
                    label: "Focus",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::ModeAmpDec,
                    rect: UiRect {
                        x: panel.x + 56,
                        y: panel.y + 40,
                        w: 32,
                        h: 24,
                    },
                    label: "-",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::ModeAmpInc,
                    rect: UiRect {
                        x: panel.x + 156,
                        y: panel.y + 40,
                        w: 32,
                        h: 24,
                    },
                    label: "+",
                    accent: None,
                });
                let visible = self.mode_count.min(MAX_VISIBLE_MODES);
                let start = self.mode_scroll.min(self.max_mode_scroll());
                for row in 0..visible {
                    let idx = start + row;
                    list.push(ControlSpec {
                        id: ControlId::ModeItem(idx),
                        rect: UiRect {
                            x: panel.x + 6,
                            y: panel.y + 75 + row as i32 * MODE_ROW_HEIGHT,
                            w: panel.w - 12,
                            h: MODE_ROW_HEIGHT - 2,
                        },
                        label: "",
                        accent: None,
                    });
                }
                if self.mode_count > MAX_VISIBLE_MODES {
                    let footer_y = panel.y + 75 + visible as i32 * MODE_ROW_HEIGHT + 4;
                    list.push(ControlSpec {
                        id: ControlId::ModeScrollUp,
                        rect: UiRect {
                            x: panel.x + 8,
                            y: footer_y,
                            w: 64,
                            h: 22,
                        },
                        label: "Prev",
                        accent: None,
                    });
                    list.push(ControlSpec {
                        id: ControlId::ModeScrollDown,
                        rect: UiRect {
                            x: panel.x + panel.w - 72,
                            y: footer_y,
                            w: 64,
                            h: 22,
                        },
                        label: "Next",
                        accent: None,
                    });
                }
            }
            OpenMenu::Iso => {
                list.push(ControlSpec {
                    id: ControlId::IsoToggle,
                    rect: UiRect {
                        x: panel.x + 8,
                        y: panel.y + 8,
                        w: 136,
                        h: 26,
                    },
                    label: "Isosurface",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::IsoStyle,
                    rect: UiRect {
                        x: panel.x + 150,
                        y: panel.y + 8,
                        w: 94,
                        h: 26,
                    },
                    label: "Translucent",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::IsoSignPos,
                    rect: UiRect {
                        x: panel.x + 56,
                        y: panel.y + 40,
                        w: 54,
                        h: 24,
                    },
                    label: "+",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::IsoSignBoth,
                    rect: UiRect {
                        x: panel.x + 116,
                        y: panel.y + 40,
                        w: 62,
                        h: 24,
                    },
                    label: "+/-",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::IsoSignNeg,
                    rect: UiRect {
                        x: panel.x + 184,
                        y: panel.y + 40,
                        w: 60,
                        h: 24,
                    },
                    label: "-",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::IsoHalf,
                    rect: UiRect {
                        x: panel.x + 42,
                        y: panel.y + 72,
                        w: 36,
                        h: 26,
                    },
                    label: "/2",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::IsoInput,
                    rect: UiRect {
                        x: panel.x + 82,
                        y: panel.y + 72,
                        w: 118,
                        h: 26,
                    },
                    label: "",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::IsoDouble,
                    rect: UiRect {
                        x: panel.x + 204,
                        y: panel.y + 72,
                        w: 40,
                        h: 26,
                    },
                    label: "x2",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::IsoOpacityDec,
                    rect: UiRect {
                        x: panel.x + 82,
                        y: panel.y + 104,
                        w: 36,
                        h: 24,
                    },
                    label: "-",
                    accent: None,
                });
                list.push(ControlSpec {
                    id: ControlId::IsoOpacityInc,
                    rect: UiRect {
                        x: panel.x + 204,
                        y: panel.y + 104,
                        w: 40,
                        h: 24,
                    },
                    label: "+",
                    accent: None,
                });
                for idx in 0..self.iso_presets.len() {
                    let row = (idx / 4) as i32;
                    let col = (idx % 4) as i32;
                    list.push(ControlSpec {
                        id: ControlId::IsoPreset(idx),
                        rect: UiRect {
                            x: panel.x + 8 + col * 60,
                            y: panel.y + 156 + row * 28,
                            w: 56,
                            h: 24,
                        },
                        label: "",
                        accent: None,
                    });
                }
                if self.has_color_cube {
                    list.push(ControlSpec {
                        id: ControlId::IsoColorMap,
                        rect: UiRect {
                            x: panel.x + 8,
                            y: panel.y + 232,
                            w: 132,
                            h: 24,
                        },
                        label: "Map",
                        accent: None,
                    });
                    list.push(ControlSpec {
                        id: ControlId::IsoFlipColor,
                        rect: UiRect {
                            x: panel.x + 146,
                            y: panel.y + 232,
                            w: 98,
                            h: 24,
                        },
                        label: "Flip (-V)",
                        accent: None,
                    });
                }
            }
        }
        list
    }

    fn hit_test(&self, px: f32, py: f32) -> Option<ControlId> {
        for c in self.dropdown_controls() {
            if c.rect.contains(px, py) {
                return Some(c.id);
            }
        }
        if py >= 0.0 && py < TOOLBAR_HEIGHT as f32 {
            for c in self.top_controls() {
                if c.rect.contains(px, py) {
                    return Some(c.id);
                }
            }
        }
        None
    }

    pub fn update_hover(&mut self, mouse: Option<(f32, f32)>) -> bool {
        let next = mouse.and_then(|(x, y)| self.hit_test(x, y));
        if next != self.hovered {
            self.hovered = next;
            true
        } else {
            false
        }
    }

    pub fn release_press(&mut self) -> bool {
        if self.pressed.is_some() {
            self.pressed = None;
            true
        } else {
            false
        }
    }

    fn sync_boundary_texts(&mut self) {
        for k in 0..3 {
            self.bnd_min_texts[k] = format_number(self.boundary.min[k]);
            self.bnd_max_texts[k] = format_number(self.boundary.max[k]);
        }
    }

    fn apply_all_boundary_texts(&mut self) -> bool {
        let mut updated = false;
        for k in 0..3 {
            let lo = self.bnd_min_texts[k]
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite());
            let hi = self.bnd_max_texts[k]
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite());
            if let (Some(lo), Some(hi)) = (lo, hi)
                && lo < hi
                && (hi - lo) <= 20.0
            {
                if self.boundary.min[k] != lo || self.boundary.max[k] != hi {
                    self.boundary.min[k] = lo;
                    self.boundary.max[k] = hi;
                    updated = true;
                }
            }
        }
        self.sync_boundary_texts();
        updated
    }

    pub fn commit_edit(&mut self) -> (bool, Option<ToolbarAction>) {
        let Some(field) = self.editing.take() else {
            return (false, None);
        };
        match field {
            EditField::Angle => {
                if let Ok(val) = self.angle_text.trim().parse::<f32>()
                    && val.is_finite()
                    && (MIN_ANGLE_DEG..=MAX_ANGLE_DEG).contains(&val)
                {
                    self.angle_deg = val;
                }
                self.angle_text = format_number(self.angle_deg);
                (true, None)
            }
            EditField::BndMin(axis) => {
                let mut action = None;
                if let Ok(val) = self.bnd_min_texts[axis].trim().parse::<f32>()
                    && val.is_finite()
                    && val < self.boundary.max[axis]
                    && (self.boundary.max[axis] - val) <= 20.0
                {
                    self.boundary.min[axis] = val;
                    self.boundary_enabled = true;
                    action = Some(ToolbarAction::SetBoundary(Some(self.boundary)));
                }
                self.sync_boundary_texts();
                (true, action)
            }
            EditField::BndMax(axis) => {
                let mut action = None;
                if let Ok(val) = self.bnd_max_texts[axis].trim().parse::<f32>()
                    && val.is_finite()
                    && val > self.boundary.min[axis]
                    && (val - self.boundary.min[axis]) <= 20.0
                {
                    self.boundary.max[axis] = val;
                    self.boundary_enabled = true;
                    action = Some(ToolbarAction::SetBoundary(Some(self.boundary)));
                }
                self.sync_boundary_texts();
                (true, action)
            }
            EditField::IsoValue => {
                let mut action = None;
                if let Ok(val) = self.iso_text.trim().parse::<f32>()
                    && val.is_finite()
                    && val > 0.0
                {
                    self.iso_value = val;
                    action = Some(ToolbarAction::SetIsoValue(val));
                }
                self.iso_text = format_iso_value(self.iso_value);
                (true, action)
            }
        }
    }

    pub fn cancel_edit(&mut self) -> bool {
        let Some(field) = self.editing.take() else {
            return false;
        };
        match field {
            EditField::Angle => self.angle_text = format_number(self.angle_deg),
            EditField::BndMin(_) | EditField::BndMax(_) => self.sync_boundary_texts(),
            EditField::IsoValue => self.iso_text = format_iso_value(self.iso_value),
        }
        true
    }

    /// Handles a left mouse click inside the toolbar or its open dropdown panel.
    pub fn click(&mut self, px: f32, py: f32) -> (bool, Option<ToolbarAction>) {
        let hit = self.hit_test(px, py);
        self.pressed = hit;
        match hit {
            Some(ControlId::MenuDisplay) => {
                let (_, act) = self.commit_edit();
                self.open_menu = if self.open_menu == OpenMenu::Display {
                    OpenMenu::None
                } else {
                    OpenMenu::Display
                };
                (true, act)
            }
            Some(ControlId::MenuBoundary) => {
                let (_, act) = self.commit_edit();
                self.open_menu = if self.open_menu == OpenMenu::Boundary {
                    OpenMenu::None
                } else {
                    OpenMenu::Boundary
                };
                (true, act)
            }
            Some(ControlId::MenuModes) => {
                let (_, act) = self.commit_edit();
                self.open_menu = if self.open_menu == OpenMenu::Modes {
                    OpenMenu::None
                } else {
                    OpenMenu::Modes
                };
                (true, act)
            }
            Some(ControlId::MenuIso) => {
                let (_, act) = self.commit_edit();
                self.open_menu = if self.open_menu == OpenMenu::Iso {
                    OpenMenu::None
                } else {
                    OpenMenu::Iso
                };
                (true, act)
            }
            Some(ControlId::IsoInput) => {
                let (_, act) = if self.editing != Some(EditField::IsoValue) {
                    self.commit_edit()
                } else {
                    (false, None)
                };
                self.editing = Some(EditField::IsoValue);
                (true, act)
            }
            Some(ControlId::AngleInput) => {
                let (_, act) = if self.editing != Some(EditField::Angle) {
                    self.commit_edit()
                } else {
                    (false, None)
                };
                self.open_menu = OpenMenu::None;
                self.editing = Some(EditField::Angle);
                (true, act)
            }
            Some(ControlId::BndMin(axis)) => {
                let target = EditField::BndMin(axis);
                let (_, act) = if self.editing != Some(target) {
                    self.commit_edit()
                } else {
                    (false, None)
                };
                self.editing = Some(target);
                (true, act)
            }
            Some(ControlId::BndMax(axis)) => {
                let target = EditField::BndMax(axis);
                let (_, act) = if self.editing != Some(target) {
                    self.commit_edit()
                } else {
                    (false, None)
                };
                self.editing = Some(target);
                (true, act)
            }
            Some(id) => {
                let (_, pending_act) = self.commit_edit();
                let deg = self.angle_deg;
                let action = match id {
                    ControlId::AlignX => {
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::AlignAxis(0))
                    }
                    ControlId::AlignY => {
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::AlignAxis(1))
                    }
                    ControlId::AlignZ => {
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::AlignAxis(2))
                    }
                    ControlId::RotXNeg => {
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::StepRotate { axis: 0, degrees: -deg })
                    }
                    ControlId::RotXPos => {
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::StepRotate { axis: 0, degrees: deg })
                    }
                    ControlId::RotYNeg => {
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::StepRotate { axis: 1, degrees: -deg })
                    }
                    ControlId::RotYPos => {
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::StepRotate { axis: 1, degrees: deg })
                    }
                    ControlId::RotZNeg => {
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::StepRotate { axis: 2, degrees: -deg })
                    }
                    ControlId::RotZPos => {
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::StepRotate { axis: 2, degrees: deg })
                    }
                    ControlId::ModePrev => Some(ToolbarAction::StepMode(-1)),
                    ControlId::ModeNext => Some(ToolbarAction::StepMode(1)),
                    ControlId::ModePlay => Some(ToolbarAction::TogglePlay),
                    ControlId::ModeArrows => Some(ToolbarAction::ToggleArrows),
                    ControlId::ModeFocus => Some(ToolbarAction::FocusMoving),
                    ControlId::ModeAmpDec => Some(ToolbarAction::ScaleAmplitude(0.85)),
                    ControlId::ModeAmpInc => Some(ToolbarAction::ScaleAmplitude(1.0 / 0.85)),
                    ControlId::ModeItem(idx) => Some(ToolbarAction::SelectMode(idx)),
                    ControlId::ModeScrollUp => {
                        self.mode_scroll = self.mode_scroll.saturating_sub(1);
                        pending_act
                    }
                    ControlId::ModeScrollDown => {
                        self.mode_scroll = (self.mode_scroll + 1).min(self.max_mode_scroll());
                        pending_act
                    }
                    ControlId::ItemCell => {
                        if self.has_cell {
                            Some(ToolbarAction::ToggleCell)
                        } else {
                            pending_act
                        }
                    }
                    ControlId::ItemShowFixed => Some(ToolbarAction::ToggleShowFixed),
                    ControlId::ItemMarkFixed => Some(ToolbarAction::ToggleMarkFixed),
                    ControlId::ItemStyle => Some(ToolbarAction::CycleDisplayMode),
                    ControlId::ItemTheme => Some(ToolbarAction::ToggleTheme),
                    ControlId::ItemFit => {
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::ResetView)
                    }
                    ControlId::ItemArrows => Some(ToolbarAction::ToggleArrows),
                    ControlId::ItemSpins => Some(ToolbarAction::ToggleSpins),
                    ControlId::ItemExportPng | ControlId::ItemExportPngTransparent => {
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::ExportPng {
                            transparent: id == ControlId::ItemExportPngTransparent,
                        })
                    }
                    ControlId::BndEnable => {
                        self.boundary_enabled = !self.boundary_enabled;
                        Some(ToolbarAction::SetBoundary(self.active_boundary()))
                    }
                    ControlId::BndApply => {
                        let _ = self.apply_all_boundary_texts();
                        self.boundary_enabled = true;
                        self.open_menu = OpenMenu::None;
                        Some(ToolbarAction::SetBoundary(Some(self.boundary)))
                    }
                    ControlId::BndReset => {
                        self.boundary = Boundary {
                            min: [0.0, 0.0, 0.0],
                            max: [1.0, 1.0, 1.0],
                        };
                        self.boundary_enabled = true;
                        self.sync_boundary_texts();
                        Some(ToolbarAction::SetBoundary(Some(self.boundary)))
                    }
                    ControlId::IsoToggle => Some(ToolbarAction::ToggleIso),
                    ControlId::IsoStyle => Some(ToolbarAction::CycleIsoStyle),
                    ControlId::IsoSignPos => Some(ToolbarAction::SetIsoSign(IsoSign::Positive)),
                    ControlId::IsoSignBoth => Some(ToolbarAction::SetIsoSign(IsoSign::Both)),
                    ControlId::IsoSignNeg => Some(ToolbarAction::SetIsoSign(IsoSign::Negative)),
                    ControlId::IsoHalf => Some(ToolbarAction::ScaleIsoValue(0.5)),
                    ControlId::IsoDouble => Some(ToolbarAction::ScaleIsoValue(2.0)),
                    ControlId::IsoOpacityDec => Some(ToolbarAction::AdjustIsoOpacity(-0.10)),
                    ControlId::IsoOpacityInc => Some(ToolbarAction::AdjustIsoOpacity(0.10)),
                    ControlId::IsoColorMap => Some(ToolbarAction::CycleColorMap),
                    ControlId::IsoFlipColor => Some(ToolbarAction::ToggleFlipColorSign),
                    ControlId::IsoPreset(idx) => {
                        if let Some(&val) = self.iso_presets.get(idx) {
                            self.iso_value = val;
                            self.iso_text = format_iso_value(val);
                            Some(ToolbarAction::SetIsoValue(val))
                        } else {
                            pending_act
                        }
                    }
                    _ => pending_act,
                };
                (true, action)
            }
            None => {
                // Click on empty background of open panel commits edit; click on empty top bar closes menus.
                if let Some(panel) = self.dropdown_panel_rect()
                    && panel.contains(px, py)
                {
                    return self.commit_edit();
                }
                self.close_menus()
            }
        }
    }

    pub fn handle_keys(&mut self, keys: &[Key]) -> (bool, Option<ToolbarAction>) {
        let Some(field) = self.editing else {
            return (false, None);
        };
        let allow_negative = matches!(field, EditField::BndMin(_) | EditField::BndMax(_));
        let is_iso = field == EditField::IsoValue;
        let max_chars = if is_iso {
            MAX_ISO_INPUT_CHARS
        } else {
            MAX_INPUT_CHARS
        };
        let mut changed = false;
        let mut action = None;
        for &key in keys {
            match key {
                Key::Enter | Key::NumPadEnter => {
                    let (d, a) = self.commit_edit();
                    changed |= d;
                    if a.is_some() {
                        action = a;
                    }
                    break;
                }
                Key::Escape => {
                    changed |= self.cancel_edit();
                    break;
                }
                Key::Backspace | Key::Delete => {
                    if self.active_text_mut(field).pop().is_some() {
                        changed = true;
                    }
                }
                Key::Minus | Key::NumPadMinus => {
                    let buf = self.active_text_mut(field);
                    if allow_negative && buf.is_empty() {
                        buf.push('-');
                        changed = true;
                    } else if is_iso && buf.ends_with('e') && buf.len() < max_chars {
                        buf.push('-');
                        changed = true;
                    }
                }
                Key::E if is_iso => {
                    let buf = self.active_text_mut(field);
                    if !buf.is_empty() && !buf.contains('e') && buf.len() < max_chars {
                        buf.push('e');
                        changed = true;
                    }
                }
                Key::Period | Key::NumPadDot => {
                    let buf = self.active_text_mut(field);
                    if !buf.contains('.') && !buf.contains('e') && buf.len() < max_chars {
                        if buf.is_empty() || buf == "-" {
                            buf.push('0');
                        }
                        buf.push('.');
                        changed = true;
                    }
                }
                other => {
                    if let Some(digit) = key_to_digit(other) {
                        let buf = self.active_text_mut(field);
                        if buf.len() < max_chars {
                            buf.push(digit);
                            changed = true;
                        }
                    }
                }
            }
        }
        (changed, action)
    }

    fn active_text_mut(&mut self, field: EditField) -> &mut String {
        match field {
            EditField::Angle => &mut self.angle_text,
            EditField::BndMin(axis) => &mut self.bnd_min_texts[axis],
            EditField::BndMax(axis) => &mut self.bnd_max_texts[axis],
            EditField::IsoValue => &mut self.iso_text,
        }
    }

    pub fn draw(&self, canvas: &mut Canvas, state: DisplayMenuState<'_>) {
        let theme = state.theme;
        let w = canvas.width() as i32;
        let h = (TOOLBAR_HEIGHT as i32).min(canvas.height() as i32);
        if w <= 0 || h <= 0 {
            return;
        }

        let (
            bar_bg,
            panel_bg,
            border,
            text_col,
            muted_col,
            btn_bg,
            btn_hover,
            btn_press,
            btn_active,
            input_bg,
            focus_col,
            imag_col,
        ) = match theme {
            Theme::Light => (
                0xf1f4f8_u32,
                0xffffff_u32,
                0xcfd7e0_u32,
                0x1f2937_u32,
                0x526071_u32,
                0xffffff_u32,
                0xe6eef8_u32,
                0xd5e3f5_u32,
                0xdcebfa_u32,
                0xffffff_u32,
                0x2471a3_u32,
                0xc2185b_u32,
            ),
            Theme::Dark => (
                0x1f2a3a_u32,
                0x233044_u32,
                0x36465d_u32,
                0xe6edf5_u32,
                0x9fb0c5_u32,
                0x28364a_u32,
                0x334660_u32,
                0x3e5676_u32,
                0x2d4e70_u32,
                0x141d28_u32,
                0x4dabf7_u32,
                0xff5c8d_u32,
            ),
        };

        canvas.fill_rect(0, 0, w, h, bar_bg);
        canvas.fill_rect(0, h - 1, w, 1, border);

        let base_x = self.base_x();
        canvas.fill_rect(base_x - 10, 9, 1, 26, border);
        draw_text(canvas, base_x, 18, "VIEW", muted_col, 1);
        canvas.fill_rect(base_x + 156, 9, 1, 26, border);
        draw_text(canvas, base_x + 166, 18, "ROT", muted_col, 1);
        canvas.fill_rect(base_x + 494, 9, 1, 26, border);
        draw_text(canvas, base_x + 504, 18, "ANG", muted_col, 1);
        if self.has_modes() || self.has_cube {
            canvas.fill_rect(base_x + 644, 9, 1, 26, border);
        }

        for ctrl in self.top_controls() {
            let r = ctrl.rect;
            if ctrl.id == ControlId::AngleInput {
                self.draw_input_box(
                    canvas,
                    r,
                    &self.angle_text,
                    self.editing == Some(EditField::Angle),
                    input_bg,
                    border,
                    focus_col,
                    text_col,
                );
                draw_text(canvas, r.x + r.w + 6, r.y + 10, "\u{00B0}", muted_col, 2);
                continue;
            }

            let is_pressed = self.pressed == Some(ctrl.id);
            let is_hovered = self.hovered == Some(ctrl.id);
            let is_open = (ctrl.id == ControlId::MenuDisplay
                && self.open_menu == OpenMenu::Display)
                || (ctrl.id == ControlId::MenuBoundary && self.open_menu == OpenMenu::Boundary)
                || (ctrl.id == ControlId::MenuModes && self.open_menu == OpenMenu::Modes)
                || (ctrl.id == ControlId::MenuIso && self.open_menu == OpenMenu::Iso);
            let iso_visible = state.iso.is_some_and(|s| s.visible);
            let is_active = is_open
                || (ctrl.id == ControlId::MenuBoundary && self.boundary_enabled)
                || (ctrl.id == ControlId::MenuModes && state.playing)
                || (ctrl.id == ControlId::MenuIso && iso_visible);
            let fill = if is_pressed {
                btn_press
            } else if is_active {
                btn_active
            } else if is_hovered {
                btn_hover
            } else {
                btn_bg
            };
            let b_col = if is_active { focus_col } else { border };
            canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
            canvas.stroke_rect(r.x, r.y, r.w, r.h, b_col);

            if matches!(
                ctrl.id,
                ControlId::MenuDisplay
                    | ControlId::MenuBoundary
                    | ControlId::MenuModes
                    | ControlId::MenuIso
            ) {
                let text = if ctrl.id == ControlId::MenuBoundary && self.boundary_enabled {
                    "Boundary*"
                } else if ctrl.id == ControlId::MenuModes && state.playing {
                    "Modes*"
                } else if ctrl.id == ControlId::MenuIso && iso_visible {
                    "Iso*"
                } else {
                    ctrl.label
                };
                let label_col = if is_active { focus_col } else { text_col };
                let tx = r.x + 8;
                let ty = r.y + (r.h - 7) / 2;
                draw_text(canvas, tx, ty, text, label_col, 1);
                draw_caret_down(canvas, r.x + r.w - 13, r.y + 12, label_col);
                continue;
            }

            let label_col = if let Some(axis) = ctrl.accent {
                let c = theme.axis_color(axis);
                canvas.fill_rect(r.x + 1, r.y + r.h - 3, r.w - 2, 2, c);
                if matches!(
                    ctrl.id,
                    ControlId::AlignX | ControlId::AlignY | ControlId::AlignZ
                ) {
                    c
                } else {
                    text_col
                }
            } else {
                text_col
            };

            let scale = if ctrl.label.len() >= 3 { 1 } else { 2 };
            let tw = text_width(ctrl.label, scale);
            let th = 7 * scale;
            draw_text(
                canvas,
                r.x + (r.w - tw) / 2,
                r.y + (r.h - th) / 2,
                ctrl.label,
                label_col,
                scale,
            );
        }

        // Draw open dropdown panel on top of the 3D canvas
        if let Some(panel) = self.dropdown_panel_rect() {
            canvas.fill_rect(panel.x, panel.y, panel.w, panel.h, panel_bg);
            canvas.stroke_rect(panel.x, panel.y, panel.w, panel.h, border);

            match self.open_menu {
                OpenMenu::None => {}
                OpenMenu::Display => {
                    for ctrl in self.dropdown_controls() {
                        let r = ctrl.rect;
                        let is_hovered = self.hovered == Some(ctrl.id);
                        let is_pressed = self.pressed == Some(ctrl.id);
                        if is_pressed {
                            canvas.fill_rect(r.x, r.y, r.w, r.h, btn_press);
                        } else if is_hovered {
                            canvas.fill_rect(r.x, r.y, r.w, r.h, btn_hover);
                        }
                        let (left_text, shortcut, enabled) = match ctrl.id {
                            ControlId::ItemCell => (
                                if !self.has_cell {
                                    "[-] Cell box (none)".to_string()
                                } else if state.show_cell {
                                    "[x] Cell box".to_string()
                                } else {
                                    "[ ] Cell box".to_string()
                                },
                                "U",
                                self.has_cell,
                            ),
                            ControlId::ItemShowFixed => (
                                if state.show_fixed {
                                    "[x] Show fixed atoms".to_string()
                                } else {
                                    "[ ] Show fixed atoms".to_string()
                                },
                                "H",
                                true,
                            ),
                            ControlId::ItemMarkFixed => (
                                if state.mark_fixed {
                                    "[x] Mark fixed atoms (\u{00D7})".to_string()
                                } else {
                                    "[ ] Mark fixed atoms (\u{00D7})".to_string()
                                },
                                "F",
                                true,
                            ),
                            ControlId::ItemStyle => {
                                (format!("Style: {}", state.mode.label()), "B", true)
                            }
                            ControlId::ItemTheme => {
                                (format!("Theme: {}", state.theme.label()), "T", true)
                            }
                            ControlId::ItemFit => ("Fit view".to_string(), "R", true),
                            ControlId::ItemArrows => (
                                if state.arrows_on {
                                    "[x] Mode arrows".to_string()
                                } else {
                                    "[ ] Mode arrows".to_string()
                                },
                                "A",
                                true,
                            ),
                            ControlId::ItemSpins => (
                                if state.spins_on {
                                    "[x] Spin arrows".to_string()
                                } else {
                                    "[ ] Spin arrows".to_string()
                                },
                                "S",
                                true,
                            ),
                            ControlId::ItemExportPng => ("Export PNG".into(), "P", true),
                            ControlId::ItemExportPngTransparent => ("Export PNG (alpha)".into(), "S+P", true),
                            _ => (String::new(), "", false),
                        };
                        let col = if enabled { text_col } else { muted_col };
                        let ty = r.y + (r.h - 7) / 2;
                        draw_text(canvas, r.x + 8, ty, &left_text, col, 1);
                        let sw = text_width(shortcut, 1);
                        draw_text(canvas, r.x + r.w - sw - 8, ty, shortcut, muted_col, 1);
                    }
                }
                OpenMenu::Boundary => {
                    for axis in 0..3usize {
                        let row_y = panel.y + 42 + axis as i32 * 32;
                        let axis_name = match axis {
                            0 => "X",
                            1 => "Y",
                            _ => "Z",
                        };
                        draw_text(
                            canvas,
                            panel.x + 12,
                            row_y + 6,
                            axis_name,
                            theme.axis_color(axis),
                            2,
                        );
                        draw_text(canvas, panel.x + 131, row_y + 10, "..", muted_col, 1);
                    }
                    for ctrl in self.dropdown_controls() {
                        let r = ctrl.rect;
                        match ctrl.id {
                            ControlId::BndEnable => {
                                let is_hovered = self.hovered == Some(ctrl.id);
                                if is_hovered {
                                    canvas.fill_rect(r.x, r.y, r.w, r.h, btn_hover);
                                }
                                let txt = if self.boundary_enabled {
                                    "[x] Enable periodic boundary"
                                } else {
                                    "[ ] Enable periodic boundary"
                                };
                                draw_text(
                                    canvas,
                                    r.x + 6,
                                    r.y + (r.h - 7) / 2,
                                    txt,
                                    if self.boundary_enabled { focus_col } else { text_col },
                                    1,
                                );
                            }
                            ControlId::BndMin(axis) => {
                                self.draw_input_box(
                                    canvas,
                                    r,
                                    &self.bnd_min_texts[axis],
                                    self.editing == Some(EditField::BndMin(axis)),
                                    input_bg,
                                    border,
                                    focus_col,
                                    text_col,
                                );
                            }
                            ControlId::BndMax(axis) => {
                                self.draw_input_box(
                                    canvas,
                                    r,
                                    &self.bnd_max_texts[axis],
                                    self.editing == Some(EditField::BndMax(axis)),
                                    input_bg,
                                    border,
                                    focus_col,
                                    text_col,
                                );
                            }
                            ControlId::BndApply | ControlId::BndReset => {
                                let is_pressed = self.pressed == Some(ctrl.id);
                                let is_hovered = self.hovered == Some(ctrl.id);
                                let fill = if is_pressed {
                                    btn_press
                                } else if is_hovered {
                                    btn_hover
                                } else if ctrl.id == ControlId::BndApply {
                                    btn_active
                                } else {
                                    btn_bg
                                };
                                let b_col = if ctrl.id == ControlId::BndApply {
                                    focus_col
                                } else {
                                    border
                                };
                                canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
                                canvas.stroke_rect(r.x, r.y, r.w, r.h, b_col);
                                let tw = text_width(ctrl.label, 1);
                                draw_text(
                                    canvas,
                                    r.x + (r.w - tw) / 2,
                                    r.y + (r.h - 7) / 2,
                                    ctrl.label,
                                    if ctrl.id == ControlId::BndApply {
                                        focus_col
                                    } else {
                                        text_col
                                    },
                                    1,
                                );
                            }
                            _ => {}
                        }
                    }
                }
                OpenMenu::Modes => {
                    draw_text(canvas, panel.x + 12, panel.y + 49, "Amp", muted_col, 1);
                    let amp_txt = format!("{:.1}x", state.amplitude);
                    let amp_w = text_width(&amp_txt, 1);
                    draw_text(
                        canvas,
                        panel.x + 92 + (60 - amp_w) / 2,
                        panel.y + 49,
                        &amp_txt,
                        text_col,
                        1,
                    );
                    draw_text(canvas, panel.x + 196, panel.y + 49, "[ ]", muted_col, 1);
                    canvas.fill_rect(panel.x + 6, panel.y + 70, panel.w - 12, 1, border);

                    for ctrl in self.dropdown_controls() {
                        let r = ctrl.rect;
                        let is_hovered = self.hovered == Some(ctrl.id);
                        let is_pressed = self.pressed == Some(ctrl.id);
                        match ctrl.id {
                            ControlId::ModePlay | ControlId::ModeArrows | ControlId::ModeFocus => {
                                let active = (ctrl.id == ControlId::ModePlay && state.playing)
                                    || (ctrl.id == ControlId::ModeArrows && state.arrows_on);
                                let fill = if is_pressed {
                                    btn_press
                                } else if active {
                                    btn_active
                                } else if is_hovered {
                                    btn_hover
                                } else {
                                    btn_bg
                                };
                                let b_col = if active { focus_col } else { border };
                                canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
                                canvas.stroke_rect(r.x, r.y, r.w, r.h, b_col);
                                let label = if ctrl.id == ControlId::ModePlay {
                                    if state.playing { "Pause" } else { "Play" }
                                } else {
                                    ctrl.label
                                };
                                let col = if active { focus_col } else { text_col };
                                let tw = text_width(label, 1);
                                draw_text(
                                    canvas,
                                    r.x + (r.w - tw) / 2,
                                    r.y + (r.h - 7) / 2,
                                    label,
                                    col,
                                    1,
                                );
                            }
                            ControlId::ModeAmpDec | ControlId::ModeAmpInc => {
                                let fill = if is_pressed {
                                    btn_press
                                } else if is_hovered {
                                    btn_hover
                                } else {
                                    btn_bg
                                };
                                canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
                                canvas.stroke_rect(r.x, r.y, r.w, r.h, border);
                                let tw = text_width(ctrl.label, 2);
                                draw_text(
                                    canvas,
                                    r.x + (r.w - tw) / 2,
                                    r.y + (r.h - 14) / 2,
                                    ctrl.label,
                                    text_col,
                                    2,
                                );
                            }
                            ControlId::ModeItem(idx) => {
                                let Some(mode) = state.modes.get(idx) else {
                                    continue;
                                };
                                let is_selected = idx == state.mode_idx;
                                if is_pressed {
                                    canvas.fill_rect(r.x, r.y, r.w, r.h, btn_press);
                                } else if is_selected {
                                    canvas.fill_rect(r.x, r.y, r.w, r.h, btn_active);
                                } else if is_hovered {
                                    canvas.fill_rect(r.x, r.y, r.w, r.h, btn_hover);
                                }
                                if is_selected {
                                    canvas.fill_rect(r.x, r.y, 3, r.h, focus_col);
                                }
                                let is_imag = !mode.synthetic && mode.frequency_cm_1 < 0.0;
                                let label = format!(
                                    "#{:<3} {:>7.1} cm^-1",
                                    mode.mode_id, mode.frequency_cm_1
                                );
                                let col = if is_imag {
                                    imag_col
                                } else if is_selected {
                                    focus_col
                                } else {
                                    text_col
                                };
                                let ty = r.y + (r.h - 7) / 2;
                                draw_text(canvas, r.x + 8, ty, &label, col, 1);
                                if mode.synthetic {
                                    let sw = text_width("SYNTH", 1);
                                    draw_text(
                                        canvas,
                                        r.x + r.w - sw - 6,
                                        ty,
                                        "SYNTH",
                                        muted_col,
                                        1,
                                    );
                                } else if is_imag {
                                    let sw = text_width("IMAG", 1);
                                    draw_text(
                                        canvas,
                                        r.x + r.w - sw - 6,
                                        ty,
                                        "IMAG",
                                        imag_col,
                                        1,
                                    );
                                }
                            }
                            ControlId::ModeScrollUp | ControlId::ModeScrollDown => {
                                let enabled = if ctrl.id == ControlId::ModeScrollUp {
                                    self.mode_scroll > 0
                                } else {
                                    self.mode_scroll < self.max_mode_scroll()
                                };
                                let fill = if !enabled {
                                    panel_bg
                                } else if is_pressed {
                                    btn_press
                                } else if is_hovered {
                                    btn_hover
                                } else {
                                    btn_bg
                                };
                                canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
                                canvas.stroke_rect(r.x, r.y, r.w, r.h, border);
                                let col = if enabled { text_col } else { muted_col };
                                let tw = text_width(ctrl.label, 1);
                                draw_text(
                                    canvas,
                                    r.x + (r.w - tw) / 2,
                                    r.y + (r.h - 7) / 2,
                                    ctrl.label,
                                    col,
                                    1,
                                );
                            }
                            _ => {}
                        }
                    }
                    if self.mode_count > MAX_VISIBLE_MODES {
                        let visible = self.mode_count.min(MAX_VISIBLE_MODES);
                        let start = self.mode_scroll.min(self.max_mode_scroll());
                        let end = (start + visible).min(self.mode_count);
                        let page = format!("{}-{}/{}", start + 1, end, self.mode_count);
                        let pw = text_width(&page, 1);
                        let footer_y = panel.y + 75 + visible as i32 * MODE_ROW_HEIGHT + 4;
                        draw_text(
                            canvas,
                            panel.x + (panel.w - pw) / 2,
                            footer_y + 7,
                            &page,
                            muted_col,
                            1,
                        );
                    }
                }
                OpenMenu::Iso => {
                    let iso = state.iso.unwrap_or(IsoSettings {
                        visible: false,
                        value: self.iso_value,
                        sign: IsoSign::Both,
                        style: IsoStyle::Smooth,
                        opacity: DEFAULT_ISO_OPACITY,
                        flip_color_sign: false,
                        colormap: ColorMap::Rainbow,
                        color_range: ColorRange::Auto,
                        palette: IsoPalette::Vesta,
                    });
                    let abs_max = state
                        .cube_range
                        .map(|(lo, hi)| lo.abs().max(hi.abs()))
                        .unwrap_or(f32::INFINITY);

                    draw_text(canvas, panel.x + 12, panel.y + 49, "Sign", muted_col, 1);
                    draw_text(canvas, panel.x + 12, panel.y + 81, "Iso", muted_col, 1);
                    draw_text(canvas, panel.x + 12, panel.y + 112, "Opacity", muted_col, 1);
                    let op_txt = format!("{}%", (iso.opacity * 100.0).round() as i32);
                    let op_w = text_width(&op_txt, 1);
                    draw_text(
                        canvas,
                        panel.x + 120 + (82 - op_w) / 2,
                        panel.y + 112,
                        &op_txt,
                        if iso.style == IsoStyle::Smooth {
                            text_col
                        } else {
                            muted_col
                        },
                        1,
                    );
                    canvas.fill_rect(panel.x + 6, panel.y + 135, panel.w - 12, 1, border);
                    draw_text(canvas, panel.x + 10, panel.y + 142, "Presets", muted_col, 1);

                    let pos_col = match theme {
                        Theme::Light => 0xb47b00_u32,
                        Theme::Dark => 0xffe838_u32,
                    };
                    let neg_col = match theme {
                        Theme::Light => 0x0088b5_u32,
                        Theme::Dark => 0x38e2ff_u32,
                    };

                    for ctrl in self.dropdown_controls() {
                        let r = ctrl.rect;
                        let is_hovered = self.hovered == Some(ctrl.id);
                        let is_pressed = self.pressed == Some(ctrl.id);
                        match ctrl.id {
                            ControlId::IsoToggle => {
                                let fill = if is_pressed {
                                    btn_press
                                } else if iso.visible {
                                    btn_active
                                } else if is_hovered {
                                    btn_hover
                                } else {
                                    btn_bg
                                };
                                canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
                                canvas.stroke_rect(
                                    r.x,
                                    r.y,
                                    r.w,
                                    r.h,
                                    if iso.visible { focus_col } else { border },
                                );
                                let txt = if iso.visible {
                                    "[x] Isosurface"
                                } else {
                                    "[ ] Isosurface"
                                };
                                draw_text(
                                    canvas,
                                    r.x + 8,
                                    r.y + (r.h - 7) / 2,
                                    txt,
                                    if iso.visible { focus_col } else { text_col },
                                    1,
                                );
                            }
                            ControlId::IsoStyle => {
                                let fill = if is_pressed {
                                    btn_press
                                } else if is_hovered {
                                    btn_hover
                                } else {
                                    btn_bg
                                };
                                canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
                                canvas.stroke_rect(r.x, r.y, r.w, r.h, border);
                                let txt = iso.style.label();
                                let tw = text_width(txt, 1);
                                draw_text(
                                    canvas,
                                    r.x + (r.w - tw) / 2,
                                    r.y + (r.h - 7) / 2,
                                    txt,
                                    text_col,
                                    1,
                                );
                            }
                            ControlId::IsoSignPos
                            | ControlId::IsoSignBoth
                            | ControlId::IsoSignNeg => {
                                let active = match ctrl.id {
                                    ControlId::IsoSignPos => iso.sign == IsoSign::Positive,
                                    ControlId::IsoSignBoth => iso.sign == IsoSign::Both,
                                    ControlId::IsoSignNeg => iso.sign == IsoSign::Negative,
                                    _ => false,
                                };
                                let fill = if is_pressed {
                                    btn_press
                                } else if active {
                                    btn_active
                                } else if is_hovered {
                                    btn_hover
                                } else {
                                    btn_bg
                                };
                                let accent = match ctrl.id {
                                    ControlId::IsoSignPos => pos_col,
                                    ControlId::IsoSignNeg => neg_col,
                                    _ => focus_col,
                                };
                                canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
                                canvas.stroke_rect(
                                    r.x,
                                    r.y,
                                    r.w,
                                    r.h,
                                    if active { accent } else { border },
                                );
                                let tw = text_width(ctrl.label, 1);
                                draw_text(
                                    canvas,
                                    r.x + (r.w - tw) / 2,
                                    r.y + (r.h - 7) / 2,
                                    ctrl.label,
                                    if active { accent } else { text_col },
                                    1,
                                );
                            }
                            ControlId::IsoHalf
                            | ControlId::IsoDouble
                            | ControlId::IsoOpacityDec
                            | ControlId::IsoOpacityInc => {
                                let fill = if is_pressed {
                                    btn_press
                                } else if is_hovered {
                                    btn_hover
                                } else {
                                    btn_bg
                                };
                                canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
                                canvas.stroke_rect(r.x, r.y, r.w, r.h, border);
                                let tw = text_width(ctrl.label, 1);
                                draw_text(
                                    canvas,
                                    r.x + (r.w - tw) / 2,
                                    r.y + (r.h - 7) / 2,
                                    ctrl.label,
                                    text_col,
                                    1,
                                );
                            }
                            ControlId::IsoInput => {
                                self.draw_input_box(
                                    canvas,
                                    r,
                                    &self.iso_text,
                                    self.editing == Some(EditField::IsoValue),
                                    input_bg,
                                    border,
                                    focus_col,
                                    text_col,
                                );
                            }
                            ControlId::IsoPreset(idx) => {
                                let Some(&val) = self.iso_presets.get(idx) else {
                                    continue;
                                };
                                let in_range = val <= abs_max;
                                let is_selected = (iso.value - val).abs() <= val * 0.02;
                                let fill = if is_pressed {
                                    btn_press
                                } else if is_selected {
                                    btn_active
                                } else if is_hovered {
                                    btn_hover
                                } else {
                                    btn_bg
                                };
                                canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
                                canvas.stroke_rect(
                                    r.x,
                                    r.y,
                                    r.w,
                                    r.h,
                                    if is_selected { focus_col } else { border },
                                );
                                let txt = format_iso_value(val);
                                let tw = text_width(&txt, 1);
                                let col = if is_selected {
                                    focus_col
                                } else if in_range {
                                    text_col
                                } else {
                                    muted_col
                                };
                                draw_text(
                                    canvas,
                                    r.x + (r.w - tw) / 2,
                                    r.y + (r.h - 7) / 2,
                                    &txt,
                                    col,
                                    1,
                                );
                            }
                            ControlId::IsoColorMap => {
                                let fill = if is_pressed {
                                    btn_press
                                } else if is_hovered {
                                    btn_hover
                                } else {
                                    btn_bg
                                };
                                canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
                                canvas.stroke_rect(r.x, r.y, r.w, r.h, border);
                                let txt = format!("Map: {}", iso.colormap.label());
                                draw_text(
                                    canvas,
                                    r.x + 8,
                                    r.y + (r.h - 7) / 2,
                                    &txt,
                                    text_col,
                                    1,
                                );
                            }
                            ControlId::IsoFlipColor => {
                                let fill = if is_pressed {
                                    btn_press
                                } else if iso.flip_color_sign {
                                    btn_active
                                } else if is_hovered {
                                    btn_hover
                                } else {
                                    btn_bg
                                };
                                canvas.fill_rect(r.x, r.y, r.w, r.h, fill);
                                canvas.stroke_rect(
                                    r.x,
                                    r.y,
                                    r.w,
                                    r.h,
                                    if iso.flip_color_sign { focus_col } else { border },
                                );
                                let txt = if iso.flip_color_sign {
                                    "[x] Flip (-V)"
                                } else {
                                    "[ ] Flip (-V)"
                                };
                                draw_text(
                                    canvas,
                                    r.x + 6,
                                    r.y + (r.h - 7) / 2,
                                    txt,
                                    if iso.flip_color_sign { focus_col } else { text_col },
                                    1,
                                );
                            }
                            _ => {}
                        }
                    }

                    if let Some((lo, hi)) = state.cube_range {
                        let range_txt = format!(
                            "Range: [{}, {}]",
                            format_signed_compact(lo),
                            format_signed_compact(hi)
                        );
                        draw_text(canvas, panel.x + 10, panel.y + 216, &range_txt, muted_col, 1);
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_input_box(
        &self,
        canvas: &mut Canvas,
        r: UiRect,
        text: &str,
        focused: bool,
        bg: u32,
        border: u32,
        focus_col: u32,
        text_col: u32,
    ) {
        let b_col = if focused { focus_col } else { border };
        canvas.fill_rect(r.x, r.y, r.w, r.h, bg);
        canvas.stroke_rect(r.x, r.y, r.w, r.h, b_col);
        if focused {
            canvas.stroke_rect(r.x + 1, r.y + 1, r.w - 2, r.h - 2, focus_col);
        }
        let scale = if text.len() > 5 { 1 } else { 2 };
        let th = 7 * scale;
        let text_x = r.x + 6;
        let text_y = r.y + (r.h - th) / 2;
        draw_text(canvas, text_x, text_y, text, text_col, scale);
        if focused {
            let cursor_x = text_x + text_width(text, scale) + 2;
            if cursor_x < r.x + r.w - 4 {
                canvas.fill_rect(cursor_x, r.y + 6, 2, r.h - 12, focus_col);
            }
        }
    }
}

fn draw_caret_down(canvas: &mut Canvas, x: i32, y: i32, color: u32) {
    canvas.fill_rect(x, y, 7, 1, color);
    canvas.fill_rect(x + 1, y + 1, 5, 1, color);
    canvas.fill_rect(x + 2, y + 2, 3, 1, color);
    canvas.fill_rect(x + 3, y + 3, 1, 1, color);
}

fn format_number(val: f32) -> String {
    let rounded = (val * 100.0).round() / 100.0;
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    if (rounded - rounded.round()).abs() < 1e-4 {
        format!("{}", rounded.round() as i32)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn format_signed_compact(val: f32) -> String {
    if !val.is_finite() || val.abs() < 1e-12 {
        return "0".to_string();
    }
    let sign = if val < 0.0 { "-" } else { "" };
    format!("{sign}{}", format_iso_value(val.abs()))
}

fn key_to_digit(key: Key) -> Option<char> {
    match key {
        Key::Key0 | Key::NumPad0 => Some('0'),
        Key::Key1 | Key::NumPad1 => Some('1'),
        Key::Key2 | Key::NumPad2 => Some('2'),
        Key::Key3 | Key::NumPad3 => Some('3'),
        Key::Key4 | Key::NumPad4 => Some('4'),
        Key::Key5 | Key::NumPad5 => Some('5'),
        Key::Key6 | Key::NumPad6 => Some('6'),
        Key::Key7 | Key::NumPad7 => Some('7'),
        Key::Key8 | Key::NumPad8 => Some('8'),
        Key::Key9 | Key::NumPad9 => Some('9'),
        _ => None,
    }
}
