#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(channel: f32) -> f32 {
    if channel <= 0.0031308 {
        channel * 12.92
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    }
}

impl Color {
    pub const TRANSPARENT: Self = Self::linear(0.0, 0.0, 0.0, 0.0);
    pub const BLACK: Self = Self::linear(0.0, 0.0, 0.0, 1.0);
    pub const WHITE: Self = Self::linear(1.0, 1.0, 1.0, 1.0);

    pub const fn linear(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub fn srgb(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self {
            r: srgb_to_linear(r),
            g: srgb_to_linear(g),
            b: srgb_to_linear(b),
            a,
        }
    }

    pub fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::srgb(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            f32::from(a) / 255.0,
        )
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

    pub fn to_srgb(&self) -> [f32; 4] {
        [
            linear_to_srgb(self.r),
            linear_to_srgb(self.g),
            linear_to_srgb(self.b),
            self.a,
        ]
    }

    pub fn to_rgba8(&self) -> [u8; 4] {
        self.to_srgb()
            .map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8)
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
