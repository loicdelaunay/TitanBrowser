//! Thème Material Design 3 : rôles de couleur calculés à partir d'une couleur
//! source (algorithme « dynamic color » de Material You), échelle
//! typographique, formes et densité de l'interface.

use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{App, FontWeight, Global, Hsla, Pixels, Rgba, Styled, px};
use material_colors::color::Rgb;
use material_colors::dynamic_color::Variant;
use material_colors::scheme::Scheme;
use material_colors::theme::ThemeBuilder;
use serde::{Deserialize, Serialize};

/// Couleur source du thème de référence de Material 3.
pub const BASELINE_SEED: u32 = 0x6750A4;

/// Couleurs sources proposées dans les réglages.
pub const SEED_PRESETS: &[(&str, u32)] = &[
    ("Violet", BASELINE_SEED),
    ("Bleu", 0x0061A4),
    ("Sarcelle", 0x006A60),
    ("Vert", 0x386A20),
    ("Jaune", 0x695F00),
    ("Orange", 0x8B5000),
    ("Rouge", 0xBA1A1A),
    ("Rose", 0x984061),
];

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    /// Suit le mode clair ou sombre du système.
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorSource {
    /// Couleur dynamique : la couleur d'accentuation du système.
    #[default]
    System,
    /// Couleur source choisie, en 0xRRGGBB.
    Seed(u32),
}

/// Manière de dériver la palette de la couleur source.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeStyle {
    #[default]
    Tonal,
    Vibrant,
    Expressive,
    Neutral,
    Monochrome,
}

impl ThemeStyle {
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::Tonal, "Tonal"),
        (Self::Vibrant, "Vif"),
        (Self::Expressive, "Expressif"),
        (Self::Neutral, "Neutre"),
        (Self::Monochrome, "Monochrome"),
    ];

    fn variant(self) -> Variant {
        match self {
            Self::Tonal => Variant::TonalSpot,
            Self::Vibrant => Variant::Vibrant,
            Self::Expressive => Variant::Expressive,
            Self::Neutral => Variant::Neutral,
            Self::Monochrome => Variant::Monochrome,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Contrast {
    #[default]
    Standard,
    Medium,
    High,
}

impl Contrast {
    pub const ALL: [(Self, &'static str); 3] =
        [(Self::Standard, "Standard"), (Self::Medium, "Moyen"), (Self::High, "Élevé")];

    fn level(self) -> f64 {
        match self {
            Self::Standard => 0.0,
            Self::Medium => 0.5,
            Self::High => 1.0,
        }
    }
}

/// Ce qui détermine entièrement un thème.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeSpec {
    pub seed: u32,
    pub dark: bool,
    pub style: ThemeStyle,
    pub contrast: Contrast,
}

/// Rôles de couleur Material 3 utilisés par l'interface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub primary: Hsla,
    pub on_primary: Hsla,
    pub primary_container: Hsla,
    pub on_primary_container: Hsla,
    pub secondary_container: Hsla,
    pub on_secondary_container: Hsla,
    pub tertiary: Hsla,
    pub error: Hsla,
    pub error_container: Hsla,
    pub on_error_container: Hsla,
    pub surface: Hsla,
    pub surface_container_lowest: Hsla,
    pub surface_container_low: Hsla,
    pub surface_container: Hsla,
    pub surface_container_high: Hsla,
    pub surface_container_highest: Hsla,
    pub on_surface: Hsla,
    pub on_surface_variant: Hsla,
    pub outline: Hsla,
    pub outline_variant: Hsla,
    pub inverse_surface: Hsla,
    pub inverse_on_surface: Hsla,
}

impl Global for Theme {}

fn hsla(color: Rgb) -> Hsla {
    Rgba {
        r: color.red as f32 / 255.0,
        g: color.green as f32 / 255.0,
        b: color.blue as f32 / 255.0,
        a: 1.0,
    }
    .into()
}

impl Theme {
    pub fn new(spec: ThemeSpec) -> Self {
        let theme = ThemeBuilder::with_source(Rgb::from_u32(spec.seed))
            .variant(spec.style.variant())
            .contrast_level(spec.contrast.level())
            .build();
        let scheme = if spec.dark { theme.schemes.dark } else { theme.schemes.light };
        Self::from_scheme(&scheme, spec.dark)
    }

    fn from_scheme(s: &Scheme, dark: bool) -> Self {
        Self {
            dark,
            primary: hsla(s.primary),
            on_primary: hsla(s.on_primary),
            primary_container: hsla(s.primary_container),
            on_primary_container: hsla(s.on_primary_container),
            secondary_container: hsla(s.secondary_container),
            on_secondary_container: hsla(s.on_secondary_container),
            tertiary: hsla(s.tertiary),
            error: hsla(s.error),
            error_container: hsla(s.error_container),
            on_error_container: hsla(s.on_error_container),
            surface: hsla(s.surface),
            surface_container_lowest: hsla(s.surface_container_lowest),
            surface_container_low: hsla(s.surface_container_low),
            surface_container: hsla(s.surface_container),
            surface_container_high: hsla(s.surface_container_high),
            surface_container_highest: hsla(s.surface_container_highest),
            on_surface: hsla(s.on_surface),
            on_surface_variant: hsla(s.on_surface_variant),
            outline: hsla(s.outline),
            outline_variant: hsla(s.outline_variant),
            inverse_surface: hsla(s.inverse_surface),
            inverse_on_surface: hsla(s.inverse_on_surface),
        }
    }

    pub fn get(cx: &App) -> Self {
        *cx.global::<Theme>()
    }

    /// Calque d'état au survol : la couleur du contenu à 8 %.
    pub fn hover(&self, content: Hsla) -> Hsla {
        content.opacity(0.08)
    }

    /// Couleur d'un conteneur opaque survolé : le calque d'état fondu dessus.
    pub fn hovered(&self, container: Hsla, content: Hsla) -> Hsla {
        container.blend(self.hover(content))
    }

    /// Calque d'état à l'appui : la couleur du contenu à 12 %.
    pub fn pressed(&self, content: Hsla) -> Hsla {
        content.opacity(0.12)
    }
}

/// Densité de l'interface : espacements, hauteurs et tailles de texte.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    UltraCompact,
    Compact,
    #[default]
    Default,
    Large,
}

impl Density {
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::UltraCompact, "Ultra compact"),
        (Self::Compact, "Compact"),
        (Self::Default, "Par défaut"),
        (Self::Large, "Large"),
    ];

    /// Facteur des espacements et des hauteurs.
    pub fn spacing(self) -> f32 {
        match self {
            Self::UltraCompact => 0.72,
            Self::Compact => 0.86,
            Self::Default => 1.0,
            Self::Large => 1.18,
        }
    }

    /// Facteur des icônes.
    pub fn icons(self) -> f32 {
        match self {
            Self::UltraCompact => 0.86,
            Self::Compact => 0.93,
            Self::Default => 1.0,
            Self::Large => 1.1,
        }
    }

    /// Facteur des textes.
    pub fn text(self) -> f32 {
        match self {
            Self::UltraCompact => 0.9,
            Self::Compact => 0.95,
            Self::Default => 1.0,
            Self::Large => 1.1,
        }
    }
}

