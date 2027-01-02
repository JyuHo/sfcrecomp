//! Couleurs de l'interface : un thème sombre et un thème clair.

pub(super) type Rgb = (u8, u8, u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum ThemeMode {
    #[default]
    Dark,
    Light,
}

impl ThemeMode {
    pub(super) fn from_config(v: &str) -> Option<Self> {
        match v {
            "sombre" => Some(Self::Dark),
            "clair" => Some(Self::Light),
            _ => None,
        }
    }

    pub(super) fn config_value(self) -> &'static str {
        match self {
            Self::Dark => "sombre",
            Self::Light => "clair",
        }
    }

    pub(super) fn other(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub(super) fn colors(self) -> &'static Theme {
        match self {
            Self::Dark => &DARK,
            Self::Light => &LIGHT,
        }
    }
}

/// Une couleur de signal : texte et fond associé.
#[derive(Debug, Clone, Copy)]
pub(super) struct Tone {
    pub(super) fg: Rgb,
    pub(super) bg: Rgb,
}

#[derive(Debug)]
pub(super) struct Theme {
    pub(super) background: Rgb,
    pub(super) panel: Rgb,
    pub(super) raised: Rgb,
    pub(super) line: Rgb,
    pub(super) text: Rgb,
    pub(super) muted: Rgb,
    /// Seul accent : sélection et action principale.
    pub(super) accent: Rgb,
    pub(super) on_accent: Rgb,
    pub(super) good: Tone,
    pub(super) bad: Tone,
}

static DARK: Theme = Theme {
    background: (23, 25, 30),
    panel: (31, 34, 40),
    raised: (43, 47, 56),
    line: (68, 74, 86),
    text: (243, 244, 246),
    muted: (176, 182, 194),
    accent: (245, 197, 66),
    on_accent: (27, 22, 5),
    good: Tone {
        fg: (134, 219, 168),
        bg: (31, 59, 44),
    },
    bad: Tone {
        fg: (245, 154, 146),
        bg: (72, 39, 36),
    },
};

static LIGHT: Theme = Theme {
    background: (220, 221, 226),
    panel: (238, 238, 242),
    raised: (255, 255, 255),
    line: (169, 172, 184),
    text: (27, 29, 36),
    muted: (77, 83, 97),
    accent: (242, 189, 29),
    on_accent: (27, 22, 5),
    good: Tone {
        fg: (23, 92, 55),
        bg: (207, 234, 219),
    },
    bad: Tone {
        fg: (163, 35, 27),
        bg: (247, 217, 214),
    },
};

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance((r, g, b): Rgb) -> f64 {
        let lin = |v: u8| {
            let v = v as f64 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }

    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_text_colour_is_readable() {
        for t in [&DARK, &LIGHT] {
            for bg in [t.background, t.panel, t.raised] {
                assert!(contrast(t.text, bg) >= 7.0);
                assert!(contrast(t.muted, bg) >= 4.5, "{:?} {bg:?}", t.muted);
            }
            assert!(contrast(t.on_accent, t.accent) >= 7.0);
            assert!(contrast(t.good.fg, t.good.bg) >= 4.5);
            assert!(contrast(t.bad.fg, t.bad.bg) >= 4.5);
        }
    }
}
