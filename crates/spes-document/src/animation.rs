use crate::style::{Easing, VisualStyle, VisualStylePatch};

#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    pub at: f32,
    pub style: VisualStylePatch,
    pub easing: Option<Easing>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyframeTrack {
    pub duration_ms: f32,
    pub delay_ms: f32,
    pub easing: Easing,
    pub keyframes: Vec<Keyframe>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimationGroup {
    pub delay_ms: f32,
    pub stagger_ms: f32,
    pub children: Vec<Animation>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Animation {
    Track(KeyframeTrack),
    Group(AnimationGroup),
}

impl Animation {
    pub fn end_ms(&self) -> f32 {
        match self {
            Self::Track(track) => track.delay_ms + track.duration_ms,
            Self::Group(group) => group
                .children
                .iter()
                .enumerate()
                .map(|(index, child)| index as f32 * group.stagger_ms + child.end_ms())
                .fold(group.delay_ms, f32::max),
        }
    }

    pub fn sample(&self, base: &VisualStyle, elapsed_ms: f32) -> VisualStylePatch {
        match self {
            Self::Track(track) => track.sample(base, elapsed_ms),
            Self::Group(group) => {
                let mut patch = VisualStylePatch::default();
                for (index, child) in group.children.iter().enumerate() {
                    let local = elapsed_ms - group.delay_ms - index as f32 * group.stagger_ms;
                    patch.overlay(&child.sample(base, local));
                }
                patch
            }
        }
    }

    pub fn sample_style(&self, base: &VisualStyle, elapsed_ms: f32) -> VisualStyle {
        let mut style = base.clone();
        self.sample(base, elapsed_ms).apply(&mut style);
        style
    }
}

impl KeyframeTrack {
    fn sample(&self, base: &VisualStyle, elapsed_ms: f32) -> VisualStylePatch {
        assert!(
            !self.keyframes.is_empty(),
            "a keyframe track contains at least one keyframe"
        );
        let mut mask = VisualStylePatch::default();
        for keyframe in &self.keyframes {
            mask.overlay(&keyframe.style);
        }
        let style_at = |keyframe: &Keyframe| {
            let mut style = base.clone();
            keyframe.style.apply(&mut style);
            style
        };
        let progress = if self.duration_ms <= 0.0 {
            1.0
        } else {
            ((elapsed_ms - self.delay_ms) / self.duration_ms).clamp(0.0, 1.0)
        };
        let first = &self.keyframes[0];
        if progress <= first.at {
            return mask.capture(&style_at(first));
        }
        let last = self
            .keyframes
            .last()
            .expect("the keyframe track is non-empty");
        if progress >= last.at {
            return mask.capture(&style_at(last));
        }
        for pair in self.keyframes.windows(2) {
            let start = &pair[0];
            let end = &pair[1];
            if progress <= end.at {
                let span = end.at - start.at;
                let raw = if span <= f32::EPSILON {
                    1.0
                } else {
                    (progress - start.at) / span
                };
                let easing = start.easing.unwrap_or(self.easing);
                let t = ease(easing, raw);
                let interpolated = style_at(start).lerp(&style_at(end), t);
                return mask.capture(&interpolated);
            }
        }
        mask.capture(&style_at(last))
    }
}

pub fn ease(easing: Easing, t: f32) -> f32 {
    match easing {
        Easing::Linear => t,
        Easing::EaseIn => t * t * t,
        Easing::EaseOut => {
            let inverse = 1.0 - t;
            1.0 - inverse * inverse * inverse
        }
        Easing::EaseInOut => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                let inverse = -2.0 * t + 2.0;
                1.0 - inverse * inverse * inverse / 2.0
            }
        }
    }
}
