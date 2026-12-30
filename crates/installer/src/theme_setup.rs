//! MateChimi default Material Design 3 palette (`#FFB951` honey-amber seed)
//! with automatic system Light / Dark mode detection.

use egui::Color32;
use egui_material3::theme::{
    self, ContrastLevel, ThemeMode,
};
use material_colors::{
    color::Argb,
    dynamic_color::{dynamic_scheme::DynamicScheme, variant::Variant},
    palette::{CorePalette, TonalPalette},
    scheme::Scheme,
};
use serde_json::{Map, Value};

/// Exact default seed color from MateChimi (`Config::default_ui_theme_seed`).
pub const MATECHIMI_SEED: Color32 = Color32::from_rgb(255, 185, 81);

fn color32_to_argb(c: Color32) -> Argb {
    Argb::new(c.a(), c.r(), c.g(), c.b())
}

fn scheme_to_map(scheme: Scheme) -> Map<String, Value> {
    let mut map = Map::new();
    let insert = |m: &mut Map<String, Value>, k: &str, v: Argb| {
        m.insert(k.to_owned(), Value::String(v.to_hex_with_pound()));
    };

    insert(&mut map, "primary", scheme.primary);
    insert(&mut map, "surfaceTint", scheme.surface_tint);
    insert(&mut map, "onPrimary", scheme.on_primary);
    insert(&mut map, "primaryContainer", scheme.primary_container);
    insert(&mut map, "onPrimaryContainer", scheme.on_primary_container);
    insert(&mut map, "secondary", scheme.secondary);
    insert(&mut map, "onSecondary", scheme.on_secondary);
    insert(&mut map, "secondaryContainer", scheme.secondary_container);
    insert(&mut map, "onSecondaryContainer", scheme.on_secondary_container);
    insert(&mut map, "tertiary", scheme.tertiary);
    insert(&mut map, "onTertiary", scheme.on_tertiary);
    insert(&mut map, "tertiaryContainer", scheme.tertiary_container);
    insert(&mut map, "onTertiaryContainer", scheme.on_tertiary_container);
    insert(&mut map, "error", scheme.error);
    insert(&mut map, "onError", scheme.on_error);
    insert(&mut map, "errorContainer", scheme.error_container);
    insert(&mut map, "onErrorContainer", scheme.on_error_container);
    insert(&mut map, "background", scheme.background);
    insert(&mut map, "onBackground", scheme.on_background);
    insert(&mut map, "surface", scheme.surface);
    insert(&mut map, "onSurface", scheme.on_surface);
    insert(&mut map, "surfaceVariant", scheme.surface_variant);
    insert(&mut map, "onSurfaceVariant", scheme.on_surface_variant);
    insert(&mut map, "outline", scheme.outline);
    insert(&mut map, "outlineVariant", scheme.outline_variant);
    insert(&mut map, "shadow", scheme.shadow);
    insert(&mut map, "scrim", scheme.scrim);
    insert(&mut map, "inverseSurface", scheme.inverse_surface);
    insert(&mut map, "inverseOnSurface", scheme.inverse_on_surface);
    insert(&mut map, "inversePrimary", scheme.inverse_primary);
    insert(&mut map, "primaryFixed", scheme.primary_fixed);
    insert(&mut map, "onPrimaryFixed", scheme.on_primary_fixed);
    insert(&mut map, "primaryFixedDim", scheme.primary_fixed_dim);
    insert(&mut map, "onPrimaryFixedVariant", scheme.on_primary_fixed_variant);
    insert(&mut map, "secondaryFixed", scheme.secondary_fixed);
    insert(&mut map, "onSecondaryFixed", scheme.on_secondary_fixed);
    insert(&mut map, "secondaryFixedDim", scheme.secondary_fixed_dim);
    insert(&mut map, "onSecondaryFixedVariant", scheme.on_secondary_fixed_variant);
    insert(&mut map, "tertiaryFixed", scheme.tertiary_fixed);
    insert(&mut map, "onTertiaryFixed", scheme.on_tertiary_fixed);
    insert(&mut map, "tertiaryFixedDim", scheme.tertiary_fixed_dim);
    insert(&mut map, "onTertiaryFixedVariant", scheme.on_tertiary_fixed_variant);
    insert(&mut map, "surfaceDim", scheme.surface_dim);
    insert(&mut map, "surfaceBright", scheme.surface_bright);
    insert(&mut map, "surfaceContainerLowest", scheme.surface_container_lowest);
    insert(&mut map, "surfaceContainerLow", scheme.surface_container_low);
    insert(&mut map, "surfaceContainer", scheme.surface_container);
    insert(&mut map, "surfaceContainerHigh", scheme.surface_container_high);
    insert(&mut map, "surfaceContainerHighest", scheme.surface_container_highest);
    map
}

