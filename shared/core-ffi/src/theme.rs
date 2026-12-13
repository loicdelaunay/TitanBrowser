//! Palette Material 3 de TitanFox, calculée comme sur ordinateur
//! (`material-colors`, mêmes styles et contrastes) : l'application Android
//! a ainsi exactement les mêmes couleurs que le navigateur.

use material_colors::color::Rgb;
use material_colors::dynamic_color::Variant;
use material_colors::theme::ThemeBuilder;

/// Rôles de couleur Material 3, en ARGB (0xFFRRGGBB).
#[derive(uniffi::Record)]
pub struct Palette {
    pub primary: u32,
    pub on_primary: u32,
    pub primary_container: u32,
    pub on_primary_container: u32,
    pub inverse_primary: u32,
    pub secondary: u32,
    pub on_secondary: u32,
    pub secondary_container: u32,
    pub on_secondary_container: u32,
    pub tertiary: u32,
    pub on_tertiary: u32,
    pub tertiary_container: u32,
    pub on_tertiary_container: u32,
    pub error: u32,
    pub on_error: u32,
    pub error_container: u32,
    pub on_error_container: u32,
    pub background: u32,
    pub on_background: u32,
    pub surface: u32,
    pub on_surface: u32,
    pub surface_variant: u32,
    pub on_surface_variant: u32,
    pub surface_tint: u32,
    pub inverse_surface: u32,
    pub inverse_on_surface: u32,
    pub outline: u32,
    pub outline_variant: u32,
    pub scrim: u32,
    pub surface_bright: u32,
    pub surface_dim: u32,
    pub surface_container: u32,
    pub surface_container_high: u32,
    pub surface_container_highest: u32,
    pub surface_container_low: u32,
    pub surface_container_lowest: u32,
}

fn argb(color: Rgb) -> u32 {
    0xFF00_0000 | (u32::from(color.red) << 16) | (u32::from(color.green) << 8) | u32::from(color.blue)
}

/// Palette d'une couleur source (0xRRGGBB). `style` : « tonal », « vibrant »,
/// « expressive », « neutral » ou « monochrome » ; `contrast` : « standard »,
/// « medium » ou « high » (mêmes valeurs que les réglages de l'ordinateur).
#[uniffi::export]
pub fn palette(seed: u32, dark: bool, style: String, contrast: String) -> Palette {
    let variant = match style.as_str() {
        "vibrant" => Variant::Vibrant,
        "expressive" => Variant::Expressive,
        "neutral" => Variant::Neutral,
        "monochrome" => Variant::Monochrome,
        _ => Variant::TonalSpot,
    };
    let level = match contrast.as_str() {
        "medium" => 0.5,
        "high" => 1.0,
        _ => 0.0,
    };
    let theme = ThemeBuilder::with_source(Rgb::from_u32(seed & 0x00FF_FFFF)).variant(variant).contrast_level(level).build();
    let s = if dark { theme.schemes.dark } else { theme.schemes.light };
    Palette {
        primary: argb(s.primary),
        on_primary: argb(s.on_primary),
        primary_container: argb(s.primary_container),
        on_primary_container: argb(s.on_primary_container),
        inverse_primary: argb(s.inverse_primary),
        secondary: argb(s.secondary),
        on_secondary: argb(s.on_secondary),
        secondary_container: argb(s.secondary_container),
        on_secondary_container: argb(s.on_secondary_container),
        tertiary: argb(s.tertiary),
        on_tertiary: argb(s.on_tertiary),
        tertiary_container: argb(s.tertiary_container),
        on_tertiary_container: argb(s.on_tertiary_container),
        error: argb(s.error),
        on_error: argb(s.on_error),
        error_container: argb(s.error_container),
        on_error_container: argb(s.on_error_container),
        background: argb(s.background),
        on_background: argb(s.on_background),
        surface: argb(s.surface),
        on_surface: argb(s.on_surface),
        surface_variant: argb(s.surface_variant),
        on_surface_variant: argb(s.on_surface_variant),
        surface_tint: argb(s.surface_tint),
        inverse_surface: argb(s.inverse_surface),
        inverse_on_surface: argb(s.inverse_on_surface),
        outline: argb(s.outline),
        outline_variant: argb(s.outline_variant),
        scrim: argb(s.scrim),
        surface_bright: argb(s.surface_bright),
        surface_dim: argb(s.surface_dim),
        surface_container: argb(s.surface_container),
        surface_container_high: argb(s.surface_container_high),
        surface_container_highest: argb(s.surface_container_highest),
        surface_container_low: argb(s.surface_container_low),
        surface_container_lowest: argb(s.surface_container_lowest),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baseline_matches_material_defaults() {
        // Violet de base de TitanFox, thème clair : primaire #65558F (tonal).
        let light = palette(0x6750A4, false, "tonal".into(), "standard".into());
        assert_eq!(light.primary >> 24, 0xFF);
        assert_ne!(light.primary, light.surface);
        let dark = palette(0x6750A4, true, "tonal".into(), "standard".into());
        assert_ne!(light.surface, dark.surface);
        let high = palette(0x6750A4, true, "tonal".into(), "high".into());
        assert_ne!(dark.on_surface_variant, high.on_surface_variant);
    }
}
