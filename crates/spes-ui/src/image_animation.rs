use super::{Ui, UiResources};
use spes_image::{AnimationTiming, ImageStore};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub(crate) struct ImagePlayback {
    pub frame: u32,
    pub elapsed_ms: f32,
    pub plays: u32,
    pub finished: bool,
    pub timing: AnimationTiming,
    pub asset_id: u64,
    pub asset_version: u64,
}

impl ImagePlayback {
    fn new(timing: AnimationTiming, asset_id: u64, asset_version: u64) -> Self {
        Self {
            frame: 0,
            elapsed_ms: 0.0,
            plays: 0,
            finished: false,
            timing,
            asset_id,
            asset_version,
        }
    }

    fn matches(&self, timing: &AnimationTiming, asset_id: u64, asset_version: u64) -> bool {
        self.asset_id == asset_id && self.asset_version == asset_version && self.timing == *timing
    }

    fn reset(&mut self) {
        self.frame = 0;
        self.elapsed_ms = 0.0;
        self.plays = 0;
        self.finished = false;
    }
}

pub(crate) fn sync_image_playback(
    playback: &mut HashMap<String, ImagePlayback>,
    reduce_motion: bool,
    images: &ImageStore,
    names: &HashSet<String>,
) {
    playback.retain(|name, _| names.contains(name) && images.animation_timing(name).is_some());
    for name in names {
        let Some(timing) = images.animation_timing(name) else {
            continue;
        };
        let Some(intrinsic) = images.intrinsic(name) else {
            continue;
        };
        match playback.get_mut(name) {
            Some(entry) if entry.matches(timing, intrinsic.id, intrinsic.version) => {
                if reduce_motion && entry.frame != 0 {
                    entry.frame = 0;
                    entry.elapsed_ms = 0.0;
                    entry.plays = 0;
                    entry.finished = false;
                }
            }
            Some(entry) => {
                *entry = ImagePlayback::new(timing.clone(), intrinsic.id, intrinsic.version);
            }
            None => {
                playback.insert(
                    name.clone(),
                    ImagePlayback::new(timing.clone(), intrinsic.id, intrinsic.version),
                );
            }
        }
    }
}

impl Ui {
    pub fn set_image_playing(&mut self, name: &str, playing: bool) -> bool {
        let was = !self.image_paused.contains(name);
        if playing {
            self.image_paused.remove(name);
        } else {
            self.image_paused.insert(name.to_string());
        }
        was != playing
    }

    pub fn image_playing(&self, name: &str) -> bool {
        !self.image_paused.contains(name)
    }

    pub fn image_frame(&self, name: &str) -> Option<u32> {
        self.image_playback.get(name).map(|playback| playback.frame)
    }

    pub(crate) fn images_animating(&self) -> bool {
        !self.reduce_motion
            && self
                .image_playback
                .iter()
                .any(|(name, playback)| !playback.finished && !self.image_paused.contains(name))
    }

    pub(crate) fn reset_image_playback(&mut self) -> bool {
        let mut changed = false;
        for playback in self.image_playback.values_mut() {
            if playback.frame != 0 || playback.elapsed_ms != 0.0 || playback.finished {
                changed = true;
            }
            playback.reset();
        }
        changed
    }

    pub(crate) fn advance_images_with(&mut self, resources: &UiResources, elapsed_ms: f32) -> bool {
        if self.reduce_motion || self.paused || elapsed_ms <= 0.0 {
            return false;
        }
        let names: Vec<String> = self.scene.image_names().iter().cloned().collect();
        let mut changed = false;
        for name in names {
            let paused = self.image_paused.contains(&name);
            let Some(timing) = resources.images.animation_timing(&name) else {
                continue;
            };
            let count = timing.frame_count();
            let Some(playback) = self.image_playback.get_mut(&name) else {
                continue;
            };
            if paused || playback.finished || playback.timing != *timing {
                continue;
            }
            playback.elapsed_ms += elapsed_ms;
            loop {
                let delay = playback.timing.delay_ms(playback.frame as usize);
                if playback.elapsed_ms + 1e-4 < delay {
                    break;
                }
                playback.elapsed_ms = (playback.elapsed_ms - delay).max(0.0);
                let next = playback.frame as usize + 1;
                if next < count {
                    playback.frame = next as u32;
                    changed = true;
                } else {
                    playback.plays += 1;
                    if let Some(limit) = playback.timing.loop_count()
                        && playback.plays >= limit
                    {
                        playback.frame = (count - 1) as u32;
                        playback.elapsed_ms = 0.0;
                        playback.finished = true;
                        break;
                    }
                    playback.frame = 0;
                    changed = true;
                }
            }
        }
        if changed {
            self.scene_painter.invalidate_images();
        }
        changed
    }