// La densité est lue par toutes les fonctions de dessin, sans contexte à
// portée : elle est gardée ici, et changée seulement entre deux images.
static SPACING: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static ICONS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static TEXT: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

pub fn set_density(density: Density) {
    SPACING.store(density.spacing().to_bits(), Ordering::Relaxed);
    ICONS.store(density.icons().to_bits(), Ordering::Relaxed);
    TEXT.store(density.text().to_bits(), Ordering::Relaxed);
}

fn factor(value: &AtomicU32) -> f32 {
    f32::from_bits(value.load(Ordering::Relaxed))
}

/// Espacement ou hauteur, ajusté à la densité (arrondi au pixel pour garder
/// des bords nets).
pub fn sp(value: f32) -> Pixels {
    px((value * factor(&SPACING)).round())
}

/// Taille d'icône, ajustée à la densité.
pub fn ic(value: f32) -> Pixels {
    px((value * factor(&ICONS)).round())
}

/// Taille de texte, ajustée à la densité.
fn tx(value: f32) -> Pixels {
    px(value * factor(&TEXT))
}

/// Taille de texte en pixels, ajustée à la densité (mesure de texte).
pub fn text_px(value: f32) -> Pixels {
    tx(value)
}

/// Rayons des formes Material 3.
pub mod shape {
    use gpui::{Pixels, px};

    pub const SMALL: Pixels = px(8.);
    pub const MEDIUM: Pixels = px(12.);
}