fn generate_matechimi_theme_json(seed: Color32) -> String {
    let argb = color32_to_argb(seed);
    let seed_hex = argb.to_hex_with_pound();

    let build_scheme = |is_dark: bool, contrast: f64| -> Value {
        let dyn_scheme =
            DynamicScheme::by_variant(argb, &Variant::TonalSpot, is_dark, Some(contrast));
        Value::Object(scheme_to_map(Scheme::from(dyn_scheme)))
    };

    let mut schemes = Map::new();
    schemes.insert("light".to_owned(), build_scheme(false, 0.0));
    schemes.insert("light-medium-contrast".to_owned(), build_scheme(false, 0.5));
    schemes.insert("light-high-contrast".to_owned(), build_scheme(false, 1.0));
    schemes.insert("dark".to_owned(), build_scheme(true, 0.0));
    schemes.insert("dark-medium-contrast".to_owned(), build_scheme(true, 0.5));
    schemes.insert("dark-high-contrast".to_owned(), build_scheme(true, 1.0));

    let core = CorePalette::of(argb);
    let add_palette = |m: &mut Map<String, Value>, name: &str, p: &TonalPalette| {
        const TONES: &[i32] = &[0, 5, 10, 15, 20, 25, 30, 35, 40, 50, 60, 70, 80, 90, 95, 98, 99, 100];
        let mut tones = Map::new();
        for &tone in TONES {
            tones.insert(tone.to_string(), Value::String(p.tone(tone).to_hex_with_pound()));
        }
        m.insert(name.to_owned(), Value::Object(tones));
    };

    let mut palettes = Map::new();
    add_palette(&mut palettes, "primary", &core.primary);
    add_palette(&mut palettes, "secondary", &core.secondary);
    add_palette(&mut palettes, "tertiary", &core.tertiary);
    add_palette(&mut palettes, "neutral", &core.neutral);
    add_palette(&mut palettes, "neutralVariant", &core.neutral_variant);
    add_palette(&mut palettes, "error", &core.error);

    let mut core_colors = Map::new();
    core_colors.insert("primary".to_owned(), Value::String(seed_hex.clone()));

    let mut root = Map::new();
    root.insert("description".to_owned(), Value::String("MateChimi default theme".to_owned()));
    root.insert("seed".to_owned(), Value::String(seed_hex));
    root.insert("coreColors".to_owned(), Value::Object(core_colors));
    root.insert("extendedColors".to_owned(), Value::Array(Vec::new()));
    root.insert("schemes".to_owned(), Value::Object(schemes));
    root.insert("palettes".to_owned(), Value::Object(palettes));

    serde_json::to_string(&Value::Object(root)).unwrap_or_default()
}

pub fn init_matechimi_theme(ctx: &egui::Context) {
    theme::load_fonts(ctx);
    theme::load_themes();

    let json = generate_matechimi_theme_json(MATECHIMI_SEED);
    let _ = theme::load_theme_from_json_str(&json);

    if let Ok(mut t) = theme::get_global_theme().lock() {
        t.theme_mode = ThemeMode::Auto;
        t.contrast_level = ContrastLevel::Normal;
    }

    theme::set_global_corner_radius(None);
    theme::set_global_shape_scale(1.0);
    theme::set_global_density(theme::Density::Compact);

    theme::apply_theme_auto(ctx);
    theme::update_window_background(ctx);
}
