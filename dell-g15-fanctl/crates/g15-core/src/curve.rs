use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TempSource {
    Cpu,
    Gpu,
    #[default]
    MaxCpuGpu,
}

impl TempSource {
    pub fn label(self) -> &'static str {
        match self {
            TempSource::Cpu => "CPU Temp",
            TempSource::Gpu => "GPU Temp",
            TempSource::MaxCpuGpu => "Max (CPU, GPU)",
        }
    }

    pub fn select(self, cpu_c: f32, gpu_c: f32) -> f32 {
        match self {
            TempSource::Cpu => cpu_c,
            TempSource::Gpu => gpu_c,
            TempSource::MaxCpuGpu => cpu_c.max(gpu_c),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub temp_c: f32,
    pub speed_pct: f32,
}

impl CurvePoint {
    pub fn new(temp_c: f32, speed_pct: f32) -> Self {
        Self {
            temp_c: temp_c.clamp(20.0, 105.0),
            speed_pct: speed_pct.clamp(0.0, 100.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FanCurve {
    pub source: TempSource,
    pub hysteresis_c: f32,
    pub max_step_pct: f32,
    pub points: Vec<CurvePoint>,
}

impl Default for FanCurve {
    fn default() -> Self {
        Self::balanced(TempSource::Cpu)
    }
}

impl FanCurve {
    pub fn normalize(&mut self) {
        self.hysteresis_c = self.hysteresis_c.clamp(0.0, 15.0);
        self.max_step_pct = self.max_step_pct.clamp(1.0, 100.0);

        for p in &mut self.points {
            p.temp_c = p.temp_c.clamp(20.0, 105.0);
            p.speed_pct = p.speed_pct.clamp(0.0, 100.0);
        }

        self.points
            .sort_by(|a, b| a.temp_c.partial_cmp(&b.temp_c).unwrap_or(std::cmp::Ordering::Equal));

        // Ensure strict-ish ordering if two points collide
        let mut i = 1;
        while i < self.points.len() {
            if self.points[i].temp_c <= self.points[i - 1].temp_c + 0.5 {
                self.points[i].temp_c = (self.points[i - 1].temp_c + 0.5).min(105.0);
            }
            i += 1;
        }

        if self.points.len() < 2 {
            self.points = vec![CurvePoint::new(40.0, 0.0), CurvePoint::new(90.0, 100.0)];
        }
        if self.points.len() > 16 {
            self.points.truncate(16);
        }
    }

    pub fn evaluate(&self, temp_c: f32) -> f32 {
        if self.points.is_empty() {
            return 0.0;
        }
        if self.points.len() == 1 {
            return self.points[0].speed_pct.clamp(0.0, 100.0);
        }
        if temp_c <= self.points[0].temp_c {
            return self.points[0].speed_pct.clamp(0.0, 100.0);
        }
        let last = self.points[self.points.len() - 1];
        if temp_c >= last.temp_c {
            return last.speed_pct.clamp(0.0, 100.0);
        }

        for pair in self.points.windows(2) {
            let a = pair[0];
            let b = pair[1];
            if temp_c >= a.temp_c && temp_c <= b.temp_c {
                let span = (b.temp_c - a.temp_c).max(0.001);
                let t = (temp_c - a.temp_c) / span;
                return (a.speed_pct + (b.speed_pct - a.speed_pct) * t).clamp(0.0, 100.0);
            }
        }

        last.speed_pct.clamp(0.0, 100.0)
    }

    pub fn silent(source: TempSource) -> Self {
        Self {
            source,
            hysteresis_c: 4.0,
            max_step_pct: 6.0,
            points: vec![
                CurvePoint::new(40.0, 0.0),
                CurvePoint::new(55.0, 0.0),
                CurvePoint::new(65.0, 22.0),
                CurvePoint::new(75.0, 40.0),
                CurvePoint::new(85.0, 68.0),
                CurvePoint::new(93.0, 100.0),
            ],
        }
    }

    pub fn balanced(source: TempSource) -> Self {
        Self {
            source,
            hysteresis_c: 3.0,
            max_step_pct: 10.0,
            points: vec![
                CurvePoint::new(40.0, 0.0),
                CurvePoint::new(50.0, 18.0),
                CurvePoint::new(60.0, 34.0),
                CurvePoint::new(70.0, 52.0),
                CurvePoint::new(80.0, 74.0),
                CurvePoint::new(90.0, 100.0),
            ],
        }
    }

    pub fn gaming(source: TempSource) -> Self {
        Self {
            source,
            hysteresis_c: 2.5,
            max_step_pct: 18.0,
            points: vec![
                CurvePoint::new(35.0, 22.0),
                CurvePoint::new(48.0, 40.0),
                CurvePoint::new(58.0, 58.0),
                CurvePoint::new(68.0, 76.0),
                CurvePoint::new(78.0, 92.0),
                CurvePoint::new(85.0, 100.0),
            ],
        }
    }

    pub fn max_cool(source: TempSource) -> Self {
        Self {
            source,
            hysteresis_c: 0.0,
            max_step_pct: 100.0,
            points: vec![CurvePoint::new(30.0, 100.0), CurvePoint::new(95.0, 100.0)],
        }
    }
}

/// Stateful curve controller applying asymmetric hysteresis and rate limiting.
#[derive(Debug, Clone, Default)]
pub struct CurveState {
    peak_temp_c: Option<f32>,
    last_output_pct: f32,
}

impl CurveState {
    pub fn reset(&mut self) {
        self.peak_temp_c = None;
        self.last_output_pct = 0.0;
    }

    pub fn step(&mut self, curve: &FanCurve, current_temp_c: f32) -> f32 {
        let is_first_step = self.peak_temp_c.is_none();
        let effective_temp = match self.peak_temp_c {
            None => {
                self.peak_temp_c = Some(current_temp_c);
                current_temp_c
            }
            Some(prev) => {
                if current_temp_c >= prev {
                    self.peak_temp_c = Some(current_temp_c);
                    current_temp_c
                } else if prev - current_temp_c >= curve.hysteresis_c {
                    self.peak_temp_c = Some(current_temp_c);
                    current_temp_c
                } else {
                    prev
                }
            }
        };

        let target = curve.evaluate(effective_temp);
        let next = if is_first_step {
            target
        } else {
            let max_step = curve.max_step_pct.max(1.0);
            let delta = target - self.last_output_pct;
            if delta.abs() <= max_step {
                target
            } else if delta > 0.0 {
                self.last_output_pct + max_step
            } else {
                self.last_output_pct - max_step
            }
        };

        self.last_output_pct = next.clamp(0.0, 100.0);
        self.last_output_pct
    }

    pub fn current_pct(&self) -> f32 {
        self.last_output_pct
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_works() {
        let curve = FanCurve {
            source: TempSource::Cpu,
            hysteresis_c: 0.0,
            max_step_pct: 100.0,
            points: vec![CurvePoint::new(40.0, 0.0), CurvePoint::new(80.0, 100.0)],
        };
        assert_eq!(curve.evaluate(30.0), 0.0);
        assert_eq!(curve.evaluate(40.0), 0.0);
        assert!((curve.evaluate(60.0) - 50.0).abs() < 0.01);
        assert_eq!(curve.evaluate(80.0), 100.0);
        assert_eq!(curve.evaluate(95.0), 100.0);
    }

    #[test]
    fn hysteresis_prevents_oscillation() {
        let curve = FanCurve {
            source: TempSource::Cpu,
            hysteresis_c: 4.0,
            max_step_pct: 100.0,
            points: vec![CurvePoint::new(40.0, 0.0), CurvePoint::new(80.0, 100.0)],
        };
        let mut state = CurveState::default();
        assert!((state.step(&curve, 70.0) - 75.0).abs() < 0.01);
        // Drop of 2C < 4C hysteresis: holds at 70C target (75%)
        assert!((state.step(&curve, 68.0) - 75.0).abs() < 0.01);
        // Drop of 5C >= 4C hysteresis: moves to 65C target (62.5%)
        assert!((state.step(&curve, 65.0) - 62.5).abs() < 0.01);
    }

    #[test]
    fn rate_limit_smooths_changes() {
        let curve = FanCurve {
            source: TempSource::Cpu,
            hysteresis_c: 0.0,
            max_step_pct: 10.0,
            points: vec![CurvePoint::new(40.0, 0.0), CurvePoint::new(80.0, 100.0)],
        };
        let mut state = CurveState::default();
        // First step jumps immediately to current operating point (no ramp from 0 on startup/preset switch)
        assert!((state.step(&curve, 40.0) - 0.0).abs() < 0.01);
        // Subsequent steps respect max_step_pct
        assert!((state.step(&curve, 80.0) - 10.0).abs() < 0.01);
        assert!((state.step(&curve, 80.0) - 20.0).abs() < 0.01);
        assert!((state.step(&curve, 80.0) - 30.0).abs() < 0.01);
    }
}
