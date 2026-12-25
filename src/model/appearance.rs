//! Validated, opaque browser-chrome color palettes. The portable theme format
//! carries colors only; it has no access to the session, cookies or profile.
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const MAX_THEME_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(u8, u8, u8);
impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self(r, g, b)
    }
    pub fn parse(hex: &str) -> Result<Self, ThemeError> {
        if hex.len() != 7
            || !hex.starts_with('#')
            || !hex.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        {
            return Err(ThemeError::new(
                "Цвет должен иметь формат #RRGGBB, без прозрачности.",
            ));
        }
        let n = u32::from_str_radix(&hex[1..], 16)
            .map_err(|_| ThemeError::new("Некорректный цвет."))?;
        Ok(Self((n >> 16) as u8, (n >> 8) as u8, n as u8))
    }
    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }
    pub const fn colorref(self) -> u32 {
        self.0 as u32 | ((self.1 as u32) << 8) | ((self.2 as u32) << 16)
    }
    fn luminance(self) -> f64 {
        fn linear(v: u8) -> f64 {
            let v = f64::from(v) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(self.0) + 0.7152 * linear(self.1) + 0.0722 * linear(self.2)
    }
    pub fn contrast(self, other: Self) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}
impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.hex())
    }
}
impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeError(String);
impl ThemeError {
    fn new(s: &str) -> Self {
        Self(s.to_owned())
    }
}
impl std::fmt::Display for ThemeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ThemeError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeColors {
    pub background: Rgb,
    pub toolbar: Rgb,
    pub control: Rgb,
    pub hover: Rgb,
    pub pressed: Rgb,
    pub active: Rgb,
    pub text: Rgb,
    pub secondary: Rgb,
    pub muted: Rgb,
    pub accent: Rgb,
    pub divider: Rgb,
    pub close_hover: Rgb,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeColor {
    Background,
    Toolbar,
    Control,
    Hover,
    Pressed,
    Active,
    Text,
    Secondary,
    Muted,
    Accent,
    Divider,
    CloseHover,
}

/// The private field guarantees that a palette used by either UI has passed
/// all contrast and state-separation checks. Editors can stage raw ThemeColors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette(ThemeColors);
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
    version: u8,
    colors: ThemeColors,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self(ThemeColors {
            background: Rgb::new(23, 26, 30),
            toolbar: Rgb::new(33, 37, 42),
            control: Rgb::new(43, 48, 55),
            hover: Rgb::new(50, 56, 64),
            pressed: Rgb::new(64, 72, 83),
            active: Rgb::new(43, 64, 88),
            text: Rgb::new(232, 236, 241),
            secondary: Rgb::new(185, 193, 204),
            muted: Rgb::new(142, 150, 161),
            accent: Rgb::new(145, 186, 255),
            divider: Rgb::new(64, 71, 81),
            close_hover: Rgb::new(255, 182, 174),
        })
    }
}
impl ThemePalette {
    pub fn light() -> Self {
        Self(ThemeColors {
            background: Rgb::new(245, 247, 250),
            toolbar: Rgb::new(235, 239, 244),
            control: Rgb::new(225, 231, 239),
            hover: Rgb::new(212, 222, 233),
            pressed: Rgb::new(198, 210, 224),
            active: Rgb::new(213, 228, 249),
            text: Rgb::new(21, 32, 51),
            secondary: Rgb::new(49, 66, 89),
            muted: Rgb::new(89, 103, 119),
            accent: Rgb::new(8, 72, 150),
            divider: Rgb::new(170, 182, 197),
            close_hover: Rgb::new(147, 46, 55),
        })
    }
    pub fn colors(&self) -> ThemeColors {
        self.0
    }
    pub fn background(&self) -> Rgb {
        self.0.background
    }
    pub fn toolbar(&self) -> Rgb {
        self.0.toolbar
    }
    pub fn control(&self) -> Rgb {
        self.0.control
    }
    pub fn hover(&self) -> Rgb {
        self.0.hover
    }
    pub fn pressed(&self) -> Rgb {
        self.0.pressed
    }
    pub fn active(&self) -> Rgb {
        self.0.active
    }
    pub fn text(&self) -> Rgb {
        self.0.text
    }
    pub fn secondary(&self) -> Rgb {
        self.0.secondary
    }
    pub fn muted(&self) -> Rgb {
        self.0.muted
    }
    pub fn accent(&self) -> Rgb {
        self.0.accent
    }
    pub fn divider(&self) -> Rgb {
        self.0.divider
    }
    pub fn close_hover(&self) -> Rgb {
        self.0.close_hover
    }
    pub fn is_dark(&self) -> bool {
        self.background().luminance() < self.text().luminance()
    }
    pub fn try_from_colors(c: ThemeColors) -> Result<Self, ThemeError> {
        let surfaces = [
            c.background,
            c.toolbar,
            c.control,
            c.hover,
            c.pressed,
            c.active,
        ];
        for surface in surfaces {
            for fg in [c.text, c.secondary, c.accent, c.close_hover] {
                if fg.contrast(surface) < 4.5 {
                    return Err(ThemeError::new(
                        "Контраст текста, акцента и фона должен быть не ниже 4.5:1 во всех состояниях.",
                    ));
                }
            }
        }
        if c.accent.contrast(c.divider) < 3.
            || c.muted == c.text
            || [c.background, c.toolbar, c.control]
                .iter()
                .any(|&bg| c.muted.contrast(bg) < 3.)
        {
            return Err(ThemeError::new(
                "Фокус и неактивные элементы должны быть заметны (контраст не ниже 3:1).",
            ));
        }
        if c.hover == c.pressed
            || c.hover == c.active
            || c.pressed == c.active
            || [c.background, c.toolbar, c.control].contains(&c.hover)
            || [c.background, c.toolbar, c.control].contains(&c.pressed)
            || [c.background, c.toolbar, c.control].contains(&c.active)
        {
            return Err(ThemeError::new(
                "Наведение, нажатие и активное состояние должны различаться.",
            ));
        }
        Ok(Self(c))
    }
    pub fn with_color(&self, color: ThemeColor, rgb: Rgb) -> Result<Self, ThemeError> {
        let mut c = self.colors();
        match color {
            ThemeColor::Background => c.background = rgb,
            ThemeColor::Toolbar => c.toolbar = rgb,
            ThemeColor::Control => c.control = rgb,
            ThemeColor::Hover => c.hover = rgb,
            ThemeColor::Pressed => c.pressed = rgb,
            ThemeColor::Active => c.active = rgb,
            ThemeColor::Text => c.text = rgb,
            ThemeColor::Secondary => c.secondary = rgb,
            ThemeColor::Muted => c.muted = rgb,
            ThemeColor::Accent => c.accent = rgb,
            ThemeColor::Divider => c.divider = rgb,
            ThemeColor::CloseHover => c.close_hover = rgb,
        }
        Self::try_from_colors(c)
    }
    pub fn import_json(bytes: &[u8]) -> Result<Self, ThemeError> {
        if bytes.len() > MAX_THEME_BYTES {
            return Err(ThemeError::new(
                "Файл темы слишком большой (максимум 4096 байт).",
            ));
        }
        serde_json::from_slice(bytes).map_err(|_| ThemeError::new("Некорректный файл темы: версия 1, только 12 цветов #RRGGBB с допустимым контрастом."))
    }
    pub fn export_json(&self) -> Vec<u8> {
        // Serialization of a fixed-size numeric/color DTO to Vec cannot fail.
        serde_json::to_vec_pretty(self).expect("theme DTO serialization")
    }
}
impl Serialize for ThemePalette {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        ThemeFile {
            version: 1,
            colors: self.0,
        }
        .serialize(s)
    }
}
impl<'de> Deserialize<'de> for ThemePalette {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let f = ThemeFile::deserialize(d)?;
        if f.version != 1 {
            return Err(serde::de::Error::custom("unsupported theme version"));
        }
        Self::try_from_colors(f.colors).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_presets_validate_and_roundtrip() {
        for palette in [ThemePalette::default(), ThemePalette::light()] {
            assert_eq!(
                ThemePalette::try_from_colors(palette.colors()).unwrap(),
                palette
            );
            let bytes = palette.export_json();
            assert_eq!(ThemePalette::import_json(&bytes).unwrap(), palette);
            let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(value.as_object().unwrap().len(), 2);
            assert_eq!(value["colors"].as_object().unwrap().len(), 12);
        }
        assert_eq!(Rgb::parse("#1234F0").unwrap().colorref(), 0xF03412);
    }
    #[test]
    fn invalid_theme_never_builds_a_palette() {
        let p = ThemePalette::default();
        let s = String::from_utf8(p.export_json()).unwrap();
        for invalid in [
            s.replace("#171A1E", "#00171A1E"),
            s.replace("#171A1E", "transparent"),
            s.replace("#171A1E", "#E8ECF1"),
            s.replace("\"version\": 1", "\"version\": 2"),
            s.replace("\"version\": 1", "\"version\": 1, \"history\": []"),
            s.replace("\"background\":", "\"session\":\"secret\", \"background\":"),
            s.replace("\"version\": 1", "\"version\":1, \"version\":1"),
        ] {
            assert!(
                ThemePalette::import_json(invalid.as_bytes()).is_err(),
                "invalid theme accepted"
            );
        }
        assert!(ThemePalette::import_json(&vec![b' '; MAX_THEME_BYTES + 1]).is_err());
        assert!(p.with_color(ThemeColor::Text, p.background()).is_err());
        for bad in [
            "#fff",
            "#FFFFFF00",
            "#ＦＦＦ",
            "#00000é",
            "#0000<x",
            " #000000",
        ] {
            assert!(Rgb::parse(bad).is_err());
        }
    }
}
