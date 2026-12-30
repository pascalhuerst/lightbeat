use crate::color::{Rgb, ColorConvert};
use crate::color::convert::{rgb_to_cmy, float_to_dmx};
use crate::color::temperature::{rgb_to_rgbw, split_whites, white_point};

/// What the white LEDs of a layout do with the colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WhiteMode {
    /// The whites take over the part of the colour they can make and R, G, B
    /// are reduced by it. The colour stays right, the fixture is no brighter.
    #[default]
    Blend,
    /// R, G, B go out as they are and white is added on top: brighter and
    /// less saturated.
    Add,
    /// White is not made from the colour. R, G, B go out as they are and every
    /// white gets the white level of the Effect Stack that writes the fixture.
    Separate,
    /// Every white is as bright as the strongest of R, G and B, whatever the
    /// colour; R, G, B go out as they are. For a lamp that is only white,
    /// which should follow an effect and not just the white in it.
    Brightness,
}

/// How a color channel maps to DMX bytes.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ColorMode {
    /// Any sequence of R, G, B and W LEDs (RGB, GRB, RGBW, RGBWW, ...), the
    /// same description an LED strip uses for one pixel.
    Leds(PixelFormat),
    /// 3 channels: C, M, Y (subtractive)
    Cmy,
    /// 2 channels: Hue, Saturation
    Hs,
}

impl ColorMode {
    pub fn rgb() -> Self {
        ColorMode::Leds(PixelFormat::rgb())
    }

    /// Number of DMX channels this mode occupies.
    pub fn channel_count(&self) -> usize {
        match self {
            ColorMode::Leds(format) => format.bytes_per_pixel(),
            ColorMode::Cmy => 3,
            ColorMode::Hs => 2,
        }
    }
}

/// Most LEDs one pixel (or one colour channel) can have.
pub const MAX_PIXEL_CHANNELS: usize = 8;

/// Pixel layout of an LED strip or of a colour channel.
/// Defines the byte order of one pixel on the wire as a sequence of color
/// channels, and what the white ones do with the colour. Each W channel
/// carries its own temperature in Kelvin (metadata describing the physical
/// LED, used to take a white component out of RGB).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PixelFormat {
    pub channels: Vec<PixelChannel>,
    pub white: WhiteMode,
}

/// A single byte slot in a pixel.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PixelChannel {
    Red,
    Green,
    Blue,
    /// White channel with its physical color temperature in Kelvin
    /// (e.g. 3000 = warm white, 6500 = daylight). The DMX writer
    /// extracts a white component from RGB using this temperature.
    White { temperature_k: u16 },
}

impl PixelChannel {
    pub fn label(self) -> &'static str {
        match self {
            PixelChannel::Red => "R",
            PixelChannel::Green => "G",
            PixelChannel::Blue => "B",
            PixelChannel::White { .. } => "W",
        }
    }
}

/// Temperature of a white that was typed in rather than picked.
pub const NEW_WHITE_KELVIN: u16 = 6500;

impl PixelFormat {
    pub fn new(channels: Vec<PixelChannel>) -> Self { Self { channels, white: WhiteMode::Blend } }

    pub fn bytes_per_pixel(&self) -> usize { self.channels.len() }

    pub fn has_white(&self) -> bool {
        self.channels.iter().any(|c| matches!(c, PixelChannel::White { .. }))
    }

    /// Display label like "GRBWW" (white channels show as W regardless of temp).
    pub fn label(&self) -> String {
        self.channels.iter().map(|c| c.label()).collect::<Vec<_>>().join("")
    }

