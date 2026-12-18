#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumericValue {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub jump: f64,
}

impl NumericValue {
    pub fn new(value: f64, min: f64, max: f64, step: f64, jump: f64) -> Self {
        assert!(
            value.is_finite() && min.is_finite() && max.is_finite(),
            "numeric range values are finite"
        );
        assert!(min <= max, "a numeric range has min <= max");
        assert!(
            step.is_finite() && step > 0.0,
            "a numeric range step is positive and finite"
        );
        assert!(
            jump.is_finite() && jump > 0.0,
            "a numeric range jump is positive and finite"
        );
        Self {
            value: value.clamp(min, max),
            min,
            max,
            step,
            jump,
        }
    }

    pub fn clamp_value(&self, value: f64) -> f64 {
        assert!(value.is_finite(), "a numeric value is finite");
        value.clamp(self.min, self.max)
    }

    pub fn snap(&self, value: f64) -> f64 {
        let clamped = self.clamp_value(value);
        let steps = ((clamped - self.min) / self.step).round();
        (self.min + steps * self.step).clamp(self.min, self.max)
    }

    pub fn stepped(&self, direction: f64) -> f64 {
        assert!(direction.is_finite(), "a numeric step direction is finite");
        let current = self.snap(self.value);
        self.clamp_value(current + direction * self.step)
    }

    pub fn jumped(&self, direction: f64) -> f64 {
        assert!(direction.is_finite(), "a numeric jump direction is finite");
        let current = self.snap(self.value);
        self.clamp_value(current + direction * self.jump)
    }
}