/// Échelle typographique Material 3 (taille / interligne / graisse).
pub trait Typography: Styled + Sized {
    fn display_small(self) -> Self {
        self.text_size(tx(36.)).line_height(tx(44.))
    }
    fn headline_small(self) -> Self {
        self.text_size(tx(24.)).line_height(tx(32.))
    }
    fn title_large(self) -> Self {
        self.text_size(tx(22.)).line_height(tx(28.))
    }
    fn title_medium(self) -> Self {
        self.text_size(tx(16.)).line_height(tx(24.)).font_weight(FontWeight::MEDIUM)
    }
    fn title_small(self) -> Self {
        self.text_size(tx(14.)).line_height(tx(20.)).font_weight(FontWeight::MEDIUM)
    }
    fn body_large(self) -> Self {
        self.text_size(tx(16.)).line_height(tx(24.))
    }
    fn body_medium(self) -> Self {
        self.text_size(tx(14.)).line_height(tx(20.))
    }
    fn body_small(self) -> Self {
        self.text_size(tx(12.)).line_height(tx(16.))
    }
    fn label_large(self) -> Self {
        self.text_size(tx(14.)).line_height(tx(20.)).font_weight(FontWeight::MEDIUM)
    }
    fn label_medium(self) -> Self {
        self.text_size(tx(12.)).line_height(tx(16.)).font_weight(FontWeight::MEDIUM)
    }
    fn label_small(self) -> Self {
        self.text_size(tx(11.)).line_height(tx(16.)).font_weight(FontWeight::MEDIUM)
    }
    /// Texte à chasse fixe (inspecteur, code).
    fn code(self) -> Self {
        self.font_family(if cfg!(windows) { "Consolas" } else { "monospace" })
            .text_size(tx(12.5))
            .line_height(tx(18.))
    }
}

impl<T: Styled + Sized> Typography for T {}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(dark: bool) -> ThemeSpec {
        ThemeSpec { seed: BASELINE_SEED, dark, style: ThemeStyle::Tonal, contrast: Contrast::Standard }
    }

    /// Luminance relative WCAG d'une couleur.
    fn luminance(color: Hsla) -> f32 {
        let rgba = Rgba::from(color);
        let channel = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        0.2126 * channel(rgba.r) + 0.7152 * channel(rgba.g) + 0.0722 * channel(rgba.b)
    }

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn light_and_dark_schemes_have_the_right_polarity() {
        let (light, dark) = (Theme::new(spec(false)), Theme::new(spec(true)));
        assert!(luminance(light.surface) > 0.8);
        assert!(luminance(dark.surface) < 0.05);
        assert!(luminance(light.on_surface) < luminance(light.surface));
        assert!(luminance(dark.on_surface) > luminance(dark.surface));
    }

    #[test]
    fn text_roles_are_readable_on_their_backgrounds() {
        for dark in [false, true] {
            for (style, _) in ThemeStyle::ALL {
                for (_, seed) in SEED_PRESETS {
                    let t = Theme::new(ThemeSpec { seed: *seed, dark, style, contrast: Contrast::Standard });
                    let pairs = [
                        (t.on_surface, t.surface),
                        (t.on_surface, t.surface_container_highest),
                        (t.on_surface_variant, t.surface_container),
                        (t.on_primary, t.primary),
                        (t.on_primary_container, t.primary_container),
                        (t.on_secondary_container, t.secondary_container),
                        (t.on_error_container, t.error_container),
                    ];
                    for (text, background) in pairs {
                        let ratio = contrast(text, background);
                        assert!(ratio >= 4.5, "contraste {ratio:.2} ({style:?}, {seed:06x}, dark={dark})");
                    }
                }
            }
        }
    }

    #[test]
    fn high_contrast_increases_contrast() {
        let standard = Theme::new(spec(false));
        let high = Theme::new(ThemeSpec { contrast: Contrast::High, ..spec(false) });
        assert!(
            contrast(high.on_surface_variant, high.surface)
                > contrast(standard.on_surface_variant, standard.surface)
        );
    }

    #[test]
    fn density_scales_sizes() {
        set_density(Density::Large);
        assert_eq!(sp(40.), px(47.));
        set_density(Density::UltraCompact);
        assert_eq!(sp(40.), px(29.));
        assert!(ic(20.) > sp(20.), "les icônes rétrécissent moins que les espacements");
        set_density(Density::Default);
        assert_eq!(sp(40.), px(40.));
    }

    #[test]
    fn seed_changes_the_palette() {
        let violet = Theme::new(spec(false));
        let green = Theme::new(ThemeSpec { seed: 0x386A20, ..spec(false) });
        assert_ne!(violet.primary, green.primary);
    }
}