    /// The layout a typed text names. Only R, G, B and W count (any case),
    /// anything else is dropped and at most `MAX_PIXEL_CHANNELS` are kept. A W
    /// keeps the temperature of the W at the same place among the whites of
    /// `previous`; a new one starts at `NEW_WHITE_KELVIN`.
    pub fn from_letters(text: &str, previous: &[PixelChannel]) -> Vec<PixelChannel> {
        let mut old_whites = previous.iter().filter_map(|c| match c {
            PixelChannel::White { temperature_k } => Some(*temperature_k),
            _ => None,
        });
        text.chars()
            .filter_map(|c| match c.to_ascii_uppercase() {
                'R' => Some(PixelChannel::Red),
                'G' => Some(PixelChannel::Green),
                'B' => Some(PixelChannel::Blue),
                'W' => Some(PixelChannel::White { temperature_k: old_whites.next().unwrap_or(NEW_WHITE_KELVIN) }),
                _ => None,
            })
            .take(MAX_PIXEL_CHANNELS)
            .collect()
    }

    /// The DMX bytes of one pixel, `out` being `bytes_per_pixel()` long.
    /// `separate` is the white level a `Separate` layout gives its whites.
    pub fn encode(&self, rgb: Rgb, separate: f32, out: &mut [u8]) {
        let mut temps = [0u16; MAX_PIXEL_CHANNELS];
        let mut whites = 0;
        for c in &self.channels {
            if let PixelChannel::White { temperature_k } = c
                && whites < MAX_PIXEL_CHANNELS
            {
                temps[whites] = *temperature_k;
                whites += 1;
            }
        }
        let temps = &temps[..whites];
        let mut levels = [0.0f32; MAX_PIXEL_CHANNELS];
        let shown = match self.white {
            _ if whites == 0 => rgb,
            WhiteMode::Blend => {
                let split = split_whites(rgb, temps);
                levels[..whites].copy_from_slice(&split.levels[..whites]);
                split.rgb
            }
            WhiteMode::Add => {
                // Nothing is taken out of the colour, so there is nothing to
                // share out: every white shows what it alone would make of it
                // (also what strips did before layouts had a white mode).
                for (level, t) in levels.iter_mut().zip(temps) {
                    *level = rgb_to_rgbw(rgb, *t).w;
                }
                rgb
            }
            WhiteMode::Separate => {
                levels[..whites].fill(separate);
                rgb
            }
            WhiteMode::Brightness => {
                levels[..whites].fill(rgb.r.max(rgb.g).max(rgb.b));
                rgb
            }
        };
        let mut levels = levels.into_iter();
        for (slot, ch) in out.iter_mut().zip(&self.channels) {
            let v = match ch {
                PixelChannel::Red => shown.r,
                PixelChannel::Green => shown.g,
                PixelChannel::Blue => shown.b,
                PixelChannel::White { .. } => levels.next().unwrap_or(0.0),
            };
            *slot = float_to_dmx(v);
        }
    }

    /// The light the DMX bytes of one pixel add up to: R, G and B plus every
    /// white in the tint of its temperature. The reverse of `encode`, used to
    /// show what is really sent.
    pub fn decode(&self, bytes: &[u8]) -> Rgb {
        let mut sum = Rgb::new(0.0, 0.0, 0.0);
        for (byte, ch) in bytes.iter().zip(&self.channels) {
            let v = *byte as f32 / 255.0;
            match ch {
                PixelChannel::Red => sum.r += v,
                PixelChannel::Green => sum.g += v,
                PixelChannel::Blue => sum.b += v,
                PixelChannel::White { temperature_k } => {
                    let tint = white_point(*temperature_k);
                    sum.r += v * tint.r;
                    sum.g += v * tint.g;
                    sum.b += v * tint.b;
                }
            }
        }
        sum
    }

