use spes_geometry::{Point, Size};
use spes_input::ScrollPhase;

const FRICTION: f32 = 6.0;
const SPRING_STIFFNESS: f32 = 180.0;
const SPRING_DAMPING: f32 = 26.0;
const OVERSCROLL_RESISTANCE: f32 = 0.35;
const MIN_VELOCITY: f32 = 0.5;
const IMPULSE: f32 = 6.0;
const TRACK_DECAY: f32 = 0.5;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScrollState {
    pub offset: Point,
    pub velocity: Point,
    pub limit: Size,
    pub tracking: bool,
    snap: Option<Point>,
}

impl ScrollState {
    pub fn new(limit: Size) -> Self {
        Self {
            offset: Point::ZERO,
            velocity: Point::ZERO,
            limit,
            tracking: false,
            snap: None,
        }
    }

    pub fn sync_limit(&mut self, limit: Size) -> bool {
        if self.limit == limit {
            return false;
        }
        self.limit = limit;
        let next = Point::new(
            clamp_axis(self.offset.x, limit.width),
            clamp_axis(self.offset.y, limit.height),
        );
        let changed = next != self.offset;
        self.offset = next;
        self.snap = None;
        if changed {
            self.velocity = Point::ZERO;
        }
        changed
    }

    pub fn snap_to(&mut self, target: Point) {
        self.tracking = false;
        self.velocity = Point::ZERO;
        self.snap = Some(target);
    }

    pub fn is_resting(&self) -> bool {
        !self.tracking
            && self.snap.is_none()
            && self.velocity == Point::ZERO
            && self.offset.x >= 0.0
            && self.offset.x <= self.limit.width
            && self.offset.y >= 0.0
            && self.offset.y <= self.limit.height
    }

    pub fn scroll_by(&mut self, delta: Point) -> bool {
        self.tracking = false;
        self.snap = None;
        let before = self.offset;
        self.offset.x = overscroll(self.offset.x, delta.x, self.limit.width);
        self.offset.y = overscroll(self.offset.y, delta.y, self.limit.height);
        let outside_x = self.offset.x < 0.0 || self.offset.x > self.limit.width;
        let outside_y = self.offset.y < 0.0 || self.offset.y > self.limit.height;
        if self.limit.width > 0.0 {
            self.velocity.x = if outside_x {
                0.0
            } else {
                self.velocity.x + delta.x * IMPULSE
            };
        } else {
            self.velocity.x = 0.0;
        }
        if self.limit.height > 0.0 {
            self.velocity.y = if outside_y {
                0.0
            } else {
                self.velocity.y + delta.y * IMPULSE
            };
        } else {
            self.velocity.y = 0.0;
        }
        self.offset != before
    }

    pub fn scroll_phase(&mut self, delta: Point, phase: ScrollPhase) -> bool {
        self.snap = None;
        let before = self.offset;
        match phase {
            ScrollPhase::Started => {
                self.tracking = true;
                self.velocity = Point::ZERO;
                self.move_direct(delta);
                self.velocity.x = estimate_velocity(0.0, delta.x, self.offset.x, self.limit.width);
                self.velocity.y = estimate_velocity(0.0, delta.y, self.offset.y, self.limit.height);
            }
            ScrollPhase::Moved => {
                self.tracking = true;
                self.move_direct(delta);
                self.velocity.x =
                    estimate_velocity(self.velocity.x, delta.x, self.offset.x, self.limit.width);
                self.velocity.y =
                    estimate_velocity(self.velocity.y, delta.y, self.offset.y, self.limit.height);
            }
            ScrollPhase::Ended => {
                self.tracking = false;
                if self.velocity.x.abs() < MIN_VELOCITY {
                    self.velocity.x = 0.0;
                }
                if self.velocity.y.abs() < MIN_VELOCITY {
                    self.velocity.y = 0.0;
                }
            }
            ScrollPhase::Cancelled => {
                self.tracking = false;
                self.velocity = Point::ZERO;
            }
        }
        self.offset != before
    }

    pub fn cancel_tracking(&mut self) {
        self.tracking = false;
        self.velocity = Point::ZERO;
        self.snap = None;
    }

    pub fn finish(&mut self) {
        self.tracking = false;
        self.velocity = Point::ZERO;
        self.snap = None;
        self.offset = Point::new(
            clamp_axis(self.offset.x, self.limit.width),
            clamp_axis(self.offset.y, self.limit.height),
        );
    }

    fn move_direct(&mut self, delta: Point) {
        self.offset.x = overscroll(self.offset.x, delta.x, self.limit.width);
        self.offset.y = overscroll(self.offset.y, delta.y, self.limit.height);
    }

    pub fn scroll_to(&mut self, offset: Point) -> bool {
        let next = Point::new(
            clamp_axis(offset.x, self.limit.width),
            clamp_axis(offset.y, self.limit.height),
        );
        let changed = next != self.offset;
        self.offset = next;
        self.velocity = Point::ZERO;
        self.tracking = false;
        self.snap = None;
        changed
    }

