use crate::style::{Easing, VisualStyle, VisualStylePatch};
use std::num::NonZeroU32;

#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    pub at: f32,
    pub style: VisualStylePatch,
    pub easing: Option<Easing>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationIterations {
    Count(NonZeroU32),
    Infinite,
}

impl AnimationIterations {
    pub const ONCE: Self = match NonZeroU32::new(1) {
        Some(count) => Self::Count(count),
        None => unreachable!(),
    };

    pub fn count(self) -> Option<u32> {
        match self {
            Self::Count(count) => Some(count.get()),
            Self::Infinite => None,
        }
    }
}

impl Default for AnimationIterations {
    fn default() -> Self {
        Self::ONCE
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnimationDirection {
    #[default]
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

impl AnimationDirection {
    pub fn parse(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "normal" => Self::Normal,
            "reverse" => Self::Reverse,
            "alternate" => Self::Alternate,
            "alternate_reverse" => Self::AlternateReverse,
            other => panic!("unknown animation direction {other:?}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnimationFill {
    None,
    Forwards,
    Backwards,
    #[default]
    Both,
}

impl AnimationFill {
    pub fn parse(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "none" => Self::None,
            "forwards" => Self::Forwards,
            "backwards" => Self::Backwards,
            "both" => Self::Both,
            other => panic!("unknown animation fill {other:?}"),
        }
    }

    pub fn forwards(self) -> bool {
        matches!(self, Self::Forwards | Self::Both)
    }

    pub fn backwards(self) -> bool {
        matches!(self, Self::Backwards | Self::Both)
    }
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
    pub iterations: AnimationIterations,
    pub direction: AnimationDirection,
    pub fill: AnimationFill,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimationGroup {
    pub delay_ms: f32,
    pub stagger_ms: f32,
    pub children: Vec<Animation>,
    pub iterations: AnimationIterations,
    pub direction: AnimationDirection,
    pub fill: AnimationFill,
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

    pub fn iterations(&self) -> AnimationIterations {
        match self {
            Self::Track(track) => track.iterations,
            Self::Group(group) => group.iterations,
        }
    }

    pub fn direction(&self) -> AnimationDirection {
        match self {
            Self::Track(track) => track.direction,
            Self::Group(group) => group.direction,
        }
    }

    pub fn fill(&self) -> AnimationFill {
        match self {
            Self::Track(track) => track.fill,
            Self::Group(group) => group.fill,
        }
    }

    fn delay_ms(&self) -> f32 {
        match self {
            Self::Track(track) => track.delay_ms,
            Self::Group(group) => group.delay_ms,
        }
    }

    fn active_duration_ms(&self) -> Option<f32> {
        match self {
            Self::Track(track) => Some(track.duration_ms),
            Self::Group(group) => {
                group
                    .children
                    .iter()
                    .enumerate()
                    .try_fold(0.0f32, |longest, (index, child)| {
                        let child_total = child.total_duration_ms()?;
                        Some(longest.max(index as f32 * group.stagger_ms + child_total))
                    })
            }
        }
    }

    pub fn total_duration_ms(&self) -> Option<f32> {
        let active = self.active_duration_ms()?;
        let count = self.iterations().count()?;
        let total = self.delay_ms() + active * count as f32;
        assert!(total.is_finite(), "an animation duration is finite");
        Some(total)
    }

    pub fn end_ms(&self) -> f32 {
        self.delay_ms() + self.active_duration_ms().unwrap_or(f32::INFINITY)
    }

    pub fn sample(&self, base: &VisualStyle, elapsed_ms: f32) -> VisualStylePatch {
        let delay = self.delay_ms();
        let local = elapsed_ms - delay;
        if local < 0.0 {
            return if self.fill().backwards() {
                let progress = self.frame_progress(0, 0.0);
                self.sample_local_progress(base, progress)
            } else {
                VisualStylePatch::default()
            };
        }
        let active = self
            .active_duration_ms()
            .expect("an animation has a finite active duration");
        if let Some(count) = self.iterations().count() {
            let total = active * count as f32;
            if local >= total {
                return if self.fill().forwards() {
                    let progress = self.frame_progress(u64::from(count - 1), 1.0);
                    self.sample_local_progress(base, progress)
                } else {
                    VisualStylePatch::default()
                };
            }
        }
        let iteration = if active > 0.0 {
            (local / active).floor() as u64
        } else {
            0
        };
        let within = if active > 0.0 {
            ((local - iteration as f32 * active) / active).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let progress = self.frame_progress(iteration, within);
        self.sample_local_progress(base, progress)
    }

    pub fn sample_at_end(&self, base: &VisualStyle) -> VisualStylePatch {
        match self.iterations().count() {
            Some(count) => {
                let active = self
                    .active_duration_ms()
                    .expect("an animation has a finite active duration");
                self.sample(base, self.delay_ms() + active * count as f32)
            }
            None => {
                let progress = self.frame_progress(0, 1.0);
                self.sample_local_progress(base, progress)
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

    pub fn sample_style_at_end(&self, base: &VisualStyle) -> VisualStyle {
        let mut style = base.clone();
        self.sample_at_end(base).apply(&mut style);
        style
    }

    pub fn sample_style_progress(&self, base: &VisualStyle, progress: f32) -> VisualStyle {
        let mut style = base.clone();
        self.sample_progress(base, progress).apply(&mut style);
        style
    }

    fn frame_progress(&self, iteration: u64, progress: f32) -> f32 {
        match self.direction() {
            AnimationDirection::Normal => progress,
            AnimationDirection::Reverse => 1.0 - progress,
            AnimationDirection::Alternate => {
                if iteration.is_multiple_of(2) {
                    progress
                } else {
                    1.0 - progress
                }
            }
            AnimationDirection::AlternateReverse => {
                if iteration.is_multiple_of(2) {
                    1.0 - progress
                } else {
                    progress
                }
            }
        }
    }

    fn sample_local_progress(&self, base: &VisualStyle, progress: f32) -> VisualStylePatch {
        match self {
            Self::Track(track) => track.sample_progress(base, progress),
            Self::Group(group) => {
                let active = group
                    .active_duration_ms()
                    .expect("an animation group has a finite active duration");
                let elapsed = progress * active;
                let mut patch = VisualStylePatch::default();
                for (index, child) in group.children.iter().enumerate() {
                    let local = elapsed - index as f32 * group.stagger_ms;
                    patch.overlay(&child.sample(base, local));
                }
                patch
            }
        }
    }
}

impl AnimationGroup {
    fn active_duration_ms(&self) -> Option<f32> {
        self.children
            .iter()
            .enumerate()
            .try_fold(0.0f32, |longest, (index, child)| {
                let child_total = child.total_duration_ms()?;
                Some(longest.max(index as f32 * self.stagger_ms + child_total))
            })
    }
}

impl KeyframeTrack {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Background;

    fn base() -> VisualStyle {
        VisualStyle {
            background: Background::none(),
            border_gradient: None,
            path: None,
            clip_path: None,
            mask: None,
            mask_mode: crate::style::MaskMode::Alpha,
            border_color: crate::style::BorderColors::all(spes_color::Color::BLACK),
            border_style: crate::style::BorderStyles::default(),
            radius: spes_geometry::Corners::ZERO,
            text_color: spes_color::Color::WHITE,
            opacity: 1.0,
            blur: 0.0,
            translate_x: 0.0,
            translate_y: 0.0,
            rotate: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            skew_x: 0.0,
            skew_y: 0.0,
            shadows: Vec::new(),
            filter: crate::style::FilterMatrix::IDENTITY,
            backdrop_blur: 0.0,
            backdrop_filter: crate::style::FilterMatrix::IDENTITY,
        }
    }

    fn opacity_track(
        iterations: AnimationIterations,
        direction: AnimationDirection,
        fill: AnimationFill,
    ) -> Animation {
        use crate::style::StylePatch;
        let start = StylePatch {
            opacity: Some(0.0),
            ..StylePatch::default()
        };
        let end = StylePatch {
            opacity: Some(1.0),
            ..StylePatch::default()
        };
        Animation::Track(KeyframeTrack {
            duration_ms: 100.0,
            delay_ms: 10.0,
            easing: Easing::Linear,
            keyframes: vec![
                Keyframe {
                    at: 0.0,
                    style: VisualStylePatch::from_style_patch(&start),
                    easing: None,
                },
                Keyframe {
                    at: 1.0,
                    style: VisualStylePatch::from_style_patch(&end),
                    easing: None,
                },
            ],
            timeline: AnimationTimeline::Time,
            iterations,
            direction,
            fill,
        })
    }

    #[test]
    fn lifecycle_samples_iterations_directions_and_fill() {
        let base = base();
        let twice = opacity_track(
            AnimationIterations::Count(NonZeroU32::new(2).unwrap()),
            AnimationDirection::Normal,
            AnimationFill::None,
        );
        assert_eq!(twice.total_duration_ms(), Some(210.0));
        assert_eq!(twice.sample_style(&base, 5.0).opacity, 1.0);
        assert!((twice.sample_style(&base, 60.0).opacity - 0.5).abs() < 0.001);
        assert!((twice.sample_style(&base, 110.0).opacity - 0.0).abs() < 0.001);
        assert!((twice.sample_style(&base, 160.0).opacity - 0.5).abs() < 0.001);
        assert_eq!(twice.sample_style(&base, 220.0).opacity, 1.0);

        let backwards = opacity_track(
            AnimationIterations::ONCE,
            AnimationDirection::Reverse,
            AnimationFill::Both,
        );
        assert_eq!(backwards.sample_style(&base, 0.0).opacity, 1.0);
        assert!((backwards.sample_style(&base, 60.0).opacity - 0.5).abs() < 0.001);
        assert_eq!(backwards.sample_style(&base, 120.0).opacity, 0.0);

        let alternate = opacity_track(
            AnimationIterations::Count(NonZeroU32::new(3).unwrap()),
            AnimationDirection::Alternate,
            AnimationFill::Forwards,
        );
        assert_eq!(alternate.total_duration_ms(), Some(310.0));
        assert!((alternate.sample_style(&base, 60.0).opacity - 0.5).abs() < 0.001);
        assert_eq!(alternate.sample_style(&base, 110.0).opacity, 1.0);
        assert!((alternate.sample_style(&base, 160.0).opacity - 0.5).abs() < 0.001);
        assert_eq!(alternate.sample_style(&base, 210.0).opacity, 0.0);
        assert!((alternate.sample_style(&base, 220.0).opacity - 0.1).abs() < 0.001);
        assert_eq!(alternate.sample_style(&base, 400.0).opacity, 1.0);
        assert_eq!(alternate.sample_style_at_end(&base).opacity, 1.0);

        let infinite = opacity_track(
            AnimationIterations::Infinite,
            AnimationDirection::Alternate,
            AnimationFill::None,
        );
        assert_eq!(infinite.total_duration_ms(), None);
        assert_eq!(infinite.sample_style(&base, 110.0).opacity, 1.0);
        assert_eq!(infinite.sample_style_at_end(&base).opacity, 1.0);
    }
}