    // Common presets.
    pub fn rgb() -> Self {
        Self::new(vec![PixelChannel::Red, PixelChannel::Green, PixelChannel::Blue])
    }
    pub fn grb() -> Self {
        Self::new(vec![PixelChannel::Green, PixelChannel::Red, PixelChannel::Blue])
    }
    pub fn rgbw(temp: u16) -> Self {
        Self::new(vec![
            PixelChannel::Red, PixelChannel::Green, PixelChannel::Blue,
            PixelChannel::White { temperature_k: temp },
        ])
    }
    pub fn grbw(temp: u16) -> Self {
        Self::new(vec![
            PixelChannel::Green, PixelChannel::Red, PixelChannel::Blue,
            PixelChannel::White { temperature_k: temp },
        ])
    }
    pub fn grbww(t1: u16, t2: u16) -> Self {
        Self::new(vec![
            PixelChannel::Green, PixelChannel::Red, PixelChannel::Blue,
            PixelChannel::White { temperature_k: t1 },
            PixelChannel::White { temperature_k: t2 },
        ])
    }
    pub fn rgbww(warm: u16, cold: u16) -> Self {
        Self::new(vec![
            PixelChannel::Red, PixelChannel::Green, PixelChannel::Blue,
            PixelChannel::White { temperature_k: warm },
            PixelChannel::White { temperature_k: cold },
        ])
    }

    /// The same layout with another white mode.
    pub fn with_white(mut self, white: WhiteMode) -> Self {
        self.white = white;
        self
    }
}

/// The kind of channel, determining what value it holds and how it serializes to DMX.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ChannelKind {
    /// Single intensity value (0.0–1.0) → 1 DMX channel.
    Dimmer,
    /// Color value → 2–4 DMX channels depending on mode.
    Color { mode: ColorMode },
    /// Pan/Tilt → 2 DMX channels (coarse only) or 4 (with fine).
    PanTilt { fine: bool },
    /// Arbitrary float values → N DMX channels.
    Raw { count: usize },
    /// LED strip with N pixels. Stored internally as N×3 floats (RGB).
    /// Serializes to N × bytes_per_pixel DMX channels.
    LedStrip { count: usize, format: PixelFormat },
}

impl ChannelKind {
    /// Number of DMX channels this channel occupies.
    pub fn dmx_channel_count(&self) -> usize {
        match self {
            ChannelKind::Dimmer => 1,
            ChannelKind::Color { mode } => mode.channel_count(),
            ChannelKind::PanTilt { fine } => if *fine { 4 } else { 2 },
            ChannelKind::Raw { count } => *count,
            ChannelKind::LedStrip { count, format } => count * format.bytes_per_pixel(),
        }
    }
}

/// A channel on a fixture. Holds its current value and knows how to write DMX bytes.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Channel {
    pub name: String,
    pub kind: ChannelKind,
    /// Offset from the fixture's base address (0-based).
    pub offset: u16,
    /// Current value(s). Meaning depends on kind:
    /// - Dimmer: [intensity]
    /// - Color: [r, g, b] (always stored as RGB internally)
    /// - PanTilt: [pan, tilt] (0.0–1.0)
    /// - Raw: [v0, v1, ..., vN]
    pub values: Vec<f32>,
    /// Level of the whites of a `Separate` layout, set by the Effect Stack
    /// that writes the object each frame. Not saved: it is live state.
    #[serde(skip)]
    pub white_level: f32,
}

