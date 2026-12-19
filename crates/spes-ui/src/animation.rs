use spes_document::{Animation, Easing, Spring, Transition, VisualStyle};
use spes_geometry::Rect;

pub(crate) const FIXED_STEP_SECONDS: f64 = 1.0 / 240.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ClockDelta {
    pub elapsed_ms: f32,
    pub fixed_steps: u32,
    pub fixed_step: f32,
}

#[derive(Debug, Default)]
pub(crate) struct MotionClock {
    elapsed_ms: f64,
    accumulator: f64,
}

impl MotionClock {
    pub fn advance(&mut self, seconds: f32) -> ClockDelta {
        assert!(
            seconds.is_finite() && seconds >= 0.0,
            "the frame delta is a finite non-negative duration"
        );
        let seconds_f64 = f64::from(seconds);
        self.elapsed_ms += seconds_f64 * 1000.0;
        self.accumulator += seconds_f64;
        let steps = ((self.accumulator / FIXED_STEP_SECONDS) + 1e-5).floor() as u32;
        self.accumulator -= f64::from(steps) * FIXED_STEP_SECONDS;
        if self.accumulator < 0.0 {
            self.accumulator = 0.0;
        }
        ClockDelta {
            elapsed_ms: (seconds_f64 * 1000.0) as f32,
            fixed_steps: steps,
            fixed_step: FIXED_STEP_SECONDS as f32,
        }
    }

    pub fn elapsed_ms(&self) -> f64 {
        self.elapsed_ms
    }

    pub fn reset(&mut self) {
        self.elapsed_ms = 0.0;
        self.accumulator = 0.0;
    }
}

pub(crate) struct MotionCurve {
    spec: Transition,
    elapsed_ms: f32,
    progress: f32,
    velocity: f32,
    done: bool,
}

impl MotionCurve {
    pub fn new(spec: Transition, settled: bool) -> Self {
        let done = settled
            || match spec {
                Transition::Instant => true,
                Transition::Tween { duration_ms, .. } => duration_ms <= 0.0,
                Transition::Spring(_) => false,
            };
        Self {
            spec,
            elapsed_ms: 0.0,
            progress: 0.0,
            velocity: 0.0,
            done,
        }
    }

    pub fn sample(&self) -> f32 {
        if self.done {
            return 1.0;
        }
        match self.spec {
            Transition::Instant => 1.0,
            Transition::Tween {
                duration_ms,
                easing,
            } => {
                let raw = if duration_ms <= 0.0 {
                    1.0
                } else {
                    (self.elapsed_ms / duration_ms).clamp(0.0, 1.0)
                };
                ease(easing, raw)
            }
            Transition::Spring(_) => self.progress.clamp(0.0, 1.0),
        }
    }

    pub fn step(&mut self, delta: ClockDelta) {
        if self.done {
            return;
        }
        match self.spec {
            Transition::Instant => {
                self.done = true;
            }
            Transition::Tween { duration_ms, .. } => {
                self.elapsed_ms += delta.elapsed_ms;
                if self.elapsed_ms >= duration_ms {
                    self.elapsed_ms = duration_ms;
                    self.done = true;
                }
            }
            Transition::Spring(spring) => {
                for _ in 0..delta.fixed_steps {
                    self.step_spring(spring, delta.fixed_step);
                    if self.done {
                        break;
                    }
                }
            }
        }
    }

    fn step_spring(&mut self, spring: Spring, dt_seconds: f32) {
        if dt_seconds <= 0.0 {
            return;
        }
        let acceleration = (spring.stiffness * (1.0 - self.progress)
            - spring.damping * self.velocity)
            / spring.mass;
        self.velocity += acceleration * dt_seconds;
        self.progress += self.velocity * dt_seconds;
        if (1.0 - self.progress).abs() < 1e-4 && self.velocity.abs() < 1e-4 {
            self.progress = 1.0;
            self.velocity = 0.0;
            self.done = true;
        }
    }

    pub fn finish(&mut self) {
        self.done = true;
        self.progress = 1.0;
        self.velocity = 0.0;
        if let Transition::Tween { duration_ms, .. } = self.spec {
            self.elapsed_ms = duration_ms;
        }
    }

    pub fn is_done(&self) -> bool {
        self.done
    }
}

pub(crate) struct VisualAnimation {
    pub from: VisualStyle,
    pub to: VisualStyle,
    curve: MotionCurve,
}

impl VisualAnimation {
    pub fn new(from: VisualStyle, to: VisualStyle, spec: Transition) -> Self {
        let settled = from == to;
        Self {
            from,
            to,
            curve: MotionCurve::new(spec, settled),
        }
    }

    pub fn current(&self) -> VisualStyle {
        if self.curve.is_done() {
            return self.to.clone();
        }
        self.from.lerp(&self.to, self.curve.sample())
    }

    pub fn step(&mut self, delta: ClockDelta) {
        self.curve.step(delta);
    }

    pub fn finish(&mut self) {
        self.curve.finish();
    }

    pub fn is_done(&self) -> bool {
        self.curve.is_done()
    }
}

pub(crate) struct LayoutAnimation {
    from: Rect,
    to: Rect,
    curve: MotionCurve,
}

impl LayoutAnimation {
    pub fn new(from: Rect, to: Rect, spec: Transition) -> Self {
        let settled = from == to;
        Self {
            from,
            to,
            curve: MotionCurve::new(spec, settled),
        }
    }

    pub fn current(&self) -> Rect {
        if self.curve.is_done() {
            return self.to;
        }
        lerp_rect(self.from, self.to, self.curve.sample())
    }