    pub(crate) fn image_frames(&self) -> HashMap<String, u32> {
        self.image_playback
            .iter()
            .map(|(name, playback)| (name.clone(), playback.frame))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::Ui;
    use spes_geometry::Size;
    use spes_image::{ImageSource, ImageStore};
    use spes_paint::KIND_IMAGE;
    use std::time::{Duration, Instant};

    const ANIMATED: &str = r##"
        [ui]
        width = 120
        height = 120

        [[ui.children]]
        name = "anim"
        background = { image = "anim", fit = "fill" }
        width = 32
        height = 32
    "##;

    fn gif(frames: &[([u8; 4], u16)], repeat: image::codecs::gif::Repeat) -> Vec<u8> {
        use image::codecs::gif::GifEncoder;
        use image::{Delay, Frame, RgbaImage};
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut bytes);
            encoder.set_repeat(repeat).unwrap();
            for (color, delay_ms) in frames {
                let mut image = RgbaImage::new(2, 2);
                for pixel in image.pixels_mut() {
                    *pixel = image::Rgba(*color);
                }
                encoder
                    .encode_frame(Frame::from_parts(
                        image,
                        0,
                        0,
                        Delay::from_numer_denom_ms(u32::from(*delay_ms), 1),
                    ))
                    .unwrap();
            }
        }
        bytes
    }

    fn wait_loaded(ui: &mut Ui) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            ui.update();
            if ui.image_frame("anim").is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "the animated image loaded");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn image_uv(ui: &Ui) -> [f32; 4] {
        ui.scene()
            .instances()
            .iter()
            .find(|instance| instance.kind == KIND_IMAGE)
            .expect("the animated background is painted")
            .uv
    }

    #[test]
    fn plays_pauses_switches_frames_and_converges_under_reduced_motion() {
        let mut images = ImageStore::new();
        images.insert(
            "anim",
            ImageSource::Encoded(gif(
                &[
                    ([255, 0, 0, 255], 40),
                    ([0, 255, 0, 255], 80),
                    ([0, 0, 255, 255], 120),
                ],
                image::codecs::gif::Repeat::Infinite,
            )),
        );
        let mut ui = Ui::from_toml_with_images(ANIMATED, Size::new(120.0, 120.0), images);
        wait_loaded(&mut ui);
        assert_eq!(ui.image_frame("anim"), Some(0));
        assert!(ui.is_animating());
        let first_uv = image_uv(&ui);

        ui.advance(0.05);
        assert_eq!(ui.image_frame("anim"), Some(1));
        ui.advance(0.05);
        assert_eq!(ui.image_frame("anim"), Some(1));
        ui.advance(0.05);
        assert_eq!(ui.image_frame("anim"), Some(2));
        assert_ne!(image_uv(&ui), first_uv);
        ui.advance(0.1);
        assert_eq!(ui.image_frame("anim"), Some(0));
        assert_eq!(image_uv(&ui), first_uv);

        assert!(ui.set_image_playing("anim", false));
        assert!(!ui.image_playing("anim"));
        assert!(!ui.is_animating());
        ui.advance(0.05);
        assert_eq!(ui.image_frame("anim"), Some(0));
        assert!(ui.set_image_playing("anim", true));
        assert!(ui.is_animating());
        ui.advance(0.05);
        assert_eq!(ui.image_frame("anim"), Some(1));

        ui.set_reduce_motion(true);
        assert_eq!(ui.image_frame("anim"), Some(0));
        assert!(!ui.is_animating());
        ui.advance(0.2);
        assert_eq!(ui.image_frame("anim"), Some(0));
        ui.set_reduce_motion(false);
        assert!(ui.is_animating());
        ui.advance(0.05);
        assert_eq!(ui.image_frame("anim"), Some(1));

        let mut finite = ImageStore::new();
        finite.insert(
            "anim",
            ImageSource::Encoded(gif(
                &[([10, 20, 30, 255], 30), ([40, 50, 60, 255], 30)],
                image::codecs::gif::Repeat::Finite(1),
            )),
        );
        let mut ui = Ui::from_toml_with_images(ANIMATED, Size::new(120.0, 120.0), finite);
        wait_loaded(&mut ui);
        ui.advance(0.04);
        assert_eq!(ui.image_frame("anim"), Some(1));
        ui.advance(0.04);
        assert_eq!(ui.image_frame("anim"), Some(1));
        assert!(!ui.is_animating());
    }

    #[test]
    fn reload_resets_playback_to_the_new_animation_timing() {
        let mut images = ImageStore::new();
        images.insert(
            "anim",
            ImageSource::Encoded(gif(
                &[([255, 0, 0, 255], 30), ([0, 255, 0, 255], 30)],
                image::codecs::gif::Repeat::Infinite,
            )),
        );
        let mut ui = Ui::from_toml_with_images(ANIMATED, Size::new(120.0, 120.0), images);
        wait_loaded(&mut ui);
        ui.advance(0.04);
        assert_eq!(ui.image_frame("anim"), Some(1));

        ui.lock_resources().load_image(
            "anim",
            ImageSource::Encoded(gif(
                &[
                    ([1, 2, 3, 255], 100),
                    ([4, 5, 6, 255], 100),
                    ([7, 8, 9, 255], 100),
                ],
                image::codecs::gif::Repeat::Infinite,
            )),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            ui.update();
            let ready = ui.lock_resources().images().animation_frame_count("anim") == Some(3);
            if ready && ui.image_frame("anim") == Some(0) {
                break;
            }
            assert!(Instant::now() < deadline, "the reloaded animation synced");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(ui.is_animating());
        ui.advance(0.05);
        assert_eq!(ui.image_frame("anim"), Some(0));
        ui.advance(0.06);
        assert_eq!(ui.image_frame("anim"), Some(1));
    }
}