impl Channel {
    pub fn dimmer(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: ChannelKind::Dimmer,
            offset: 0, // auto-assigned by Fixture::recalc_offsets()
            values: vec![0.0],
            white_level: 0.0,
        }
    }

    pub fn color(name: impl Into<String>, mode: ColorMode) -> Self {
        Self {
            name: name.into(),
            kind: ChannelKind::Color { mode },
            offset: 0,
            values: vec![0.0, 0.0, 0.0], // always RGB internally
            white_level: 0.0,
        }
    }

    pub fn pan_tilt(name: impl Into<String>, fine: bool) -> Self {
        Self {
            name: name.into(),
            kind: ChannelKind::PanTilt { fine },
            offset: 0,
            values: vec![0.0, 0.0], // pan, tilt
            white_level: 0.0,
        }
    }

    /// Create an LED strip channel with N pixels.
    pub fn led_strip(name: impl Into<String>, count: usize, format: PixelFormat) -> Self {
        Self {
            name: name.into(),
            kind: ChannelKind::LedStrip { count, format },
            offset: 0,
            values: vec![0.0; count * 3], // RGB internally
            white_level: 0.0,
        }
    }

    /// Number of pixels in this LED strip channel (0 if not a strip).
    pub fn pixel_count(&self) -> usize {
        match self.kind {
            ChannelKind::LedStrip { count, .. } => count,
            _ => 0,
        }
    }

    /// Set one pixel of an LED strip (no-op if not a strip or index out of range).
    pub fn set_pixel(&mut self, index: usize, color: Rgb) {
        if let ChannelKind::LedStrip { count, .. } = self.kind
            && index < count {
                let base = index * 3;
                self.values[base] = color.r;
                self.values[base + 1] = color.g;
                self.values[base + 2] = color.b;
            }
    }

    // -- Typed accessors --

    /// Get color as Rgb.
    pub fn color_rgb(&self) -> Rgb {
        Rgb::new(self.values[0], self.values[1], self.values[2])
    }

    /// Set color from Rgb.
    pub fn set_color(&mut self, c: Rgb) {
        self.values[0] = c.r;
        self.values[1] = c.g;
        self.values[2] = c.b;
    }

    /// Write this channel's current value(s) into a DMX buffer at the correct offset.
    /// `base_address` is the fixture's 0-based start address in the universe.
    pub fn write_dmx(&self, buf: &mut [u8; 512], base_address: u16) {
        let start = (base_address + self.offset) as usize;
        if start >= 512 {
            return;
        }

        match &self.kind {
            ChannelKind::Dimmer => {
                if start < 512 {
                    buf[start] = float_to_dmx(self.values[0]);
                }
            }
            ChannelKind::Color { mode } => {
                let rgb = self.color_rgb();
                match mode {
                    ColorMode::Leds(format) => {
                        let mut bytes = [0u8; MAX_PIXEL_CHANNELS];
                        let n = format.bytes_per_pixel().min(MAX_PIXEL_CHANNELS);
                        format.encode(rgb, self.white_level, &mut bytes[..n]);
                        write_bytes(buf, start, &bytes[..n]);
                    }
                    ColorMode::Cmy => {
                        let (c, m, y) = rgb_to_cmy(rgb);
                        write_bytes(buf, start, &[
                            float_to_dmx(c),
                            float_to_dmx(m),
                            float_to_dmx(y),
                        ]);
                    }
                    ColorMode::Hs => {
                        let hsv = rgb.to_hsv();
                        write_bytes(buf, start, &[
                            float_to_dmx(hsv.h),
                            float_to_dmx(hsv.s),
                        ]);
                    }
                }
            }
            ChannelKind::PanTilt { fine } => {
                let pan = self.values[0].clamp(0.0, 1.0);
                let tilt = self.values[1].clamp(0.0, 1.0);

                if *fine {
                    let (pan_c, pan_f) = float_to_dmx_16bit(pan);
                    let (tilt_c, tilt_f) = float_to_dmx_16bit(tilt);
                    write_bytes(buf, start, &[pan_c, pan_f, tilt_c, tilt_f]);
                } else {
                    write_bytes(buf, start, &[
                        float_to_dmx(pan),
                        float_to_dmx(tilt),
                    ]);
                }
            }
            ChannelKind::Raw { count } => {
                for (i, slot) in buf.iter_mut().skip(start).take(*count).enumerate() {
                    *slot = float_to_dmx(self.values.get(i).copied().unwrap_or(0.0));
                }
            }
            ChannelKind::LedStrip { count, format } => {
                let bpp = format.bytes_per_pixel();
                if bpp == 0 { return; }
                for (px, rgb) in self.values.chunks(3).take(*count).enumerate() {
                    let pos = start + px * bpp;
                    if pos + bpp > 512 {
                        break;
                    }
                    let c = |i: usize| rgb.get(i).copied().unwrap_or(0.0);
                    format.encode(Rgb::new(c(0), c(1), c(2)), self.white_level, &mut buf[pos..pos + bpp]);
                }
            }
        }
    }
}

