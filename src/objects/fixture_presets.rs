//! Fixture templates that need no typing: the kinds of light almost everyone
//! patches. A preset only builds an ordinary `Fixture`; once added it is a
//! template like any other and can be edited freely.

use super::channel::{Channel, ColorMode, PixelFormat};
use super::fixture::Fixture;

/// Pixel count a strip gets when added without asking.
pub const DEFAULT_PIXELS: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetKind {
    Dimmer,
    Rgb,
    Rgbw,
    RgbDimmer,
    MovingHead,
    LedStrip,
}

pub struct Preset {
    pub kind: PresetKind,
    pub name: &'static str,
    pub description: &'static str,
    /// True when the number of pixels and their layout are part of the choice.
    pub needs_pixels: bool,
}

pub fn presets() -> &'static [Preset] {
    &[
        Preset { kind: PresetKind::Dimmer, name: "Dimmer", description: "One channel of brightness.", needs_pixels: false },
        Preset { kind: PresetKind::Rgb, name: "RGB", description: "Red, green and blue on three channels.", needs_pixels: false },
        Preset { kind: PresetKind::Rgbw, name: "RGBW", description: "Red, green, blue and a white on four channels.", needs_pixels: false },
        Preset { kind: PresetKind::RgbDimmer, name: "RGB + dimmer", description: "A dimmer channel, then red, green and blue.", needs_pixels: false },
        Preset { kind: PresetKind::MovingHead, name: "Moving head", description: "Pan and tilt (16 bit), a dimmer and RGB: eight channels.", needs_pixels: false },
        Preset { kind: PresetKind::LedStrip, name: "LED strip", description: "A strip of pixels, each with the layout you pick.", needs_pixels: true },
    ]
}

/// The pixel layouts a strip preset offers. The editor of a template has more
/// (and free letters) once the strip is added.
pub fn strip_layouts() -> [(&'static str, PixelFormat); 5] {
    [
        ("RGB", PixelFormat::rgb()),
        ("GRB", PixelFormat::grb()),
        ("RGBW", PixelFormat::rgbw(6500)),
        ("GRBW", PixelFormat::grbw(6500)),
        ("GRBWW", PixelFormat::grbww(3000, 6500)),
    ]
}

fn with_channels(name: impl Into<String>, channels: Vec<Channel>) -> Fixture {
    let mut f = Fixture::new(0, name);
    for ch in channels {
        f.add_channel(ch);
    }
    f
}

pub fn dimmer() -> Fixture {
    with_channels("Dimmer", vec![Channel::dimmer("Dimmer")])
}

pub fn rgb() -> Fixture {
    with_channels("RGB", vec![Channel::color("Color", ColorMode::rgb())])
}

pub fn rgbw() -> Fixture {
    with_channels("RGBW", vec![Channel::color("Color", ColorMode::Leds(PixelFormat::rgbw(6500)))])
}

pub fn rgb_dimmer() -> Fixture {
    with_channels("RGB + dimmer", vec![
        Channel::dimmer("Dimmer"),
        Channel::color("Color", ColorMode::rgb()),
    ])
}

pub fn moving_head() -> Fixture {
    with_channels("Moving head", vec![
        Channel::pan_tilt("Pan/Tilt", true),
        Channel::dimmer("Dimmer"),
        Channel::color("Color", ColorMode::rgb()),
    ])
}

/// The name carries count and layout, so that the same strip added twice is
/// recognised as the template it already made.
pub fn led_strip(pixels: usize, format: PixelFormat) -> Fixture {
    let name = format!("LED strip {} x {}", pixels, format.label());
    with_channels(name, vec![Channel::led_strip("Strip", pixels, format)])
}

impl Preset {
    /// `pixels` and `format` only matter for a preset with `needs_pixels`.
    pub fn build(&self, pixels: usize, format: &PixelFormat) -> Fixture {
        match self.kind {
            PresetKind::Dimmer => dimmer(),
            PresetKind::Rgb => rgb(),
            PresetKind::Rgbw => rgbw(),
            PresetKind::RgbDimmer => rgb_dimmer(),
            PresetKind::MovingHead => moving_head(),
            PresetKind::LedStrip => led_strip(pixels.max(1), format.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_builds_with_the_footprint_it_describes() {
        let expected = [1, 3, 4, 4, 8, DEFAULT_PIXELS * 3];
        assert_eq!(presets().len(), expected.len());
        for (p, want) in presets().iter().zip(expected) {
            let f = p.build(DEFAULT_PIXELS, &PixelFormat::rgb());
            assert_eq!(f.dmx_footprint(), want, "{}", p.name);
            assert_eq!(f.id, 0);
            assert!(!f.channels.is_empty());
        }
    }

    #[test]
    fn only_the_strip_needs_pixels() {
        let needing: Vec<_> = presets().iter().filter(|p| p.needs_pixels).map(|p| p.kind).collect();
        assert_eq!(needing, [PresetKind::LedStrip]);
    }

    #[test]
    fn a_strip_takes_pixels_times_bytes_per_pixel() {
        for (label, format) in strip_layouts() {
            let f = led_strip(10, format.clone());
            assert_eq!(f.dmx_footprint(), 10 * format.bytes_per_pixel(), "{label}");
            assert!(f.name.ends_with(label));
        }
    }

    #[test]
    fn moving_head_channels_follow_each_other() {
        let f = moving_head();
        let offsets: Vec<u16> = f.channels.iter().map(|c| c.offset).collect();
        assert_eq!(offsets, [0, 4, 5]);
    }
}
