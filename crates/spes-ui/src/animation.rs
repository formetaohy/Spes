use spes_document::{Easing, Spring, Transition, VisualStyle};

pub(crate) struct VisualAnimation {
    pub from: VisualStyle,
    pub to: VisualStyle,
    spec: Transition,
    elapsed_ms: f32,
    progress: f32,
    velocity: f32,
    done: bool,
}

impl VisualAnimation {
    pub fn new(from: VisualStyle, to: VisualStyle, spec: Transition) -> Self {
        let done = match spec {
            Transition::Instant => true,
            Transition::Tween { duration_ms, .. } => duration_ms <= 0.0,
            Transition::Spring(_) => from == to,
        };
        Self {
            from,
            to,
            spec,
            elapsed_ms: 0.0,
            progress: 0.0,
            velocity: 0.0,
            done,
        }
    }

    pub fn current(&self) -> VisualStyle {
        if self.done {
            return self.to.clone();
        }
        let t = match self.spec {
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
        };
        self.from.lerp(&self.to, t)
    }

    pub fn step(&mut self, dt_seconds: f32) {
        if self.done {
            return;
        }
        match self.spec {
            Transition::Instant => {
                self.done = true;
            }
            Transition::Tween { duration_ms, .. } => {
                self.elapsed_ms += dt_seconds * 1000.0;
                if self.elapsed_ms >= duration_ms {
                    self.elapsed_ms = duration_ms;
                    self.done = true;
                }
            }
            Transition::Spring(spring) => self.step_spring(spring, dt_seconds),
        }
    }

    fn step_spring(&mut self, spring: Spring, dt_seconds: f32) {
        if dt_seconds <= 0.0 {
            return;
        }
        let steps = (dt_seconds * 240.0).ceil().max(1.0) as u32;
        let step = dt_seconds / steps as f32;
        for _ in 0..steps {
            let acceleration = (spring.stiffness * (1.0 - self.progress)
                - spring.damping * self.velocity)
                / spring.mass;
            self.velocity += acceleration * step;
            self.progress += self.velocity * step;
            if (1.0 - self.progress).abs() < 1e-4 && self.velocity.abs() < 1e-4 {
                self.progress = 1.0;
                self.velocity = 0.0;
                self.done = true;
                break;
            }
        }
    }

    pub fn is_done(&self) -> bool {
        self.done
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