    pub fn target(&self) -> Rect {
        self.to
    }

    pub fn step(&mut self, delta: ClockDelta) {
        self.curve.step(delta);
    }

    pub fn is_done(&self) -> bool {
        self.curve.is_done()
    }
}

fn lerp_rect(from: Rect, to: Rect, t: f32) -> Rect {
    let width = (from.size.width + (to.size.width - from.size.width) * t).max(0.0);
    let height = (from.size.height + (to.size.height - from.size.height) * t).max(0.0);
    Rect::new(
        from.origin.x + (to.origin.x - from.origin.x) * t,
        from.origin.y + (to.origin.y - from.origin.y) * t,
        width,
        height,
    )
}

pub(crate) struct KeyframeAnimation {
    name: String,
    specification: Animation,
    base: VisualStyle,
    elapsed_ms: f32,
    progress: f32,
    driven: bool,
    done: bool,
}

impl KeyframeAnimation {
    pub fn new(name: String, specification: Animation, base: VisualStyle) -> Self {
        let driven = !specification.is_time_based();
        let done = !driven
            && specification
                .total_duration_ms()
                .is_some_and(|total| total <= 0.0);
        Self {
            name,
            specification,
            base,
            elapsed_ms: 0.0,
            progress: 0.0,
            driven,
            done,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_driven(&self) -> bool {
        self.driven
    }

    pub fn progress(&self) -> f32 {
        self.progress
    }

    pub fn set_progress(&mut self, progress: f32) {
        assert!(
            self.driven,
            "only a timeline-driven animation sweeps progress"
        );
        self.progress = progress.clamp(0.0, 1.0);
    }

    pub fn current(&self) -> VisualStyle {
        if self.driven {
            return self
                .specification
                .sample_style_progress(&self.base, self.progress);
        }
        if self.done {
            return self.specification.sample_style_at_end(&self.base);
        }
        self.specification.sample_style(&self.base, self.elapsed_ms)
    }

    pub fn end_style(&self) -> VisualStyle {
        if self.driven {
            return self.specification.sample_style_progress(&self.base, 1.0);
        }
        self.specification.sample_style_at_end(&self.base)
    }

    pub fn step(&mut self, delta: ClockDelta) {
        if self.done || self.driven {
            return;
        }
        self.elapsed_ms += delta.elapsed_ms;
        if let Some(total) = self.specification.total_duration_ms()
            && self.elapsed_ms >= total
        {
            self.elapsed_ms = total;
            self.done = true;
        }
    }

    pub fn finish(&mut self) {
        if self.driven {
            self.progress = 1.0;
        } else if let Some(total) = self.specification.total_duration_ms() {
            self.elapsed_ms = total;
        } else {
            self.elapsed_ms = self.specification.end_ms();
        }
        self.done = true;
    }

    pub fn set_base(&mut self, base: VisualStyle) {
        self.base = base;
    }

    pub fn is_done(&self) -> bool {
        self.done
    }
}

pub(crate) enum NodeAnimation {
    Transition(Box<VisualAnimation>),
    Keyframes(Box<KeyframeAnimation>),
}

impl NodeAnimation {
    pub fn current(&self) -> VisualStyle {
        match self {
            Self::Transition(animation) => animation.current(),
            Self::Keyframes(animation) => animation.current(),
        }
    }

    pub fn step(&mut self, delta: ClockDelta) {
        match self {
            Self::Transition(animation) => animation.step(delta),
            Self::Keyframes(animation) => animation.step(delta),
        }
    }

    pub fn finish(&mut self) {
        match self {
            Self::Transition(animation) => animation.finish(),
            Self::Keyframes(animation) => animation.finish(),
        }
    }

    pub fn end_style(&self) -> VisualStyle {
        match self {
            Self::Transition(animation) => animation.to.clone(),
            Self::Keyframes(animation) => animation.end_style(),
        }
    }

    pub fn is_done(&self) -> bool {
        match self {
            Self::Transition(animation) => animation.is_done(),
            Self::Keyframes(animation) => animation.is_done(),
        }
    }

    pub fn transition_target(&self) -> Option<&VisualStyle> {
        match self {
            Self::Transition(animation) => Some(&animation.to),
            Self::Keyframes(_) => None,
        }
    }

    pub fn is_driven(&self) -> bool {
        match self {
            Self::Transition(_) => false,
            Self::Keyframes(animation) => animation.is_driven(),
        }
    }

    pub fn set_progress(&mut self, progress: f32) -> bool {
        match self {
            Self::Transition(_) => false,
            Self::Keyframes(animation) => {
                if !animation.is_driven() || animation.progress() == progress {
                    return false;
                }
                animation.set_progress(progress);
                true
            }
        }
    }

    pub fn driven_timeline(&self) -> Option<&spes_document::AnimationTimeline> {
        match self {
            Self::Transition(_) => None,
            Self::Keyframes(animation) if animation.is_driven() => {
                animation.specification.timeline()
            }
            Self::Keyframes(_) => None,
        }
    }

    pub fn set_keyframe_base(&mut self, base: VisualStyle) -> bool {
        match self {
            Self::Transition(_) => false,
            Self::Keyframes(animation) => {
                animation.set_base(base);
                true
            }
        }
    }

    pub fn keyframe_name(&self) -> Option<&str> {
        match self {
            Self::Transition(_) => None,
            Self::Keyframes(animation) => Some(animation.name()),
        }
    }
}

fn ease(easing: Easing, t: f32) -> f32 {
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
