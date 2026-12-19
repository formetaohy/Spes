use crate::{Color, ColorScheme};
use csscolorparser::Color as ParseColor;

const CSS_WHITE_NITS: f32 = 203.0;
const HLG_SCALE: f32 = 3.7743;

pub(crate) fn parse(text: &str) -> Option<Color> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let lowered = text.to_ascii_lowercase();
    if lowered.contains("light-dark") || lowered.contains("contrast-color") {
        let light = parse_with_scheme(text, ColorScheme::Light)?;
        let dark = parse_with_scheme(text, ColorScheme::Dark)?;
        Some(Color::from_pair(light, dark))
    } else {
        parse_with_scheme(text, ColorScheme::Light)
    }
}

pub(crate) fn parse_with_scheme(text: &str, scheme: ColorScheme) -> Option<Color> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(arguments) = function_arguments(text, "light-dark") {
        let parts = split_top_level(arguments)?;
        if parts.len() != 2 {
            return None;
        }
        let chosen = match scheme {
            ColorScheme::Light => parts[0],
            ColorScheme::Dark => parts[1],
        };
        return parse_with_scheme(chosen, scheme);
    }
    if let Some(arguments) = function_arguments(text, "color-mix") {
        return parse_color_mix(arguments, scheme);
    }
    if let Some(arguments) = function_arguments(text, "contrast-color") {
        let parts = split_top_level(arguments)?;
        if parts.len() != 1 {
            return None;
        }
        let background = parse_with_scheme(parts[0], scheme)?.resolve(scheme);
        return Some(contrast_color(background));
    }
    parse_operand(text, scheme).map(|parsed| parsed.to_color())
}

fn contrast_color(background: Color) -> Color {
    let luminance = relative_luminance(background);
    let white = (relative_luminance(Color::WHITE) + 0.05) / (luminance + 0.05);
    let black = (luminance + 0.05) / (relative_luminance(Color::BLACK) + 0.05);
    if white >= black {
        Color::WHITE
    } else {
        Color::BLACK
    }
}

fn relative_luminance(color: Color) -> f32 {
    0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b
}

fn function_arguments<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let (found, arguments) = function_name_arguments(text)?;
    found
        .trim_end()
        .eq_ignore_ascii_case(name)
        .then_some(arguments)
}

fn function_name_arguments(text: &str) -> Option<(&str, &str)> {
    let open = text.find('(')?;
    if !text.ends_with(')') {
        return None;
    }
    let name = &text[..open];
    if name.trim().is_empty() || name.contains(|c: char| c.is_whitespace() || c == ')') {
        return None;
    }
    let mut depth = 0i32;
    for (index, character) in text.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
                if depth == 0 && index != text.len() - 1 {
                    return None;
                }
            }
            _ => {}
        }
    }
    (depth == 0).then_some((name, &text[open + 1..text.len() - 1]))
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