/// Split a 0.0–1.0 float into coarse + fine DMX bytes (16-bit precision).
fn float_to_dmx_16bit(v: f32) -> (u8, u8) {
    let val = (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
    ((val >> 8) as u8, (val & 0xFF) as u8)
}

/// Write bytes into a DMX buffer, respecting the 512-channel limit.
fn write_bytes(buf: &mut [u8; 512], start: usize, bytes: &[u8]) {
    for (i, &b) in bytes.iter().enumerate() {
        let idx = start + i;
        if idx < 512 {
            buf[idx] = b;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimmer_writes_correct_channel() {
        let mut ch = Channel::dimmer("Dim");
        ch.values[0] = 0.5;
        let mut buf = [0u8; 512];
        ch.write_dmx(&mut buf, 10);
        assert_eq!(buf[10], 128); // 0.5 * 255 ≈ 128
    }

    #[test]
    fn color_rgb_writes_three_channels() {
        let mut ch = Channel::color("Col", ColorMode::rgb());
        ch.offset = 1;
        ch.set_color(Rgb::new(1.0, 0.5, 0.0));
        let mut buf = [0u8; 512];
        ch.write_dmx(&mut buf, 0);
        assert_eq!(buf[1], 255);
        assert_eq!(buf[2], 128);
        assert_eq!(buf[3], 0);
    }

    #[test]
    fn pan_tilt_fine_writes_four_channels() {
        let mut ch = Channel::pan_tilt("PT", true);
        ch.values[0] = 0.5;
        ch.values[1] = 1.0;
        let mut buf = [0u8; 512];
        ch.write_dmx(&mut buf, 0);
        // pan=0.5 → 32768 → coarse=128, fine=0
        assert_eq!(buf[0], 128);
        assert_eq!(buf[1], 0);
        // tilt=1.0 → 65535 → coarse=255, fine=255
        assert_eq!(buf[2], 255);
        assert_eq!(buf[3], 255);
    }

    #[test]
    fn channel_count_matches_kind() {
        assert_eq!(ChannelKind::Dimmer.dmx_channel_count(), 1);
        assert_eq!((ChannelKind::Color { mode: ColorMode::rgb() }).dmx_channel_count(), 3);
        assert_eq!((ChannelKind::Color { mode: ColorMode::Leds(PixelFormat::rgbw(6500)) }).dmx_channel_count(), 4);
        assert_eq!((ChannelKind::PanTilt { fine: false }).dmx_channel_count(), 2);
        assert_eq!((ChannelKind::PanTilt { fine: true }).dmx_channel_count(), 4);
    }

    #[test]
    fn pixel_format_json_is_pinned() {
        let cases = [
            (PixelFormat::rgb(), r#"{"channels":["Red","Green","Blue"],"white":"Blend"}"#),
            (PixelFormat::grb().with_white(WhiteMode::Add), r#"{"channels":["Green","Red","Blue"],"white":"Add"}"#),
            (PixelFormat::rgbw(6500), r#"{"channels":["Red","Green","Blue",{"White":{"temperature_k":6500}}],"white":"Blend"}"#),
            (PixelFormat::grbw(4000).with_white(WhiteMode::Separate), r#"{"channels":["Green","Red","Blue",{"White":{"temperature_k":4000}}],"white":"Separate"}"#),
            (PixelFormat::grbww(2700, 6500), r#"{"channels":["Green","Red","Blue",{"White":{"temperature_k":2700}},{"White":{"temperature_k":6500}}],"white":"Blend"}"#),
        ];
        for (fmt, json) in cases {
            assert_eq!(serde_json::to_string(&fmt).unwrap(), json);
            assert_eq!(serde_json::from_str::<PixelFormat>(json).unwrap(), fmt);
        }
    }

    #[test]
    fn a_layout_without_the_white_mode_is_refused() {
        // Old files get the field from the migration, not from a default.
        assert!(serde_json::from_str::<PixelFormat>(r#"{"channels":["Red"]}"#).is_err());
    }

    #[test]
    fn color_mode_json_is_pinned() {
        let mode = ColorMode::Leds(PixelFormat::rgb());
        let json = r#"{"Leds":{"channels":["Red","Green","Blue"],"white":"Blend"}}"#;
        assert_eq!(serde_json::to_string(&mode).unwrap(), json);
        assert_eq!(serde_json::from_str::<ColorMode>(json).unwrap(), mode);
    }

    #[test]
    fn the_white_level_is_not_saved() {
        let mut ch = Channel::color("c", ColorMode::rgb());
        ch.white_level = 0.7;
        let back: Channel = serde_json::from_str(&serde_json::to_string(&ch).unwrap()).unwrap();
        assert_eq!(back.white_level, 0.0);
    }

    fn grbw_channel(white: WhiteMode) -> Channel {
        let mut ch = Channel::color("c", ColorMode::Leds(PixelFormat::grbw(3000).with_white(white)));
        ch.set_color(Rgb::new(0.8, 0.5, 0.3));
        ch.white_level = 0.25;
        ch
    }

    fn bytes(ch: &Channel, n: usize) -> Vec<u8> {
        let mut buf = [0u8; 512];
        ch.write_dmx(&mut buf, 0);
        buf[..n].to_vec()
    }

    #[test]
    fn a_grbw_colour_in_each_white_mode() {
        use crate::color::temperature::rgb_to_rgbw;
        let split = rgb_to_rgbw(Rgb::new(0.8, 0.5, 0.3), 3000);
        assert!(split.w > 0.0);
        let d = float_to_dmx;
        // Order on the wire is G, R, B, W.
        assert_eq!(bytes(&grbw_channel(WhiteMode::Blend), 4), [d(split.g), d(split.r), d(split.b), d(split.w)]);
        assert_eq!(bytes(&grbw_channel(WhiteMode::Add), 4), [d(0.5), d(0.8), d(0.3), d(split.w)]);
        assert_eq!(bytes(&grbw_channel(WhiteMode::Separate), 4), [d(0.5), d(0.8), d(0.3), d(0.25)]);
    }

    /// What a version 1 strip and an Rgbw colour channel wrote, spelled out.
    fn old_bytes(rgb: Rgb, order: &str, temps: &[u16], blend: bool) -> Vec<u8> {
        use crate::color::temperature::rgb_to_rgbw;
        let mut whites = temps.iter();
        order.chars().map(|c| float_to_dmx(match c {
            'R' => if blend { rgb_to_rgbw(rgb, temps[0]).r } else { rgb.r },
            'G' => if blend { rgb_to_rgbw(rgb, temps[0]).g } else { rgb.g },
            'B' => if blend { rgb_to_rgbw(rgb, temps[0]).b } else { rgb.b },
            _ => rgb_to_rgbw(rgb, *whites.next().unwrap()).w,
        })).collect()
    }

    #[test]
    fn migrated_channels_write_what_they_wrote_before() {
        let rgb = Rgb::new(0.8, 0.5, 0.3);
        let mut strip = Channel::led_strip("s", 1, PixelFormat::grbww(3000, 3000).with_white(WhiteMode::Add));
        strip.set_pixel(0, rgb);
        assert_eq!(bytes(&strip, 5), old_bytes(rgb, "GRBWW", &[3000, 3000], false));

        // A warm and a cold white too: added on top, each on its own.
        let mut mixed = Channel::led_strip("s", 1, PixelFormat::grbww(3000, 6500).with_white(WhiteMode::Add));
        mixed.set_pixel(0, rgb);
        assert_eq!(bytes(&mixed, 5), old_bytes(rgb, "GRBWW", &[3000, 6500], false));

        let mut fixture = Channel::color("c", ColorMode::Leds(PixelFormat::rgbw(3000)));
        fixture.set_color(rgb);
        assert_eq!(bytes(&fixture, 4), old_bytes(rgb, "RGBW", &[3000], true));
    }

    #[test]
    fn a_layout_without_a_letter_does_not_write_it() {
        let mut ch = Channel::color("c", ColorMode::Leds(PixelFormat::new(vec![PixelChannel::Red, PixelChannel::Green])));
        ch.set_color(Rgb::new(1.0, 0.5, 1.0));
        assert_eq!(ch.kind.dmx_channel_count(), 2);
        assert_eq!(bytes(&ch, 3), [255, 128, 0]);
    }

    #[test]
    fn a_white_only_lamp_follows_the_colour_or_its_brightness() {
        let white = vec![PixelChannel::White { temperature_k: 2700 }];
        let blue = Rgb::new(0.0, 0.1, 0.6);
        let mut by_colour = Channel::color("c", ColorMode::Leds(PixelFormat::new(white.clone())));
        by_colour.set_color(blue);
        assert_eq!(bytes(&by_colour, 1), [0], "a warm white has no part in a blue");
        let mut by_brightness =
            Channel::color("c", ColorMode::Leds(PixelFormat::new(white).with_white(WhiteMode::Brightness)));
        by_brightness.set_color(blue);
        assert_eq!(bytes(&by_brightness, 1), [float_to_dmx(0.6)]);
    }

    #[test]
    fn a_strip_writes_every_pixel_in_each_white_mode() {
        use crate::color::temperature::rgb_to_rgbw;
        let split = rgb_to_rgbw(Rgb::new(0.8, 0.5, 0.3), 3000);
        let d = float_to_dmx;
        for (mode, expect) in [
            (WhiteMode::Blend, [d(split.g), d(split.r), d(split.b), d(split.w)]),
            (WhiteMode::Add, [d(0.5), d(0.8), d(0.3), d(split.w)]),
            (WhiteMode::Separate, [d(0.5), d(0.8), d(0.3), d(0.25)]),
            (WhiteMode::Brightness, [d(0.5), d(0.8), d(0.3), d(0.8)]),
        ] {
            let mut ch = Channel::led_strip("s", 2, PixelFormat::grbw(3000).with_white(mode));
            ch.white_level = 0.25;
            ch.set_pixel(0, Rgb::new(0.8, 0.5, 0.3));
            ch.set_pixel(1, Rgb::new(0.8, 0.5, 0.3));
            let out = bytes(&ch, 9);
            assert_eq!(out[..4], expect, "{mode:?}");
            assert_eq!(out[4..8], expect, "{mode:?}");
            assert_eq!(out[8], 0);
        }
    }

    #[test]
    fn letters_make_a_layout() {
        use PixelChannel::*;
        let w = |t| White { temperature_k: t };
        assert_eq!(PixelFormat::from_letters("grb", &[]), [Green, Red, Blue]);
        assert_eq!(PixelFormat::from_letters("r G-b x", &[]), [Red, Green, Blue]);
        assert_eq!(PixelFormat::from_letters("WW", &[]), [w(6500), w(6500)]);
        assert_eq!(PixelFormat::from_letters("", &[Red]), []);
        assert_eq!(PixelFormat::from_letters("RGBWWRGBW", &[]).len(), MAX_PIXEL_CHANNELS);
        // The whites keep their temperature by their place among the whites.
        let before = [Green, w(3000), Red, w(5000)];
        assert_eq!(PixelFormat::from_letters("WRGWW", &before), [w(3000), Red, Green, w(5000), w(6500)]);
        assert_eq!(PixelFormat::from_letters("RGBW", &before), [Red, Green, Blue, w(3000)]);
    }
}
