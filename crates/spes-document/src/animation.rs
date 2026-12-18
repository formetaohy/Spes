use crate::style::{Easing, VisualStyle, VisualStylePatch};

#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    pub at: f32,
    pub style: VisualStylePatch,
    pub easing: Option<Easing>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimelineAxis {
    #[default]
    Vertical,
    Horizontal,
}

impl TimelineAxis {
    pub fn parse(name: &str) -> Self {
        match name {
            "vertical" => Self::Vertical,
            "horizontal" => Self::Horizontal,
            other => panic!("unknown timeline axis {other:?}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimelineRange {
    pub start: f32,
    pub end: f32,
}

impl Default for TimelineRange {
    fn default() -> Self {
        Self {
            start: 0.0,
            end: 1.0,
        }
    }
}

impl TimelineRange {
    pub fn new(start: f32, end: f32) -> Self {
        assert!(
            start.is_finite() && end.is_finite() && 0.0 <= start && start < end && end <= 1.0,
            "a timeline range satisfies 0 <= start < end <= 1"
        );
        Self { start, end }
    }

    pub fn apply(self, progress: f32) -> f32 {
        ((progress - self.start) / (self.end - self.start)).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnimationTimeline {
    Time,
    Scroll {
        container: Option<String>,
        axis: TimelineAxis,
        range: TimelineRange,
    },
    View {
        container: Option<String>,
        axis: TimelineAxis,
        range: TimelineRange,
    },
}

impl AnimationTimeline {
    pub fn is_time(&self) -> bool {
        matches!(self, Self::Time)
    }

    pub fn container(&self) -> Option<&str> {
        match self {
            Self::Time => None,
            Self::Scroll { container, .. } | Self::View { container, .. } => container.as_deref(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyframeTrack {
    pub duration_ms: f32,
    pub delay_ms: f32,
    pub easing: Easing,
    pub keyframes: Vec<Keyframe>,
    pub timeline: AnimationTimeline,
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
    pub fn is_time_based(&self) -> bool {
        match self {
            Self::Track(track) => track.timeline.is_time(),
            Self::Group(_) => true,
        }
    }

    pub fn timeline(&self) -> Option<&AnimationTimeline> {
        match self {
            Self::Track(track) => Some(&track.timeline),
            Self::Group(_) => None,
        }
    }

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

    pub fn sample_progress(&self, base: &VisualStyle, progress: f32) -> VisualStylePatch {
        match self {
            Self::Track(track) => track.sample_progress(base, progress),
            Self::Group(_) => panic!("a timeline-driven animation is a single keyframe track"),
        }
    }

    pub fn sample_style(&self, base: &VisualStyle, elapsed_ms: f32) -> VisualStyle {
        let mut style = base.clone();
        self.sample(base, elapsed_ms).apply(&mut style);
        style
    }

    pub fn sample_style_progress(&self, base: &VisualStyle, progress: f32) -> VisualStyle {
        let mut style = base.clone();
        self.sample_progress(base, progress).apply(&mut style);
        style
    }
}

impl KeyframeTrack {
    fn sample(&self, base: &VisualStyle, elapsed_ms: f32) -> VisualStylePatch {
        let progress = if self.duration_ms <= 0.0 {
            1.0
        } else {
            ((elapsed_ms - self.delay_ms) / self.duration_ms).clamp(0.0, 1.0)
        };
        self.sample_progress(base, progress)
    }

    fn sample_progress(&self, base: &VisualStyle, progress: f32) -> VisualStylePatch {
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
        let progress = progress.clamp(0.0, 1.0);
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
