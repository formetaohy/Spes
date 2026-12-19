mod css;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

impl ColorScheme {
    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    pub fn parse(name: &str) -> Self {
        match name {
            "light" => Self::Light,
            "dark" => Self::Dark,
            other => panic!("unknown color scheme {other:?}"),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
    dark: Option<[f32; 4]>,
}

impl PartialEq for Color {
    fn eq(&self, other: &Self) -> bool {
        self.r == other.r
            && self.g == other.g
            && self.b == other.b
            && self.a == other.a
            && self.dark == other.dark
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorSpace {
    Srgb,
    ExtendedSrgbLinear,
    DisplayP3,
    Bt2100Pq,
    Bt2100Hlg,
    ExtendedSrgb,
    ExtendedDisplayP3,
}

impl ColorSpace {
    pub const ALL: [Self; 7] = [
        Self::Srgb,
        Self::ExtendedSrgbLinear,
        Self::DisplayP3,
        Self::Bt2100Pq,
        Self::Bt2100Hlg,
        Self::ExtendedSrgb,
        Self::ExtendedDisplayP3,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Srgb => "srgb",
            Self::ExtendedSrgbLinear => "extended-srgb-linear",
            Self::DisplayP3 => "display-p3",
            Self::Bt2100Pq => "bt2100-pq",
            Self::Bt2100Hlg => "bt2100-hlg",
            Self::ExtendedSrgb => "extended-srgb",
            Self::ExtendedDisplayP3 => "extended-display-p3",
        }
    }

    pub fn is_hdr(self) -> bool {
        matches!(
            self,
            Self::ExtendedSrgbLinear
                | Self::ExtendedSrgb
                | Self::ExtendedDisplayP3
                | Self::Bt2100Pq
                | Self::Bt2100Hlg
        )
    }

    pub fn is_wide_gamut(self) -> bool {
        matches!(
            self,
            Self::DisplayP3 | Self::ExtendedDisplayP3 | Self::Bt2100Pq | Self::Bt2100Hlg
        )
    }

    pub fn uses_srgb_format(self) -> bool {
        matches!(self, Self::Srgb)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputEncoding {
    pub color_space: ColorSpace,
    pub reference_white_nits: f32,
    pub peak_nits: f32,
}

impl OutputEncoding {
    pub fn new(color_space: ColorSpace, reference_white_nits: f32, peak_nits: f32) -> Self {
        assert!(
            reference_white_nits.is_finite() && reference_white_nits > 0.0,
            "the SDR reference white luminance is finite and positive"
        );
        assert!(
            peak_nits.is_finite() && peak_nits > 0.0,
            "the HDR peak luminance is finite and positive"
        );
        Self {
            color_space,
            reference_white_nits,
            peak_nits,
        }
    }

    pub fn srgb() -> Self {
        Self::new(ColorSpace::Srgb, 203.0, 1000.0)
    }

    pub fn decode(&self, encoded: [f32; 3]) -> Color {
        assert!(
            encoded.iter().all(|channel| channel.is_finite()),
            "an encoded color has finite channels"
        );
        let linear = match self.color_space {
            ColorSpace::Srgb => decode_srgb(encoded.map(|channel| channel.clamp(0.0, 1.0))),
            ColorSpace::ExtendedSrgbLinear => encoded,
            ColorSpace::ExtendedSrgb => decode_srgb_extended(encoded),
            ColorSpace::DisplayP3 => {
                p3_to_srgb(decode_srgb(encoded.map(|channel| channel.clamp(0.0, 1.0))))
            }
            ColorSpace::ExtendedDisplayP3 => p3_to_srgb(decode_srgb_extended(encoded)),
            ColorSpace::Bt2100Pq => {
                let nits =
                    encoded.map(|channel| pq_oetf_inverse(channel.clamp(0.0, 1.0)) * 10_000.0);
                let linear = nits.map(|value| value / self.reference_white_nits);
                bt2020_to_srgb(linear)
            }
            ColorSpace::Bt2100Hlg => {
                let scene = encoded.map(|channel| hlg_oetf_inverse(channel.clamp(0.0, 1.0)));
                let linear = scene.map(|value| value * self.peak_nits / self.reference_white_nits);
                bt2020_to_srgb(linear)
            }
        };
        Color::linear(linear[0], linear[1], linear[2], 1.0)
    }
}

impl Default for OutputEncoding {
    fn default() -> Self {
        Self::srgb()
    }
}

impl ColorSpace {
    pub fn encode_rgb(self, linear_srgb: [f32; 3], encoding: OutputEncoding) -> [f32; 3] {
        assert_eq!(
            self, encoding.color_space,
            "the color space matches the output encoding"
        );
        assert!(
            linear_srgb.iter().all(|channel| channel.is_finite()),
            "a linear color has finite channels"
        );
        match self {
            Self::Srgb => encode_srgb(clamp_sdr(linear_srgb)),
            Self::ExtendedSrgbLinear => linear_srgb,
            Self::ExtendedSrgb => encode_srgb_extended(linear_srgb),
            Self::DisplayP3 => encode_srgb(clamp_sdr(srgb_to_p3(clamp_sdr(linear_srgb)))),
            Self::ExtendedDisplayP3 => encode_srgb_extended(srgb_to_p3(linear_srgb)),
            Self::Bt2100Pq => {
                let bt2020 = srgb_to_bt2020(linear_srgb);
                bt2020.map(|value| {
                    let nits = (value * encoding.reference_white_nits).max(0.0);
                    pq_oetf((nits / 10_000.0).clamp(0.0, 1.0))
                })
            }
            Self::Bt2100Hlg => {
                let bt2020 = srgb_to_bt2020(linear_srgb);
                bt2020.map(|value| {
                    let nits = value * encoding.reference_white_nits;
                    let scene = (nits / encoding.peak_nits).clamp(0.0, 1.0);
                    hlg_oetf(scene)
                })
            }
        }
    }
}

impl Color {
    pub const TRANSPARENT: Self = Self::linear(0.0, 0.0, 0.0, 0.0);
    pub const BLACK: Self = Self::linear(0.0, 0.0, 0.0, 1.0);
    pub const WHITE: Self = Self::linear(1.0, 1.0, 1.0, 1.0);

    pub const fn linear(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self {
            r,
            g,
            b,
            a,
            dark: None,
        }
    }

    pub fn srgb(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self::linear(
            srgb_to_linear_channel(r),
            srgb_to_linear_channel(g),
            srgb_to_linear_channel(b),
            a,
        )
    }

    pub fn from_pair(light: Self, dark: Self) -> Self {
        let light = light.resolve(ColorScheme::Light);
        let dark = dark.resolve(ColorScheme::Dark);
        if light == dark {
            return light;
        }
        Self {
            r: light.r,
            g: light.g,
            b: light.b,
            a: light.a,
            dark: Some([dark.r, dark.g, dark.b, dark.a]),
        }
    }

    pub fn is_scheme_dependent(self) -> bool {
        self.dark.is_some()
    }

    pub fn resolve(self, scheme: ColorScheme) -> Self {
        match (scheme, self.dark) {
            (ColorScheme::Dark, Some([r, g, b, a])) => Self::linear(r, g, b, a),
            _ => Self::linear(self.r, self.g, self.b, self.a),
        }
    }

    pub fn parse_with_scheme(text: &str, scheme: ColorScheme) -> Self {
        css::parse_with_scheme(text, scheme).unwrap_or_else(|| panic!("invalid CSS color {text:?}"))
    }

    pub fn try_parse_with_scheme(text: &str, scheme: ColorScheme) -> Option<Self> {
        css::parse_with_scheme(text, scheme)
    }

    pub fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::srgb(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            f32::from(a) / 255.0,
        )
    }

    pub fn parse(text: &str) -> Self {
        Self::try_parse(text).unwrap_or_else(|| panic!("invalid CSS color {text:?}"))
    }

    pub fn try_parse(text: &str) -> Option<Self> {
        css::parse(text)
    }

    pub fn from_hex(text: &str) -> Self {
        let hex = text
            .strip_prefix('#')
            .expect("a color literal starts with '#'");
        let digit = |byte: u8| -> u8 {
            match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                b'A'..=b'F' => byte - b'A' + 10,
                _ => panic!("invalid hexadecimal digit in color literal {text:?}"),
            }
        };
        let bytes = hex.as_bytes();
        match bytes.len() {
            6 => {
                let channel = |index: usize| digit(bytes[index]) * 16 + digit(bytes[index + 1]);
                Self::from_rgba8(channel(0), channel(2), channel(4), 255)
            }
            8 => {
                let channel = |index: usize| digit(bytes[index]) * 16 + digit(bytes[index + 1]);
                Self::from_rgba8(channel(0), channel(2), channel(4), channel(6))
            }
            _ => panic!("a color literal has six or eight hexadecimal digits: {text:?}"),
        }
    }

    pub fn linear_rgb(&self) -> [f32; 3] {
        [self.r, self.g, self.b]
    }

    pub fn encode(&self, encoding: OutputEncoding) -> [f32; 4] {
        let rgb = encoding.color_space.encode_rgb(self.linear_rgb(), encoding);
        [rgb[0], rgb[1], rgb[2], self.a]
    }

    pub fn to_srgb(&self) -> [f32; 4] {
        [
            linear_to_srgb_channel(self.r),
            linear_to_srgb_channel(self.g),
            linear_to_srgb_channel(self.b),
            self.a,
        ]
    }

    pub fn to_rgba8(&self) -> [u8; 4] {
        self.to_srgb()
            .map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8)
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self {
            a,
            dark: match self.dark {
                Some([r, g, b, _]) => Some([r, g, b, a]),
                None => None,
            },
            ..self
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let mix = |a: [f32; 4], b: [f32; 4]| -> [f32; 4] {
            [
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
                a[3] + (b[3] - a[3]) * t,
            ]
        };
        let light = mix(
            [self.r, self.g, self.b, self.a],
            [other.r, other.g, other.b, other.a],
        );
        if self.dark.is_none() && other.dark.is_none() {
            return Self::linear(light[0], light[1], light[2], light[3]);
        }
        let self_dark = self.dark.unwrap_or([self.r, self.g, self.b, self.a]);
        let other_dark = other.dark.unwrap_or([other.r, other.g, other.b, other.a]);
        let dark = mix(self_dark, other_dark);
        Self::from_pair(
            Self::linear(light[0], light[1], light[2], light[3]),
            Self::linear(dark[0], dark[1], dark[2], dark[3]),
        )
    }
}

fn srgb_to_linear_channel(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb_channel(channel: f32) -> f32 {
    if channel <= 0.0031308 {
        channel * 12.92
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    }
}

fn srgb_oetf_extended(channel: f32) -> f32 {
    let magnitude = channel.abs();
    let encoded = if magnitude <= 0.0031308 {
        magnitude * 12.92
    } else {
        1.055 * magnitude.powf(1.0 / 2.4) - 0.055
    };
    encoded.copysign(channel)
}

fn srgb_eotf_extended(channel: f32) -> f32 {
    let magnitude = channel.abs();
    let linear = if magnitude <= 0.04045 {
        magnitude / 12.92
    } else {
        ((magnitude + 0.055) / 1.055).powf(2.4)
    };
    linear.copysign(channel)
}

fn encode_srgb(rgb: [f32; 3]) -> [f32; 3] {
    rgb.map(linear_to_srgb_channel)
}

fn decode_srgb(rgb: [f32; 3]) -> [f32; 3] {
    rgb.map(srgb_to_linear_channel)
}

fn encode_srgb_extended(rgb: [f32; 3]) -> [f32; 3] {
    rgb.map(srgb_oetf_extended)
}

fn decode_srgb_extended(rgb: [f32; 3]) -> [f32; 3] {
    rgb.map(srgb_eotf_extended)
}

fn clamp_sdr(rgb: [f32; 3]) -> [f32; 3] {
    rgb.map(|channel| channel.clamp(0.0, 1.0))
}

const SRGB_TO_P3: [[f64; 3]; 3] = [
    [0.8224619687143623, 0.1775380312856377, 0.0],
    [0.0331941988509616, 0.9668058011490384, 0.0],
    [0.0170826307211200, 0.0723974406639635, 0.9105199286149165],
];

const P3_TO_SRGB: [[f64; 3]; 3] = [
    [1.2249401762805588, -0.2249401762805588, 0.0],
    [-0.0420569547096881, 1.042056954709688, 0.0],
    [-0.0196375545903345, -0.0786360455506320, 1.0982736001409665],
];

const SRGB_TO_BT2020: [[f64; 3]; 3] = [
    [0.627403895934699, 0.329283038377883, 0.043313065687418],
    [0.069097289358232, 0.919540395075459, 0.011362315566309],
    [0.016391438875150, 0.088013307877226, 0.895595253247624],
];

const BT2020_TO_SRGB: [[f64; 3]; 3] = [
    [1.660490878041, -0.587641162659, -0.072849715382],
    [-0.124550474174, 1.132899899621, -0.008349425447],
    [-0.018150763293, -0.100578900395, 1.118729663688],
];

fn apply_matrix(matrix: [[f64; 3]; 3], rgb: [f32; 3]) -> [f32; 3] {
    let input = rgb.map(f64::from);
    let channel = |row: [f64; 3]| -> f32 {
        (row[0] * input[0] + row[1] * input[1] + row[2] * input[2]) as f32
    };
    [channel(matrix[0]), channel(matrix[1]), channel(matrix[2])]
}

fn srgb_to_p3(rgb: [f32; 3]) -> [f32; 3] {
    apply_matrix(SRGB_TO_P3, rgb)
}

fn p3_to_srgb(rgb: [f32; 3]) -> [f32; 3] {
    apply_matrix(P3_TO_SRGB, rgb)
}

fn srgb_to_bt2020(rgb: [f32; 3]) -> [f32; 3] {
    apply_matrix(SRGB_TO_BT2020, rgb)
}

fn bt2020_to_srgb(rgb: [f32; 3]) -> [f32; 3] {
    apply_matrix(BT2020_TO_SRGB, rgb)
}

fn pq_oetf(normalized_nits: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 4096.0 * 128.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 4096.0 * 32.0;
    const C3: f32 = 2392.0 / 4096.0 * 32.0;
    let power = normalized_nits.clamp(0.0, 1.0).powf(M1);
    ((C1 + C2 * power) / (1.0 + C3 * power)).powf(M2)
}

fn pq_oetf_inverse(encoded: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 4096.0 * 128.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 4096.0 * 32.0;
    const C3: f32 = 2392.0 / 4096.0 * 32.0;
    let power = encoded.clamp(0.0, 1.0).powf(1.0 / M2);
    let numerator = (power - C1).max(0.0);
    let denominator = C2 - C3 * power;
    (numerator / denominator).powf(1.0 / M1)
}

fn hlg_oetf(scene: f32) -> f32 {
    const A: f32 = 0.17883277;
    const B: f32 = 0.28466892;
    const C: f32 = 0.559_910_7;
    if scene <= 1.0 / 12.0 {
        (3.0 * scene).sqrt()
    } else {
        A * (12.0 * scene - B).ln() + C
    }
}

fn hlg_oetf_inverse(encoded: f32) -> f32 {
    const A: f32 = 0.17883277;
    const B: f32 = 0.28466892;
    const C: f32 = 0.559_910_7;
    if encoded <= 0.5 {
        encoded * encoded / 3.0
    } else {
        (((encoded - C) / A).exp() + B) / 12.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f32, expected: f32, tolerance: f32, context: &str) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{context}: expected {expected}, got {actual}"
        );
    }

    fn assert_rgb_close(actual: [f32; 3], expected: [f32; 3], tolerance: f32, context: &str) {
        for channel in 0..3 {
            assert_close(actual[channel], expected[channel], tolerance, context);
        }
    }

    #[test]
    fn hex_round_trips_through_linear() {
        let color = Color::from_hex("#336699cc");
        assert_eq!(color.to_rgba8(), [0x33, 0x66, 0x99, 0xcc]);
    }

    #[test]
    fn linear_round_trip_is_close() {
        let color = Color::srgb(0.25, 0.5, 0.75, 1.0);
        let srgb = color.to_srgb();
        assert!((srgb[0] - 0.25).abs() < 1e-5);
        assert!((srgb[1] - 0.5).abs() < 1e-5);
        assert!((srgb[2] - 0.75).abs() < 1e-5);
    }

    #[test]
    fn white_maps_to_unit_linear() {
        let white = Color::from_hex("#ffffff");
        assert!((white.r - 1.0).abs() < 1e-5);
        assert!((white.g - 1.0).abs() < 1e-5);
        assert!((white.b - 1.0).abs() < 1e-5);
    }

    #[test]
    fn primaries_convert_between_srgb_p3_and_bt2020() {
        let red = Color::linear(1.0, 0.0, 0.0, 1.0);
        let encoding = OutputEncoding::new(ColorSpace::DisplayP3, 203.0, 1000.0);
        let p3 = red.encode(encoding);
        assert_rgb_close(
            p3[..3].try_into().unwrap(),
            [0.917488, 0.200287, 0.138535],
            2e-4,
            "p3 red",
        );
        let decoded = encoding.decode(p3[..3].try_into().unwrap());
        assert_close(decoded.r, 1.0, 1e-4, "p3 red round trip r");
        assert_close(decoded.g, 0.0, 1e-4, "p3 red round trip g");
        assert_close(decoded.b, 0.0, 1e-4, "p3 red round trip b");
        let hdr = OutputEncoding::new(ColorSpace::ExtendedSrgbLinear, 203.0, 1000.0);
        let green = Color::linear(0.0, 1.0, 0.0, 1.0);
        let decoded = hdr.decode(green.encode(hdr)[..3].try_into().unwrap());
        assert_close(decoded.g, 1.0, 1e-6, "linear green");
    }

    #[test]
    fn hdr_transfers_preserve_highlight_headroom() {
        let pq = OutputEncoding::new(ColorSpace::Bt2100Pq, 203.0, 1000.0);
        let sdr_white = Color::WHITE.encode(pq);
        let highlight = Color::linear(2.0, 0.5, 0.25, 1.0).encode(pq);
        assert!(highlight[0] > sdr_white[0]);
        assert!(highlight[0] < 1.0);
        let decoded = pq.decode(highlight[..3].try_into().unwrap());
        assert_close(decoded.r, 2.0, 2e-3, "pq highlight r");
        assert_close(decoded.g, 0.5, 2e-3, "pq highlight g");
        assert_close(decoded.b, 0.25, 2e-3, "pq highlight b");
        let hlg = OutputEncoding::new(ColorSpace::Bt2100Hlg, 203.0, 1000.0);
        let encoded = Color::linear(2.0, 0.5, 0.25, 1.0).encode(hlg);
        let decoded = hlg.decode(encoded[..3].try_into().unwrap());
        assert_close(decoded.r, 2.0, 2e-3, "hlg highlight r");
        assert_close(decoded.g, 0.5, 2e-3, "hlg highlight g");
        let extended = OutputEncoding::new(ColorSpace::ExtendedSrgb, 203.0, 1000.0);
        let encoded = Color::linear(2.0, -0.25, 0.5, 1.0).encode(extended);
        assert!(encoded[0] > 1.0 && encoded[1] < 0.0);
        let decoded = extended.decode(encoded[..3].try_into().unwrap());
        assert_close(decoded.r, 2.0, 1e-4, "extended sRGB r");
        assert_close(decoded.g, -0.25, 1e-4, "extended sRGB g");
    }

    #[test]
    fn every_color_space_round_trips_through_encoded_output() {
        let colors = [
            Color::linear(0.18, 0.42, 0.73, 1.0),
            Color::linear(1.5, 0.5, 0.1, 1.0),
            Color::linear(0.0, 0.0, 0.0, 1.0),
        ];
        for space in ColorSpace::ALL {
            let encoding = OutputEncoding::new(space, 203.0, 1000.0);
            for color in colors {
                let encoded = color.encode(encoding);
                let decoded = encoding.decode(encoded[..3].try_into().unwrap());
                let tolerance = if space == ColorSpace::Srgb || space == ColorSpace::DisplayP3 {
                    2e-3
                } else {
                    5e-3
                };
                let clamped = if space == ColorSpace::Srgb || space == ColorSpace::DisplayP3 {
                    [
                        color.r.clamp(0.0, 1.0),
                        color.g.clamp(0.0, 1.0),
                        color.b.clamp(0.0, 1.0),
                    ]
                } else {
                    [color.r, color.g, color.b]
                };
                assert_rgb_close(decoded.linear_rgb(), clamped, tolerance, space.name());
            }
        }
    }
}
