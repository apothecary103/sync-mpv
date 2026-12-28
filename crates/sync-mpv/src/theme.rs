//! Material You colors made from one accent color.
//!
//! The `material-colors` crate computes the light and dark schemes, with the same
//! algorithm as Google's Material Color Utilities. The user interface switches
//! between them when the system switches between light and dark.

use material_colors::color::Rgb;
use material_colors::scheme::Scheme;
use material_colors::theme::ThemeBuilder;
use slint::Color;

use crate::{MaterialScheme, MaterialSchemes};

/// Returns the light and dark schemes for an accent color given as `0xRRGGBB`.
pub fn schemes(accent: u32) -> MaterialSchemes {
    let theme = ThemeBuilder::with_source(Rgb::from_u32(accent)).build();
    MaterialSchemes {
        light: convert(&theme.schemes.light),
        dark: convert(&theme.schemes.dark),
    }
}

/// Returns the accent color as a Slint color, for the swatches in the settings.
pub fn swatch(accent: u32) -> Color {
    let [_, red, green, blue] = accent.to_be_bytes();
    Color::from_rgb_u8(red, green, blue)
}

fn color(rgb: Rgb) -> Color {
    Color::from_rgb_u8(rgb.red, rgb.green, rgb.blue)
}

fn convert(scheme: &Scheme) -> MaterialScheme {
    MaterialScheme {
        primary: color(scheme.primary),
        surfaceTint: color(scheme.surface_tint),
        onPrimary: color(scheme.on_primary),
        primaryContainer: color(scheme.primary_container),
        onPrimaryContainer: color(scheme.on_primary_container),
        secondary: color(scheme.secondary),
        onSecondary: color(scheme.on_secondary),
        secondaryContainer: color(scheme.secondary_container),
        onSecondaryContainer: color(scheme.on_secondary_container),
        tertiary: color(scheme.tertiary),
        onTertiary: color(scheme.on_tertiary),
        tertiaryContainer: color(scheme.tertiary_container),
        onTertiaryContainer: color(scheme.on_tertiary_container),
        error: color(scheme.error),
        onError: color(scheme.on_error),
        errorContainer: color(scheme.error_container),
        onErrorContainer: color(scheme.on_error_container),
        background: color(scheme.background),
        onBackground: color(scheme.on_background),
        surface: color(scheme.surface),
        onSurface: color(scheme.on_surface),
        surfaceVariant: color(scheme.surface_variant),
        onSurfaceVariant: color(scheme.on_surface_variant),
        outline: color(scheme.outline),
        outlineVariant: color(scheme.outline_variant),
        shadow: color(scheme.shadow),
        scrim: color(scheme.scrim),
        inverseSurface: color(scheme.inverse_surface),
        inverseOnSurface: color(scheme.inverse_on_surface),
        inversePrimary: color(scheme.inverse_primary),
        primaryFixed: color(scheme.primary_fixed),
        onPrimaryFixed: color(scheme.on_primary_fixed),
        primaryFixedDim: color(scheme.primary_fixed_dim),
        onPrimaryFixedVariant: color(scheme.on_primary_fixed_variant),
        secondaryFixed: color(scheme.secondary_fixed),
        onSecondaryFixed: color(scheme.on_secondary_fixed),
        secondaryFixedDim: color(scheme.secondary_fixed_dim),
        onSecondaryFixedVariant: color(scheme.on_secondary_fixed_variant),
        tertiaryFixed: color(scheme.tertiary_fixed),
        onTertiaryFixed: color(scheme.on_tertiary_fixed),
        tertiaryFixedDim: color(scheme.tertiary_fixed_dim),
        surfaceDim: color(scheme.surface_dim),
        surfaceBright: color(scheme.surface_bright),
        surfaceContainerLowest: color(scheme.surface_container_lowest),
        surfaceContainerLow: color(scheme.surface_container_low),
        surfaceContainer: color(scheme.surface_container),
        surfaceContainerHigh: color(scheme.surface_container_high),
        surfaceContainerHighest: color(scheme.surface_container_highest),
        ..MaterialScheme::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_baseline_purple_gives_the_known_primary_colors() {
        let schemes = schemes(0x6750A4);

        assert_eq!(schemes.light.primary, Color::from_rgb_u8(0x65, 0x55, 0x8F));
        assert_eq!(schemes.dark.primary, Color::from_rgb_u8(0xCF, 0xBD, 0xFE));
    }
}
