use crate::Color;

pub(crate) fn parse(text: &str) -> Option<Color> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(arguments) = function_arguments(text, "color-mix") {
        return parse_color_mix(arguments);
    }
    let parsed = csscolorparser::parse(text).ok()?;
    let [red, green, blue, alpha] = parsed.to_linear_rgba();
    Some(Color::linear(red, green, blue, alpha.clamp(0.0, 1.0)))
}

fn function_arguments<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let open = text.find('(')?;
    if !text[..open].trim_end().eq_ignore_ascii_case(name) {
        return None;
    }
    text[open + 1..].strip_suffix(')')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Space {
    Srgb,
    SrgbLinear,
    DisplayP3,
    DisplayP3Linear,
    A98Rgb,
    ProphotoRgb,
    Rec2020,
    Lab,
    Oklab,
    XyzD50,
    XyzD65,
    Hsl,
    Hwb,
    Lch,
    Oklch,
}

impl Space {
    fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "srgb" => Self::Srgb,
            "srgb-linear" => Self::SrgbLinear,
            "display-p3" => Self::DisplayP3,
            "display-p3-linear" => Self::DisplayP3Linear,
            "a98-rgb" => Self::A98Rgb,
            "prophoto-rgb" => Self::ProphotoRgb,
            "rec2020" => Self::Rec2020,
            "lab" => Self::Lab,
            "oklab" => Self::Oklab,
            "xyz-d50" => Self::XyzD50,
            "xyz" | "xyz-d65" => Self::XyzD65,
            "hsl" => Self::Hsl,
            "hwb" => Self::Hwb,
            "lch" => Self::Lch,
            "oklch" => Self::Oklch,
            _ => return None,
        })
    }

    fn is_polar(self) -> bool {
        matches!(self, Self::Hsl | Self::Hwb | Self::Lch | Self::Oklch)
    }

    fn hue_index(self) -> usize {
        match self {
            Self::Hsl | Self::Hwb => 0,
            Self::Lch | Self::Oklch => 2,
            _ => panic!("only polar color spaces carry a hue"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum HueMethod {
    #[default]
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

impl HueMethod {
    fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "shorter" => Self::Shorter,
            "longer" => Self::Longer,
            "increasing" => Self::Increasing,
            "decreasing" => Self::Decreasing,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Interpolation {
    space: Space,
    hue: HueMethod,
}

impl Default for Interpolation {
    fn default() -> Self {
        Self {
            space: Space::Oklab,
            hue: HueMethod::Shorter,
        }
    }
}

fn parse_color_mix(arguments: &str) -> Option<Color> {
    let arguments = arguments.trim();
    if arguments.is_empty() {
        return None;
    }
    let parts = split_top_level(arguments)?;
    let (interpolation, first_color) = parse_interpolation(parts[0])?;
    let colors = if first_color { &parts[..] } else { &parts[1..] };
    if colors.is_empty() {
        return None;
    }
    let mut parsed = Vec::with_capacity(colors.len());
    for part in colors {
        parsed.push(parse_mix_color(part)?);
    }
    if parsed.len() == 1 {
        let [red, green, blue, alpha] = parsed[0].0.to_linear_rgba();
        return Some(Color::linear(red, green, blue, alpha.clamp(0.0, 1.0)));
    }
    let (weights, alpha_multiplier) = mix_weights(&parsed)?;
    mix_colors(interpolation, &parsed, &weights, alpha_multiplier)
}

fn parse_interpolation(first: &str) -> Option<(Interpolation, bool)> {
    let tokens: Vec<&str> = first.split_whitespace().collect();
    if !tokens
        .first()
        .is_some_and(|token| token.eq_ignore_ascii_case("in"))
    {
        return Some((Interpolation::default(), true));
    }
    let space = Space::parse(tokens.get(1)?)?;
    let hue = if space.is_polar() {
        match &tokens[2..] {
            [] => HueMethod::Shorter,
            [method, hue] if hue.eq_ignore_ascii_case("hue") => HueMethod::parse(method)?,
            _ => return None,
        }
    } else {
        if tokens.len() != 2 {
            return None;
        }
        HueMethod::Shorter
    };
    Some((Interpolation { space, hue }, false))
}

fn split_top_level(source: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let mut depth = 0u32;
    let mut start = 0usize;
    for (index, character) in source.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
            }
            ',' if depth == 0 => {
                let part = source[start..index].trim();
                if part.is_empty() {
                    return None;
                }
                parts.push(part);
                start = index + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    let part = source[start..].trim();
    if part.is_empty() {
        return None;
    }
    parts.push(part);
    Some(parts)
}

fn parse_mix_color(part: &str) -> Option<(csscolorparser::Color, Option<f32>)> {
    let part = part.trim();
    let (color_text, percentage) = split_percentage(part)?;
    let color = parse(color_text)?;
    let parsed = csscolorparser::Color::from_linear_rgba(color.r, color.g, color.b, color.a);
    Some((parsed, percentage))
}

fn split_percentage(part: &str) -> Option<(&str, Option<f32>)> {
    let mut depth = 0u32;
    let mut last_space = None;
    for (index, character) in part.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
            }
            c if c.is_whitespace() && depth == 0 => last_space = Some(index),
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    let Some(index) = last_space else {
        return Some((part, None));
    };
    let (head, tail) = part.split_at(index);
    let tail = tail.trim();
    if tail.ends_with('%') {
        let number = tail.strip_suffix('%')?.trim();
        let percentage: f32 = number
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())?;
        return Some((head.trim_end(), Some(percentage.clamp(0.0, 100.0))));
    }
    Some((part, None))
}

fn mix_weights(colors: &[(csscolorparser::Color, Option<f32>)]) -> Option<(Vec<f32>, f32)> {
    let count = colors.len();
    let percentages: Vec<Option<f32>> = colors.iter().map(|(_, percentage)| *percentage).collect();
    let omitted = percentages.iter().filter(|value| value.is_none()).count();
    let mut weights = vec![0.0_f32; count];
    if omitted == count {
        weights.fill(1.0 / count as f32);
        return Some((weights, 1.0));
    }
    let specified_total: f32 = percentages.iter().flatten().sum();
    let mut alpha_multiplier = 1.0_f32;
    if omitted > 0 {
        let remaining = (100.0 - specified_total).max(0.0);
        let share = remaining / omitted as f32;
        for (weight, percentage) in weights.iter_mut().zip(percentages) {
            *weight = percentage.unwrap_or(share);
        }
        let total: f32 = weights.iter().sum();
        if total <= 0.0 {
            return None;
        }
        for weight in &mut weights {
            *weight /= total;
        }
    } else {
        if specified_total <= 0.0 {
            return None;
        }
        for (weight, percentage) in weights.iter_mut().zip(percentages) {
            *weight = percentage.expect("every color carries a percentage") / specified_total;
        }
        if specified_total < 100.0 {
            alpha_multiplier = specified_total / 100.0;
        }
    }
    Some((weights, alpha_multiplier))
}

fn mix_colors(
    interpolation: Interpolation,
    colors: &[(csscolorparser::Color, Option<f32>)],
    weights: &[f32],
    alpha_multiplier: f32,
) -> Option<Color> {
    let space = interpolation.space;
    let mut channels = [0.0_f32; 3];
    let mut alpha = 0.0_f32;
    if space.is_polar() {
        let hue_index = space.hue_index();
        let reference = weights.iter().position(|weight| *weight > 0.0)?;
        let (reference_channels, _) = coordinates(&colors[reference].0, space);
        let reference_hue = reference_channels[hue_index];
        let mut hue = 0.0_f32;
        for (index, (color, weight)) in colors.iter().zip(weights).enumerate() {
            if *weight <= 0.0 {
                continue;
            }
            let (color_channels, color_alpha) = coordinates(&color.0, space);
            let delta = if index == reference {
                0.0
            } else {
                hue_delta(reference_hue, color_channels[hue_index], interpolation.hue)
            };
            for (channel_index, channel) in channels.iter_mut().enumerate() {
                if channel_index == hue_index {
                    hue += delta * weight;
                } else {
                    *channel += color_channels[channel_index] * color_alpha * weight;
                }
            }
            alpha += color_alpha * weight;
        }
        if alpha > 0.0 {
            for (index, channel) in channels.iter_mut().enumerate() {
                if index != hue_index {
                    *channel /= alpha;
                }
            }
        }
        channels[hue_index] = (reference_hue + hue).rem_euclid(360.0);
    } else {
        for (color, weight) in colors.iter().zip(weights) {
            let (color_channels, color_alpha) = coordinates(&color.0, space);
            for (channel, value) in channels.iter_mut().zip(color_channels) {
                *channel += value * color_alpha * weight;
            }
            alpha += color_alpha * weight;
        }
        if alpha > 0.0 {
            for channel in &mut channels {
                *channel /= alpha;
            }
        }
    }
    if alpha <= 0.0 {
        return Some(Color::linear(0.0, 0.0, 0.0, 0.0));
    }
    let mixed = from_coordinates(space, channels, alpha.clamp(0.0, 1.0));
    let [red, green, blue, mixed_alpha] = mixed.to_linear_rgba();
    Some(Color::linear(
        red,
        green,
        blue,
        (mixed_alpha * alpha_multiplier).clamp(0.0, 1.0),
    ))
}

fn hue_delta(from: f32, to: f32, method: HueMethod) -> f32 {
    let delta = (to - from).rem_euclid(360.0);
    match method {
        HueMethod::Shorter => {
            if delta > 180.0 {
                delta - 360.0
            } else {
                delta
            }
        }
        HueMethod::Longer => {
            if delta == 0.0 {
                360.0
            } else if delta < 180.0 {
                delta - 360.0
            } else {
                delta
            }
        }
        HueMethod::Increasing => delta,
        HueMethod::Decreasing => {
            if delta > 0.0 {
                delta - 360.0
            } else {
                delta
            }
        }
    }
}

fn coordinates(color: &csscolorparser::Color, space: Space) -> ([f32; 3], f32) {
    let alpha = color.a.clamp(0.0, 1.0);
    let channels = match space {
        Space::Srgb => [color.r, color.g, color.b],
        Space::SrgbLinear => {
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::DisplayP3 => {
            let [red, green, blue, _] = color.to_display_p3();
            [red, green, blue]
        }
        Space::DisplayP3Linear => {
            let [red, green, blue, _] = color.to_display_p3_linear();
            [red, green, blue]
        }
        Space::A98Rgb => {
            let [red, green, blue, _] = color.to_a98_rgb();
            [red, green, blue]
        }
        Space::ProphotoRgb => {
            let [red, green, blue, _] = color.to_prophoto_rgb();
            [red, green, blue]
        }
        Space::Rec2020 => {
            let [red, green, blue, _] = color.to_rec2020();
            [red, green, blue]
        }
        Space::Lab => {
            let [lightness, a, b, _] = color.to_laba();
            [lightness, a, b]
        }
        Space::Oklab => {
            let [lightness, a, b, _] = color.to_oklaba();
            [lightness, a, b]
        }
        Space::XyzD50 => {
            let [x, y, z, _] = color.to_xyz_d50();
            [x, y, z]
        }
        Space::XyzD65 => {
            let [x, y, z, _] = color.to_xyz_d65();
            [x, y, z]
        }
        Space::Hsl => {
            let [hue, saturation, lightness, _] = color.to_hsla();
            [hue, saturation, lightness]
        }
        Space::Hwb => {
            let [hue, whiteness, blackness, _] = color.to_hwba();
            [hue, whiteness, blackness]
        }
        Space::Lch => {
            let [lightness, chroma, hue, _] = color.to_lcha();
            [lightness, chroma, hue.to_degrees()]
        }
        Space::Oklch => {
            let [lightness, chroma, hue, _] = color.to_oklcha();
            [lightness, chroma, hue.to_degrees()]
        }
    };
    (channels, alpha)
}

fn from_coordinates(space: Space, channels: [f32; 3], alpha: f32) -> csscolorparser::Color {
    let [first, second, third] = channels;
    match space {
        Space::Srgb => csscolorparser::Color::new(first, second, third, alpha),
        Space::SrgbLinear => csscolorparser::Color::from_linear_rgba(first, second, third, alpha),
        Space::DisplayP3 => csscolorparser::Color::from_display_p3(first, second, third, alpha),
        Space::DisplayP3Linear => {
            csscolorparser::Color::from_display_p3_linear(first, second, third, alpha)
        }
        Space::A98Rgb => csscolorparser::Color::from_a98_rgb(first, second, third, alpha),
        Space::ProphotoRgb => csscolorparser::Color::from_prophoto_rgb(first, second, third, alpha),
        Space::Rec2020 => csscolorparser::Color::from_rec2020(first, second, third, alpha),
        Space::Lab => csscolorparser::Color::from_laba(first, second, third, alpha),
        Space::Oklab => csscolorparser::Color::from_oklaba(first, second, third, alpha),
        Space::XyzD50 => csscolorparser::Color::from_xyz_d50(first, second, third, alpha),
        Space::XyzD65 => csscolorparser::Color::from_xyz_d65(first, second, third, alpha),
        Space::Hsl => csscolorparser::Color::from_hsla(first, second, third, alpha),
        Space::Hwb => csscolorparser::Color::from_hwba(first, second, third, alpha),
        Space::Lch => csscolorparser::Color::from_lcha(first, second, third.to_radians(), alpha),
        Space::Oklch => {
            csscolorparser::Color::from_oklcha(first, second, third.to_radians(), alpha)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_color_close(actual: Color, expected: Color, tolerance: f32) {
        for (name, actual, expected) in [
            ("red", actual.r, expected.r),
            ("green", actual.g, expected.g),
            ("blue", actual.b, expected.b),
            ("alpha", actual.a, expected.a),
        ] {
            assert!(
                (actual - expected).abs() <= tolerance,
                "{name}: expected {expected}, got {actual}"
            );
        }
    }

    #[test]
    fn parses_css_color_four_syntaxes() {
        assert_color_close(
            Color::parse("#f80"),
            Color::from_rgba8(255, 136, 0, 255),
            1e-4,
        );
        assert_color_close(
            Color::parse("#f808"),
            Color::from_rgba8(255, 136, 0, 136),
            1e-4,
        );
        assert_color_close(
            Color::parse("rgb(255, 0, 0)"),
            Color::linear(1.0, 0.0, 0.0, 1.0),
            1e-4,
        );
        assert_color_close(
            Color::parse("rgb(255 0 0 / 50%)"),
            Color::linear(1.0, 0.0, 0.0, 0.5),
            1e-4,
        );
        assert_color_close(
            Color::parse("hsl(120deg 100% 50%)"),
            Color::linear(0.0, 1.0, 0.0, 1.0),
            1e-3,
        );
        assert_color_close(
            Color::parse("hwb(0 0% 0%)"),
            Color::linear(1.0, 0.0, 0.0, 1.0),
            1e-3,
        );
        assert_color_close(
            Color::parse("transparent"),
            Color::linear(0.0, 0.0, 0.0, 0.0),
            1e-4,
        );
        assert_color_close(Color::parse("Red"), Color::linear(1.0, 0.0, 0.0, 1.0), 1e-4);
        assert!(Color::try_parse("not a color").is_none());
        assert!(Color::try_parse("").is_none());
    }

    #[test]
    fn parses_perceptual_and_wide_gamut_colors() {
        let oklch = Color::parse("oklch(62.8% 0.2577 29.23deg)");
        assert!(oklch.r > 0.9 && oklch.g < 0.1 && oklch.b < 0.1);
        let p3 = Color::parse("color(display-p3 1 0 0)");
        assert!(p3.r > 1.0, "display-p3 red exceeds sRGB gamut: {p3:?}");
        assert!(p3.g < 0.0 && p3.b < 0.0);
        let p3_linear = Color::parse("color(display-p3-linear 1 0 0)");
        assert!((p3_linear.r - 1.22494).abs() < 1e-3);
        let rec2020 = Color::parse("color(rec2020 1 0 0)");
        assert!(rec2020.r > 1.0);
        let relative = Color::parse("rgb(from red r g b / 50%)");
        assert_color_close(relative, Color::linear(1.0, 0.0, 0.0, 0.5), 1e-4);
    }

    #[test]
    fn mixes_colors_in_rectangular_and_polar_spaces() {
        let mixed = Color::parse("color-mix(in srgb, red, blue)");
        assert_color_close(mixed, Color::srgb(0.5, 0.0, 0.5, 1.0), 1e-4);
        let weighted = Color::parse("color-mix(in srgb, red 25%, blue)");
        assert_color_close(weighted, Color::srgb(0.25, 0.0, 0.75, 1.0), 1e-4);
        let default_space = Color::parse("color-mix(red, blue)");
        let oklab = Color::parse("color-mix(in oklab, red, blue)");
        assert_color_close(default_space, oklab, 1e-5);
        let faded = Color::parse("color-mix(in srgb, red 30%, blue 30%)");
        assert_color_close(faded, Color::srgb(0.5, 0.0, 0.5, 0.6), 1e-4);
        let list = Color::parse("color-mix(in srgb, red 50%, lime 25%, blue 25%)");
        assert_color_close(list, Color::srgb(0.5, 0.25, 0.25, 1.0), 1e-4);
    }

    #[test]
    fn mixes_polar_hues_with_direction_control() {
        let shorter = Color::parse("color-mix(in hsl, hsl(0 100% 50%), hsl(120 100% 50%))");
        assert_color_close(shorter, Color::srgb(1.0, 1.0, 0.0, 1.0), 1e-3);
        let longer =
            Color::parse("color-mix(in hsl longer hue, hsl(0 100% 50%), hsl(120 100% 50%))");
        assert_color_close(longer, Color::srgb(0.0, 0.0, 1.0, 1.0), 1e-3);
        let increasing =
            Color::parse("color-mix(in hsl increasing hue, hsl(30 100% 50%), hsl(190 100% 50%))");
        let decreasing =
            Color::parse("color-mix(in hsl decreasing hue, hsl(30 100% 50%), hsl(190 100% 50%))");
        let direct_shorter = Color::parse("color-mix(in hsl, hsl(30 100% 50%), hsl(190 100% 50%))");
        assert_color_close(increasing, direct_shorter, 1e-4);
        assert!(
            (increasing.r - decreasing.r).abs() > 0.1 || (increasing.g - decreasing.g).abs() > 0.1
        );
    }
}