fn has_top_level_comma(text: &str) -> bool {
    let mut depth = 0u32;
    for character in text.chars() {
        match character {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

fn split_tokens(source: &str) -> Option<Vec<&str>> {
    let mut tokens = Vec::new();
    let mut depth = 0u32;
    let mut start: Option<usize> = None;
    for (index, character) in source.char_indices() {
        match character {
            '(' => {
                depth += 1;
                start.get_or_insert(index);
            }
            ')' => {
                depth = depth.checked_sub(1)?;
                start.get_or_insert(index);
            }
            c if c.is_whitespace() && depth == 0 => {
                if let Some(begin) = start.take() {
                    tokens.push(&source[begin..index]);
                }
            }
            c if c == ',' && depth == 0 => return None,
            _ => {
                start.get_or_insert(index);
            }
        }
    }
    if depth != 0 {
        return None;
    }
    if let Some(begin) = start {
        tokens.push(&source[begin..]);
    }
    Some(tokens)
}

fn split_modern_alpha(source: &str) -> Option<(&str, Option<&str>)> {
    let mut depth = 0u32;
    let mut slash = None;
    for (index, character) in source.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            '/' if depth == 0 => {
                if slash.is_some() {
                    return None;
                }
                slash = Some(index);
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    match slash {
        Some(index) => {
            let body = source[..index].trim();
            let alpha = source[index + 1..].trim();
            if body.is_empty() || alpha.is_empty() {
                return None;
            }
            Some((body, Some(alpha)))
        }
        None => Some((source.trim(), None)),
    }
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
    Rec2100Pq,
    Rec2100Hlg,
    Rec2100Linear,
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
            "rec2100-pq" => Self::Rec2100Pq,
            "rec2100-hlg" => Self::Rec2100Hlg,
            "rec2100-linear" => Self::Rec2100Linear,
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

    fn allowed_in_color_function(self) -> bool {
        matches!(
            self,
            Self::Srgb
                | Self::SrgbLinear
                | Self::DisplayP3
                | Self::DisplayP3Linear
                | Self::A98Rgb
                | Self::ProphotoRgb
                | Self::Rec2020
                | Self::Rec2100Pq
                | Self::Rec2100Hlg
                | Self::Rec2100Linear
                | Self::XyzD50
                | Self::XyzD65
        )
    }

    fn categories(self) -> [Option<Category>; 3] {
        match self {
            Self::Srgb
            | Self::SrgbLinear
            | Self::DisplayP3
            | Self::DisplayP3Linear
            | Self::A98Rgb
            | Self::ProphotoRgb
            | Self::Rec2020
            | Self::Rec2100Pq
            | Self::Rec2100Hlg
            | Self::Rec2100Linear
            | Self::XyzD50
            | Self::XyzD65 => [
                Some(Category::Reds),
                Some(Category::Greens),
                Some(Category::Blues),
            ],
            Self::Lab | Self::Oklab => [
                Some(Category::Lightness),
                Some(Category::OpponentA),
                Some(Category::OpponentB),
            ],
            Self::Lch | Self::Oklch => [
                Some(Category::Lightness),
                Some(Category::Colorfulness),
                Some(Category::Hue),
            ],
            Self::Hsl => [
                Some(Category::Hue),
                Some(Category::Colorfulness),
                Some(Category::Lightness),
            ],
            Self::Hwb => [Some(Category::Hue), None, None],
        }
    }

    fn component_keyword(self, index: usize) -> &'static str {
        match self {
            Self::Srgb
            | Self::SrgbLinear
            | Self::DisplayP3
            | Self::DisplayP3Linear
            | Self::A98Rgb
            | Self::ProphotoRgb
            | Self::Rec2020
            | Self::Rec2100Pq
            | Self::Rec2100Hlg
            | Self::Rec2100Linear => ["r", "g", "b"][index],
            Self::XyzD50 | Self::XyzD65 => ["x", "y", "z"][index],
            Self::Lab | Self::Oklab => ["l", "a", "b"][index],
            Self::Lch | Self::Oklch => ["l", "c", "h"][index],
            Self::Hsl => ["h", "s", "l"][index],
            Self::Hwb => ["h", "w", "b"][index],
        }
    }

    fn slot_is_hue(self, slot: usize) -> bool {
        match self {
            Self::Hsl | Self::Hwb => slot == 0,
            Self::Lch | Self::Oklch => slot == 2,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Category {
    Reds,
    Greens,
    Blues,
    Lightness,
    Colorfulness,
    Hue,
    OpponentA,
    OpponentB,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ParsedColor {
    space: Space,
    coords: [Option<f32>; 3],
    alpha: Option<f32>,
}

impl ParsedColor {
    fn from_linear(color: Color) -> Self {
        Self {
            space: Space::SrgbLinear,
            coords: [Some(color.r), Some(color.g), Some(color.b)],
            alpha: Some(color.a),
        }
    }

    fn to_color(self) -> Color {
        let coords = [
            self.coords[0].unwrap_or(0.0),
            self.coords[1].unwrap_or(0.0),
            self.coords[2].unwrap_or(0.0),
        ];
        let linear = linear_rgb_of_coords(self.space, coords);
        let alpha = self.alpha.unwrap_or(0.0).clamp(0.0, 1.0);
        Color::linear(linear[0], linear[1], linear[2], alpha)
    }

    fn converted_to(self, target: Space) -> ([Option<f32>; 3], Option<f32>) {
        if self.space == target {
            let mut coords = self.coords;
            mark_powerless_hue(target, &mut coords);
            return (coords, self.alpha);
        }
        let source_filled = [
            self.coords[0].unwrap_or(0.0),
            self.coords[1].unwrap_or(0.0),
            self.coords[2].unwrap_or(0.0),
        ];
        let linear = linear_rgb_of_coords(self.space, source_filled);
        let converted = coords_from_linear(linear, target);
        let mut coords = converted.map(Some);
        let source_categories = self.space.categories();
        let target_categories = target.categories();
        let source_missing = self.coords.map(|component| component.is_none());
        for (target_index, target_category) in target_categories.iter().enumerate() {
            if let Some(category) = target_category
                && let Some(source_index) = source_categories
                    .iter()
                    .position(|candidate| candidate.as_ref() == Some(category))
                && source_missing[source_index]
            {
                coords[target_index] = None;
            }
        }
        let source_remaining: Vec<usize> = (0..3)
            .filter(|index| {
                !source_categories[*index]
                    .as_ref()
                    .is_some_and(|category| target_categories.contains(&Some(*category)))
            })
            .collect();
        let target_remaining: Vec<usize> = (0..3)
            .filter(|index| {
                !target_categories[*index]
                    .as_ref()
                    .is_some_and(|category| source_categories.contains(&Some(*category)))
            })
            .collect();
        if !source_remaining.is_empty()
            && source_remaining.iter().all(|index| source_missing[*index])
        {
            for index in target_remaining {
                coords[index] = None;
            }
        }
        mark_powerless_hue(target, &mut coords);
        (coords, self.alpha)
    }
}

fn mark_powerless_hue(space: Space, coords: &mut [Option<f32>; 3]) {
    match space {
        Space::Hsl if coords[1].is_none_or(|saturation| saturation.abs() <= 1e-6) => {
            coords[0] = None;
        }
        Space::Hwb => {
            if let (Some(whiteness), Some(blackness)) = (coords[1], coords[2])
                && whiteness + blackness >= 1.0 - 1e-6
            {
                coords[0] = None;
            }
        }
        Space::Lch | Space::Oklch if coords[1].is_none_or(|chroma| chroma.abs() <= 1e-4) => {
            coords[2] = None;
        }
        _ => {}
    }
}

fn linear_rgb_of_coords(space: Space, coords: [f32; 3]) -> [f32; 3] {
    let [first, second, third] = coords;
    match space {
        Space::Srgb => {
            let color = ParseColor::new(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::SrgbLinear => [first, second, third],
        Space::DisplayP3 => {
            let color = ParseColor::from_display_p3(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::DisplayP3Linear => {
            let color = ParseColor::from_display_p3_linear(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::A98Rgb => {
            let color = ParseColor::from_a98_rgb(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::ProphotoRgb => {
            let color = ParseColor::from_prophoto_rgb(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::Rec2020 => {
            let color = ParseColor::from_rec2020(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::Rec2100Pq => {
            let linear = coords.map(pq_decode_css);
            crate::bt2020_to_srgb(linear)
        }
        Space::Rec2100Hlg => {
            let linear = coords.map(hlg_decode_css);
            crate::bt2020_to_srgb(linear)
        }
        Space::Rec2100Linear => crate::bt2020_to_srgb(coords),
        Space::Lab => {
            let color = ParseColor::from_laba(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::Oklab => {
            let color = ParseColor::from_oklaba(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::XyzD50 => {
            let color = ParseColor::from_xyz_d50(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::XyzD65 => {
            let color = ParseColor::from_xyz_d65(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::Hsl => {
            let color = ParseColor::from_hsla(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::Hwb => {
            let color = ParseColor::from_hwba(first, second, third, 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::Lch => {
            let color = ParseColor::from_lcha(first, second, third.to_radians(), 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
        Space::Oklch => {
            let color = ParseColor::from_oklcha(first, second, third.to_radians(), 1.0);
            let [red, green, blue, _] = color.to_linear_rgba();
            [red, green, blue]
        }
    }
}

fn coords_from_linear(linear: [f32; 3], space: Space) -> [f32; 3] {
    let [red, green, blue] = linear;
    let encoded = ParseColor::from_linear_rgba(red, green, blue, 1.0);
    match space {
        Space::Srgb => [encoded.r, encoded.g, encoded.b],
        Space::SrgbLinear => [red, green, blue],
        Space::DisplayP3 => {
            let [x, y, z, _] = encoded.to_display_p3();
            [x, y, z]
        }
        Space::DisplayP3Linear => {
            let [x, y, z, _] = encoded.to_display_p3_linear();
            [x, y, z]
        }
        Space::A98Rgb => {
            let [x, y, z, _] = encoded.to_a98_rgb();
            [x, y, z]
        }
        Space::ProphotoRgb => {
            let [x, y, z, _] = encoded.to_prophoto_rgb();
            [x, y, z]
        }
        Space::Rec2020 => {
            let [x, y, z, _] = encoded.to_rec2020();
            [x, y, z]
        }
        Space::Rec2100Pq => {
            let bt2020 = crate::srgb_to_bt2020(linear);
            bt2020.map(|value| crate::pq_oetf((value * CSS_WHITE_NITS / 10_000.0).clamp(0.0, 1.0)))
        }
        Space::Rec2100Hlg => {
            let bt2020 = crate::srgb_to_bt2020(linear);
            bt2020.map(hlg_encode_css)
        }
        Space::Rec2100Linear => crate::srgb_to_bt2020(linear),
        Space::Lab => {
            let [l, a, b, _] = encoded.to_laba();
            [l, a, b]
        }
        Space::Oklab => {
            let [l, a, b, _] = encoded.to_oklaba();
            [l, a, b]
        }
        Space::XyzD50 => {
            let [x, y, z, _] = encoded.to_xyz_d50();
            [x, y, z]
        }
        Space::XyzD65 => {
            let [x, y, z, _] = encoded.to_xyz_d65();
            [x, y, z]
        }
        Space::Hsl => {
            let [h, s, l, _] = encoded.to_hsla();
            [h, s, l]
        }
        Space::Hwb => {
            let [h, w, b, _] = encoded.to_hwba();
            [h, w, b]
        }
        Space::Lch => {
            let [l, c, h, _] = encoded.to_lcha();
            [l, c, h.to_degrees()]
        }
        Space::Oklch => {
            let [l, c, h, _] = encoded.to_oklcha();
            [l, c, h.to_degrees()]
        }
    }
}

fn pq_decode_css(encoded: f32) -> f32 {
    crate::pq_oetf_inverse(encoded.clamp(0.0, 1.0)) * 10_000.0 / CSS_WHITE_NITS
}

fn hlg_decode_css(encoded: f32) -> f32 {
    const A: f32 = 0.17883277;
    const B: f32 = 0.28466892;
    const C: f32 = 0.559_910_7;
    let encoded = encoded.clamp(0.0, 1.0);
    if encoded <= 0.5 {
        encoded * encoded / 3.0 * HLG_SCALE
    } else {
        (((encoded - C) / A).exp() + B) / 12.0 * HLG_SCALE
    }
}

fn hlg_encode_css(linear: f32) -> f32 {
    const A: f32 = 0.17883277;
    const B: f32 = 0.28466892;
    const C: f32 = 0.559_910_7;
    let scaled = linear / HLG_SCALE;
    if scaled <= 1.0 / 12.0 {
        (3.0 * scaled).max(0.0).sqrt()
    } else {
        A * (12.0 * scaled - B).ln() + C
    }
}

#[derive(Clone, Copy, Debug)]
enum Scalar {
    Number(f32),
    Percent(f32),
}

fn parse_number(text: &str) -> Option<f32> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
}

fn parse_scalar(token: &str) -> Option<Option<Scalar>> {
    let token = token.trim();
    if token.eq_ignore_ascii_case("none") {
        return Some(None);
    }
    if let Some(number) = token.strip_suffix('%') {
        return parse_number(number).map(|value| Some(Scalar::Percent(value)));
    }
    parse_number(token).map(|value| Some(Scalar::Number(value)))
}

fn parse_angle(token: &str) -> Option<Option<f32>> {
    let token = token.trim();
    if token.eq_ignore_ascii_case("none") {
        return Some(None);
    }
    let value = if let Some(number) = token.strip_suffix("deg") {
        parse_number(number)?
    } else if let Some(number) = token.strip_suffix("rad") {
        parse_number(number)?.to_degrees()
    } else if let Some(number) = token.strip_suffix("grad") {
        parse_number(number)? * 0.9
    } else if let Some(number) = token.strip_suffix("turn") {
        parse_number(number)? * 360.0
    } else {
        parse_number(token)?
    };
    Some(Some(value))
}

fn parse_absolute_component(space: Space, slot: usize, token: &str) -> Option<Option<f32>> {
    if space.slot_is_hue(slot) {
        return parse_angle(token);
    }
    let scalar = match parse_scalar(token)? {
        Some(scalar) => scalar,
        None => return Some(None),
    };
    let value = match space {
        Space::Srgb => match scalar {
            Scalar::Number(value) => (value / 255.0).clamp(0.0, 1.0),
            Scalar::Percent(value) => (value / 100.0).clamp(0.0, 1.0),
        },
        Space::Hsl => match scalar {
            Scalar::Number(value) => (value / 100.0).clamp(0.0, 1.0),
            Scalar::Percent(value) => (value / 100.0).clamp(0.0, 1.0),
        },
        Space::Hwb => match scalar {
            Scalar::Number(value) => value / 100.0,
            Scalar::Percent(value) => value / 100.0,
        },
        Space::Lab => match (slot, scalar) {
            (0, Scalar::Number(value)) => value.clamp(0.0, 100.0),
            (0, Scalar::Percent(value)) => value.clamp(0.0, 100.0),
            (_, Scalar::Number(value)) => value,
            (_, Scalar::Percent(value)) => value * 1.25,
        },
        Space::Lch => match (slot, scalar) {
            (0, Scalar::Number(value)) => value.clamp(0.0, 100.0),
            (0, Scalar::Percent(value)) => value.clamp(0.0, 100.0),
            (1, Scalar::Number(value)) => value.max(0.0),
            (1, Scalar::Percent(value)) => (value * 1.5).max(0.0),
            _ => unreachable!("the hue slot was handled above"),
        },
        Space::Oklab => match (slot, scalar) {
            (0, Scalar::Number(value)) => value.clamp(0.0, 1.0),
            (0, Scalar::Percent(value)) => (value / 100.0).clamp(0.0, 1.0),
            (_, Scalar::Number(value)) => value,
            (_, Scalar::Percent(value)) => value * 0.004,
        },
        Space::Oklch => match (slot, scalar) {
            (0, Scalar::Number(value)) => value.clamp(0.0, 1.0),
            (0, Scalar::Percent(value)) => (value / 100.0).clamp(0.0, 1.0),
            (1, Scalar::Number(value)) => value.max(0.0),
            (1, Scalar::Percent(value)) => (value * 0.004).max(0.0),
            _ => unreachable!("the hue slot was handled above"),
        },
        _ => return None,
    };
    Some(Some(value))
}

fn parse_absolute_color_space_component(token: &str) -> Option<Option<f32>> {
    let scalar = match parse_scalar(token)? {
        Some(scalar) => scalar,
        None => return Some(None),
    };
    Some(Some(match scalar {
        Scalar::Number(value) => value,
        Scalar::Percent(value) => value / 100.0,
    }))
}

fn relative_keyword(
    token: &str,
    coords: &[Option<f32>; 3],
    alpha: Option<f32>,
    space: Space,
) -> Option<Option<f32>> {
    if token.eq_ignore_ascii_case("alpha") {
        return Some(alpha);
    }
    for (index, component) in coords.iter().enumerate() {
        if token.eq_ignore_ascii_case(space.component_keyword(index)) {
            return Some(*component);
        }
    }
    None
}

#[derive(Clone, Copy)]
struct RelativeContext<'a> {
    coords: &'a [Option<f32>; 3],
    alpha: Option<f32>,
    space: Space,
}

fn parse_alpha_token(token: &str, relative: Option<RelativeContext<'_>>) -> Option<Option<f32>> {
    if let Some(context) = relative
        && let Some(value) = relative_keyword(token, context.coords, context.alpha, context.space)
    {
        return Some(value.map(|value| value.clamp(0.0, 1.0)));
    }
    match parse_scalar(token)? {
        Some(Scalar::Number(value)) => Some(Some(value.clamp(0.0, 1.0))),
        Some(Scalar::Percent(value)) => Some(Some((value / 100.0).clamp(0.0, 1.0))),
        None => Some(None),
    }
}

fn parse_custom_function(name: &str, arguments: &str, scheme: ColorScheme) -> Option<ParsedColor> {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "rgb" | "rgba" => {
            if has_top_level_comma(arguments) {
                parse_legacy(Space::Srgb, arguments)
            } else {
                parse_modern(Space::Srgb, arguments, scheme)
            }
        }
        "hsl" | "hsla" => {
            if has_top_level_comma(arguments) {
                parse_legacy(Space::Hsl, arguments)
            } else {
                parse_modern(Space::Hsl, arguments, scheme)
            }
        }
        "hwb" | "hwba" => {
            if has_top_level_comma(arguments) {
                parse_legacy(Space::Hwb, arguments)
            } else {
                parse_modern(Space::Hwb, arguments, scheme)
            }
        }
        "lab" => parse_modern(Space::Lab, arguments, scheme),
        "lch" => parse_modern(Space::Lch, arguments, scheme),
        "oklab" => parse_modern(Space::Oklab, arguments, scheme),
        "oklch" => parse_modern(Space::Oklch, arguments, scheme),
        "color" => parse_color_function(arguments, scheme),
        _ => None,
    }
}

fn parse_modern(space: Space, arguments: &str, scheme: ColorScheme) -> Option<ParsedColor> {
    if has_top_level_comma(arguments) {
        return None;
    }
    let (body, alpha_token) = split_modern_alpha(arguments)?;
    let tokens = split_tokens(body)?;
    let mut index = 0usize;
    let mut relative_origin = None;
    if tokens
        .first()
        .is_some_and(|token| token.eq_ignore_ascii_case("from"))
    {
        let origin = parse_operand(tokens.get(1)?, scheme)?;
        relative_origin = Some(origin);
        index = 2;
    }
    let components = tokens.get(index..)?;
    if components.len() != 3 {
        return None;
    }
    let converted = relative_origin.map(|origin| origin.converted_to(space));
    let relative_context = converted.as_ref().map(|(coords, alpha)| RelativeContext {
        coords,
        alpha: *alpha,
        space,
    });
    let mut coords = [None; 3];
    for slot in 0..3 {
        let token = components[slot];
        if let Some(context) = relative_context
            && let Some(value) =
                relative_keyword(token, context.coords, context.alpha, context.space)
        {
            coords[slot] = value;
            continue;
        }
        coords[slot] = parse_absolute_component(space, slot, token)?;
    }
    let alpha = match alpha_token {
        Some(token) => parse_alpha_token(token, relative_context)?,
        None => relative_context.map_or(Some(1.0), |context| context.alpha),
    };
    Some(ParsedColor {
        space,
        coords,
        alpha,
    })
}

fn parse_legacy(space: Space, arguments: &str) -> Option<ParsedColor> {
    let parts = split_top_level(arguments)?;
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let mut coords = [None; 3];
    for slot in 0..3 {
        let token = parts[slot];
        if space.slot_is_hue(slot) {
            coords[slot] = Some(parse_angle(token)??);
        } else {
            let scalar = parse_scalar(token)??;
            let value = match space {
                Space::Srgb => match scalar {
                    Scalar::Number(value) => (value / 255.0).clamp(0.0, 1.0),
                    Scalar::Percent(value) => (value / 100.0).clamp(0.0, 1.0),
                },
                Space::Hsl => match scalar {
                    Scalar::Number(value) => (value / 100.0).clamp(0.0, 1.0),
                    Scalar::Percent(value) => (value / 100.0).clamp(0.0, 1.0),
                },
                Space::Hwb => match scalar {
                    Scalar::Number(value) => value / 100.0,
                    Scalar::Percent(value) => value / 100.0,
                },
                _ => return None,
            };
            coords[slot] = Some(value);
        }
    }
    let alpha = if parts.len() == 4 {
        let token = parts[3];
        if token.eq_ignore_ascii_case("none") {
            return None;
        }
        Some(match parse_scalar(token)?? {
            Scalar::Number(value) => value.clamp(0.0, 1.0),
            Scalar::Percent(value) => (value / 100.0).clamp(0.0, 1.0),
        })
    } else {
        Some(1.0)
    };
    Some(ParsedColor {
        space,
        coords,
        alpha,
    })
}

fn parse_color_function(arguments: &str, scheme: ColorScheme) -> Option<ParsedColor> {
    if has_top_level_comma(arguments) {
        return None;
    }
    let (body, alpha_token) = split_modern_alpha(arguments)?;
    let tokens = split_tokens(body)?;
    let mut index = 0usize;
    let mut relative_origin = None;
    if tokens
        .first()
        .is_some_and(|token| token.eq_ignore_ascii_case("from"))
    {
        let origin = parse_operand(tokens.get(1)?, scheme)?;
        relative_origin = Some(origin);
        index = 2;
    }
    let space = Space::parse(tokens.get(index)?)?;
    if !space.allowed_in_color_function() {
        return None;
    }
    let components = tokens.get(index + 1..)?;
    if components.len() != 3 {
        return None;
    }
    let converted = relative_origin.map(|origin| origin.converted_to(space));
    let relative_context = converted.as_ref().map(|(coords, alpha)| RelativeContext {
        coords,
        alpha: *alpha,
        space,
    });
    let mut coords = [None; 3];
    for slot in 0..3 {
        let token = components[slot];
        if let Some(context) = relative_context
            && let Some(value) =
                relative_keyword(token, context.coords, context.alpha, context.space)
        {
            coords[slot] = value;
            continue;
        }
        coords[slot] = parse_absolute_color_space_component(token)?;
    }
    let alpha = match alpha_token {
        Some(token) => parse_alpha_token(token, relative_context)?,
        None => relative_context.map_or(Some(1.0), |context| context.alpha),
    };
    Some(ParsedColor {
        space,
        coords,
        alpha,
    })
}

fn parse_operand(text: &str, scheme: ColorScheme) -> Option<ParsedColor> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let lowered = text.to_ascii_lowercase();
    if let Some(arguments) = function_arguments(text, "light-dark") {
        let parts = split_top_level(arguments)?;
        if parts.len() != 2 {
            return None;
        }
        let chosen = match scheme {
            ColorScheme::Light => parts[0],
            ColorScheme::Dark => parts[1],
        };
        let color = parse_with_scheme(chosen, scheme)?;
        return Some(ParsedColor::from_linear(color));
    }
    if let Some(arguments) = function_arguments(text, "color-mix") {
        let color = parse_color_mix(arguments, scheme)?;
        return Some(ParsedColor::from_linear(color));
    }
    if let Some(arguments) = function_arguments(text, "contrast-color") {
        let parts = split_top_level(arguments)?;
        if parts.len() != 1 {
            return None;
        }
        let background = parse_with_scheme(parts[0], scheme)?.resolve(scheme);
        return Some(ParsedColor::from_linear(contrast_color(background)));
    }
    if let Some((name, arguments)) = function_name_arguments(text) {
        let lower = name.trim().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "rgb"
                | "rgba"
                | "hsl"
                | "hsla"
                | "hwb"
                | "hwba"
                | "lab"
                | "lch"
                | "oklab"
                | "oklch"
                | "color"
        ) {
            if let Some(parsed) = parse_custom_function(name.trim(), arguments, scheme) {
                return Some(parsed);
            }
            if contains_none(&lowered)
                || lowered.contains("rec2100")
                || lowered.contains("light-dark")
            {
                return None;
            }
        }
    }
    if contains_none(&lowered) || lowered.contains("rec2100") || lowered.contains("light-dark") {
        return None;
    }
    let parsed = csscolorparser::parse(text).ok()?;
    let [red, green, blue, alpha] = parsed.to_linear_rgba();
    Some(ParsedColor {
        space: Space::SrgbLinear,
        coords: [Some(red), Some(green), Some(blue)],
        alpha: Some(alpha.clamp(0.0, 1.0)),
    })
}

fn contains_none(lowered: &str) -> bool {
    lowered
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '-')
        .any(|token| token == "none")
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

fn parse_interpolation(tokens: &[&str]) -> Option<Interpolation> {
    let space = Space::parse(tokens.first()?)?;
    let hue = if space.is_polar() {
        match &tokens[1..] {
            [] => HueMethod::Shorter,
            [method, hue] if hue.eq_ignore_ascii_case("hue") => HueMethod::parse(method)?,
            _ => return None,
        }
    } else {
        if tokens.len() != 1 {
            return None;
        }
        HueMethod::Shorter
    };
    Some(Interpolation { space, hue })
}

fn parse_color_mix(arguments: &str, scheme: ColorScheme) -> Option<Color> {
    let parts = split_top_level(arguments)?;
    let first_tokens: Vec<&str> = parts[0].split_whitespace().collect();
    let (interpolation, color_start) = if first_tokens
        .first()
        .is_some_and(|token| token.eq_ignore_ascii_case("in"))
    {
        (parse_interpolation(&first_tokens[1..])?, 1usize)
    } else {
        (Interpolation::default(), 0usize)
    };
    let color_parts = &parts[color_start..];
    if color_parts.is_empty() {
        return None;
    }
    let mut operands = Vec::with_capacity(color_parts.len());
    for part in color_parts {
        let (color_text, percentage) = split_percentage(part)?;
        let parsed = parse_operand(color_text, scheme)?;
        operands.push((parsed, percentage));
    }
    if operands.len() == 1 {
        return Some(operands[0].0.to_color());
    }
    let percentages: Vec<Option<f32>> = operands.iter().map(|(_, p)| *p).collect();
    let (weights, alpha_multiplier) = mix_weights(&percentages)?;
    mix_colors(interpolation, &operands, &weights, alpha_multiplier)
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
    if let Some(number) = tail.strip_suffix('%') {
        let percentage: f32 = parse_number(number)?;
        return Some((head.trim_end(), Some(percentage.clamp(0.0, 100.0))));
    }
    Some((part, None))
}

fn mix_weights(percentages: &[Option<f32>]) -> Option<(Vec<f32>, f32)> {
    let count = percentages.len();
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

fn fill_missing(values: &[Option<f32>], weights: &[f32]) -> Option<f32> {
    let mut weighted = 0.0_f32;
    let mut weight_sum = 0.0_f32;
    let mut plain = 0.0_f32;
    let mut count = 0usize;
    for (value, weight) in values.iter().zip(weights) {
        if let Some(value) = *value {
            weighted += value * *weight;
            weight_sum += *weight;
            plain += value;
            count += 1;
        }
    }
    if count == 0 {
        None
    } else if weight_sum > 0.0 {
        Some(weighted / weight_sum)
    } else {
        Some(plain / count as f32)
    }
}

fn mix_colors(
    interpolation: Interpolation,
    operands: &[(ParsedColor, Option<f32>)],
    weights: &[f32],
    alpha_multiplier: f32,
) -> Option<Color> {
    let space = interpolation.space;
    let converted: Vec<([Option<f32>; 3], Option<f32>)> = operands
        .iter()
        .map(|(operand, _)| operand.converted_to(space))
        .collect();
    let mut coords: Vec<[Option<f32>; 3]> = converted.iter().map(|(c, _)| *c).collect();
    let mut result_missing = [false; 3];
    for component in 0..3 {
        let values: Vec<Option<f32>> = coords.iter().map(|values| values[component]).collect();
        let replacement = fill_missing(&values, weights);
        if replacement.is_none() {
            result_missing[component] = true;
        }
        for (values, value) in coords.iter_mut().zip(values.iter()) {
            if value.is_none() {
                values[component] = replacement;
            }
        }
    }
    let mut alphas: Vec<Option<f32>> = converted.iter().map(|(_, alpha)| *alpha).collect();
    let original_alphas = alphas.clone();
    let alpha_replacement = fill_missing(&original_alphas, weights);
    for (alpha, original) in alphas.iter_mut().zip(original_alphas.iter()) {
        if original.is_none() {
            *alpha = alpha_replacement;
        }
    }
    let alpha_sum: f32 = alphas
        .iter()
        .enumerate()
        .map(|(index, alpha)| alpha.unwrap_or(0.0) * weights[index])
        .sum();
    let result_alpha = if alpha_replacement.is_none() {
        None
    } else {
        Some((alpha_sum * alpha_multiplier).clamp(0.0, 1.0))
    };
    if alpha_sum <= 0.0 {
        return Some(Color::linear(0.0, 0.0, 0.0, 0.0));
    }
    let mut result = [None; 3];
    let hue_index = space.is_polar().then(|| space.hue_index());
    for component in 0..3 {
        if Some(component) == hue_index {
            continue;
        }
        if result_missing[component] {
            continue;
        }
        let sum: f32 = coords
            .iter()
            .enumerate()
            .map(|(index, values)| {
                values[component].unwrap_or(0.0) * alphas[index].unwrap_or(0.0) * weights[index]
            })
            .sum();
        result[component] = Some(sum / alpha_sum);
    }
    if let Some(hue_index) = hue_index {
        let reference = coords
            .iter()
            .enumerate()
            .find(|(index, values)| weights[*index] > 0.0 && values[hue_index].is_some())
            .map(|(index, values)| (index, values[hue_index].expect("the hue exists")));
        if let Some((reference_index, reference_hue)) = reference {
            let mut hue_sum = 0.0_f32;
            for (index, values) in coords.iter().enumerate() {
                if weights[index] <= 0.0 {
                    continue;
                }
                let hue = values[hue_index].unwrap_or(reference_hue);
                let delta = if index == reference_index {
                    0.0
                } else {
                    hue_delta(reference_hue, hue, interpolation.hue)
                };
                hue_sum += delta * weights[index];
            }
            result[hue_index] = Some((reference_hue + hue_sum).rem_euclid(360.0));
        }
    }
    let mixed = ParsedColor {
        space,
        coords: result,
        alpha: result_alpha,
    };
    Some(mixed.to_color())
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
    fn parses_rec2100_hdr_colors() {
        let diffuse = Color::parse("color(rec2100-pq 0.58069 0.58069 0.58069)");
        assert_color_close(diffuse, Color::WHITE, 3e-3);
        let peak = Color::parse("color(rec2100-pq 1 1 1)");
        assert!(peak.r > 20.0);
        let hlg_white = Color::parse("color(rec2100-hlg 0.75 0.75 0.75)");
        assert_color_close(hlg_white, Color::WHITE, 3e-3);
        let linear = Color::parse("color(rec2100-linear 1 1 1)");
        assert_color_close(linear, Color::WHITE, 1e-3);
        let relative = Color::parse("color(from color(rec2100-linear 1 0 0) rec2100-linear r g b)");
        assert!(relative.r > 1.5);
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

    #[test]
    fn color_mix_handles_missing_components_and_powerless_hues() {
        let carried = Color::parse("color-mix(in srgb, rgb(none 255 0), rgb(255 none 0))");
        assert_color_close(carried, Color::srgb(1.0, 1.0, 0.0, 1.0), 1e-4);
        let both_missing = Color::parse("color-mix(in srgb, rgb(none 0 0), rgb(none 255 0))");
        assert_color_close(both_missing, Color::srgb(0.0, 0.5, 0.0, 1.0), 1e-4);
        let white_green = Color::parse("color-mix(in hsl, white 50%, hsl(120 100% 50%) 50%)");
        assert!(white_green.g > white_green.r && white_green.g > white_green.b);
        let oklch =
            Color::parse("color-mix(in oklch, oklch(none 0.2 100deg), oklch(0.5 0.1 none))");
        let expected: [f32; 3] = [0.5, 0.15, 100.0];
        let [l, c, h, _] = ParseColor::from_linear_rgba(oklch.r, oklch.g, oklch.b, 1.0).to_oklcha();
        assert!((l - expected[0]).abs() < 1e-3);
        assert!((c - expected[1]).abs() < 1e-3);
        assert!((h.to_degrees() - expected[2]).abs() < 1e-2);
    }

    #[test]
    fn light_dark_resolves_against_the_requested_scheme() {
        let color = Color::parse("light-dark(red, blue)");
        assert!(color.is_scheme_dependent());
        assert_color_close(
            color.resolve(ColorScheme::Light),
            Color::linear(1.0, 0.0, 0.0, 1.0),
            1e-4,
        );
        assert_color_close(
            color.resolve(ColorScheme::Dark),
            Color::linear(0.0, 0.0, 1.0, 1.0),
            1e-4,
        );
        let nested = Color::parse("color-mix(in srgb, light-dark(red, blue), white)");
        assert!(nested.is_scheme_dependent());
        assert_color_close(
            nested.resolve(ColorScheme::Light),
            Color::srgb(1.0, 0.5, 0.5, 1.0),
            1e-3,
        );
        assert_color_close(
            nested.resolve(ColorScheme::Dark),
            Color::srgb(0.5, 0.5, 1.0, 1.0),
            1e-3,
        );
        let mixed = Color::lerp(
            Color::parse("light-dark(red, blue)"),
            Color::parse("light-dark(blue, red)"),
            0.5,
        );
        assert_color_close(
            mixed.resolve(ColorScheme::Light),
            Color::linear(0.5, 0.0, 0.5, 1.0),
            1e-4,
        );
        assert_color_close(
            mixed.resolve(ColorScheme::Dark),
            Color::linear(0.5, 0.0, 0.5, 1.0),
            1e-4,
        );
    }

    #[test]
    fn contrast_color_picks_black_or_white_for_scheme_dependent_backgrounds() {
        assert_eq!(
            Color::parse("contrast-color(#ffffff)").to_rgba8(),
            [0, 0, 0, 255]
        );
        assert_eq!(
            Color::parse("contrast-color(#ff0000)").to_rgba8(),
            [0, 0, 0, 255]
        );
        assert_eq!(
            Color::parse("contrast-color(#008000)").to_rgba8(),
            [255, 255, 255, 255]
        );
        assert_eq!(
            Color::parse("contrast-color(#767676)").to_rgba8(),
            [0, 0, 0, 255]
        );
        assert_eq!(
            Color::parse("contrast-color(#757575)").to_rgba8(),
            [255, 255, 255, 255]
        );
        let adaptive = Color::parse("contrast-color(light-dark(#ffffff, #000000))");
        assert!(adaptive.is_scheme_dependent());
        assert_eq!(
            adaptive.resolve(ColorScheme::Light).to_rgba8(),
            [0, 0, 0, 255]
        );
        assert_eq!(
            adaptive.resolve(ColorScheme::Dark).to_rgba8(),
            [255, 255, 255, 255]
        );
        let mixed = Color::parse("color-mix(in srgb, contrast-color(white), black 50%)");
        assert_eq!(mixed.to_rgba8(), [0, 0, 0, 255]);
        let invalid = Color::try_parse("contrast-color(red, blue)");
        assert!(invalid.is_none());
    }
}