    pub fn step_fixed(&mut self, step: f32, steps: u32) -> bool {
        if steps == 0 {
            return false;
        }
        let before = self.offset;
        if self.tracking {
            return false;
        }
        if let Some(target) = self.snap {
            for _ in 0..steps {
                let settled_x =
                    step_snap_axis(&mut self.offset.x, &mut self.velocity.x, target.x, step);
                let settled_y =
                    step_snap_axis(&mut self.offset.y, &mut self.velocity.y, target.y, step);
                if settled_x && settled_y {
                    self.offset = target;
                    self.velocity = Point::ZERO;
                    self.snap = None;
                    break;
                }
            }
            return self.offset != before;
        }
        for _ in 0..steps {
            step_axis(
                &mut self.offset.x,
                &mut self.velocity.x,
                self.limit.width,
                step,
            );
            step_axis(
                &mut self.offset.y,
                &mut self.velocity.y,
                self.limit.height,
                step,
            );
        }
        self.offset != before
    }

    pub fn is_active(&self) -> bool {
        if self.tracking {
            return false;
        }
        self.snap.is_some()
            || self.velocity.x != 0.0
            || self.velocity.y != 0.0
            || self.offset.x < 0.0
            || self.offset.x > self.limit.width
            || self.offset.y < 0.0
            || self.offset.y > self.limit.height
    }
}

fn estimate_velocity(previous: f32, delta: f32, offset: f32, limit: f32) -> f32 {
    if limit <= 0.0 || offset < 0.0 || offset > limit {
        return 0.0;
    }
    let sample = delta * 60.0;
    (previous * TRACK_DECAY + sample * (1.0 - TRACK_DECAY)).clamp(-6000.0, 6000.0)
}

fn clamp_axis(offset: f32, limit: f32) -> f32 {
    if limit <= 0.0 {
        0.0
    } else {
        offset.clamp(0.0, limit)
    }
}

impl ScrollState {
    pub fn scroll_clamped(&mut self, delta: Point) -> Point {
        let before = self.offset;
        let target_x = clamp_axis(self.offset.x + delta.x, self.limit.width);
        let target_y = clamp_axis(self.offset.y + delta.y, self.limit.height);
        let applied = Point::new(target_x - before.x, target_y - before.y);
        self.scroll_by(applied);
        applied
    }
}

fn overscroll(current: f32, delta: f32, limit: f32) -> f32 {
    if limit <= 0.0 {
        return 0.0;
    }
    let next = current + delta;
    if next < 0.0 {
        if current < 0.0 {
            current + delta * OVERSCROLL_RESISTANCE
        } else {
            next * OVERSCROLL_RESISTANCE
        }
    } else if next > limit {
        if current > limit {
            current + delta * OVERSCROLL_RESISTANCE
        } else {
            limit + (next - limit) * OVERSCROLL_RESISTANCE
        }
    } else {
        next
    }
}

fn step_snap_axis(offset: &mut f32, velocity: &mut f32, target: f32, step: f32) -> bool {
    let displacement = target - *offset;
    if displacement.abs() <= 0.25 && velocity.abs() <= 2.0 {
        *offset = target;
        *velocity = 0.0;
        return true;
    }
    let acceleration = displacement * SPRING_STIFFNESS - *velocity * SPRING_DAMPING;
    *velocity += acceleration * step;
    let next = *offset + *velocity * step;
    if (displacement > 0.0 && next >= target) || (displacement < 0.0 && next <= target) {
        *offset = target;
        *velocity = 0.0;
        true
    } else {
        *offset = next;
        false
    }
}

fn step_axis(offset: &mut f32, velocity: &mut f32, limit: f32, step: f32) {
    if limit <= 0.0 {
        *offset = 0.0;
        *velocity = 0.0;
        return;
    }
    if *offset < 0.0 || *offset > limit {
        let bound = if *offset < 0.0 { 0.0 } else { limit };
        if (*offset - bound).abs() < 0.01 && velocity.abs() < 1.0 {
            *offset = bound;
            *velocity = 0.0;
            return;
        }
        let acceleration = (bound - *offset) * SPRING_STIFFNESS - *velocity * SPRING_DAMPING;
        *velocity += acceleration * step;
        let next = *offset + *velocity * step;
        if (*offset < 0.0 && next >= 0.0) || (*offset > limit && next <= limit) {
            *offset = bound;
            *velocity = 0.0;
        } else {
            *offset = next;
        }
        return;
    }
    *velocity *= (-FRICTION * step).exp();
    let next = *offset + *velocity * step;
    if next <= 0.0 {
        *offset = 0.0;
        *velocity = 0.0;
    } else if next >= limit {
        *offset = limit;
        *velocity = 0.0;
    } else {
        *offset = next;
        if velocity.abs() < MIN_VELOCITY {
            *velocity = 0.0;
        }
    }
}
