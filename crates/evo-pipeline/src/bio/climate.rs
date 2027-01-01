//! RFC 0005-style uncertain physical quantities (`nominal ± std_dev`) and climate stress scenarios.

use std::{
    fmt,
    ops::{Add, Mul, Sub},
};

use serde::Serialize;

/// Scalar value carrying first-order standard uncertainty (`nominal ± std_dev`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Uncertain {
    pub nominal: f64,
    pub std_dev: f64,
}

impl Uncertain {
    pub fn new(nominal: f64, std_dev: f64) -> Self {
        Self {
            nominal,
            std_dev: std_dev.abs(),
        }
    }

    pub fn exact(nominal: f64) -> Self {
        Self {
            nominal,
            std_dev: 0.0,
        }
    }

    /// Scaling by an exact constant.
    pub fn scale(self, factor: f64) -> Self {
        Self {
            nominal: self.nominal * factor,
            std_dev: self.std_dev * factor.abs(),
        }
    }

    /// Weighted sum of independent uncertain terms.
    pub fn weighted_sum(terms: &[(f64, Self)]) -> Self {
        let mut nominal = 0.0;
        let mut var = 0.0;
        for &(w, u) in terms {
            nominal += w * u.nominal;
            let s = w * u.std_dev;
            var += s * s;
        }
        Self {
            nominal,
            std_dev: var.sqrt(),
        }
    }

    /// Ratio `std_dev / |nominal|`, guarding near-zero nominals.
    pub fn relative_uncertainty(self) -> f64 {
        self.std_dev / self.nominal.abs().max(1e-6)
    }

    /// Approximate probability `P(X > threshold)` assuming `X ~ Normal(nominal, std_dev^2)`.
    pub fn prob_exceeds(self, threshold: f64) -> f64 {
        if self.std_dev <= 1e-12 {
            return if self.nominal > threshold { 1.0 } else { 0.0 };
        }
        let z = (self.nominal - threshold) / (self.std_dev * std::f64::consts::SQRT_2);
        0.5 * (1.0 + erf_approx(z))
    }
}

/// Independent addition: `sigma = sqrt(sa^2 + sb^2)`.
impl Add for Uncertain {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            nominal: self.nominal + other.nominal,
            std_dev: self.std_dev.hypot(other.std_dev),
        }
    }
}

/// Independent subtraction: `sigma = sqrt(sa^2 + sb^2)`.
impl Sub for Uncertain {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self {
            nominal: self.nominal - other.nominal,
            std_dev: self.std_dev.hypot(other.std_dev),
        }
    }
}

/// Independent multiplication (first-order linear error propagation).
impl Mul for Uncertain {
    type Output = Self;

    fn mul(self, other: Self) -> Self {
        let nominal = self.nominal * other.nominal;
        let std_dev = (other.nominal * self.std_dev).hypot(self.nominal * other.std_dev);
        Self { nominal, std_dev }
    }
}

impl fmt::Display for Uncertain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.2} ± {:.2}", self.nominal, self.std_dev)
    }
}

/// Abramowitz & Stegun 7.1.26 approximation to `erf(x)` (max error < 1.5e-7).
fn erf_approx(x: f64) -> f64 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let x = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * x);
    let poly = (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736)
        * t
        + 0.254_829_592)
        * t;
    sign * (1.0 - poly * (-x * x).exp())
}

/// Projected regional climate stress scenario with typed units and `±` uncertainty.
#[derive(Debug, Clone, Serialize)]
pub struct ClimateScenario {
    pub name: String,
    /// Projected mean growing-season warming relative to baseline (`degC`).
    pub delta_temp_c: Uncertain,
    /// Projected annual precipitation (`mm/yr`).
    pub annual_rain_mm: Uncertain,
    /// Mean daytime vapor pressure deficit (`kPa`).
    pub vpd_kpa: Uncertain,
    /// Soil electrical conductivity / salinity stress (`dS/m`).
    pub salinity_ds_m: Uncertain,
}

impl ClimateScenario {
    /// Severe 2050 aridification scenario (SSP5-8.5 dryland belt).
    pub fn ssp5_85_arid() -> Self {
        Self {
            name: "SSP5-8.5-Arid-2050".to_string(),
            delta_temp_c: Uncertain::new(3.2, 0.5),
            annual_rain_mm: Uncertain::new(180.0, 25.0),
            vpd_kpa: Uncertain::new(2.6, 0.3),
            salinity_ds_m: Uncertain::new(6.5, 0.8),
        }
    }

    /// Moderate 2050 warming scenario (SSP2-4.5 semi-arid belt).
    pub fn ssp2_45_semi_arid() -> Self {
        Self {
            name: "SSP2-4.5-SemiArid-2050".to_string(),
            delta_temp_c: Uncertain::new(1.9, 0.3),
            annual_rain_mm: Uncertain::new(340.0, 35.0),
            vpd_kpa: Uncertain::new(1.7, 0.2),
            salinity_ds_m: Uncertain::new(3.2, 0.4),
        }
    }

    /// Dimensionless composite aridity & heat stress demand in `[0.5, 2.5]` with uncertainty.
    pub fn stress_severity(&self) -> Uncertain {
        // Higher delta_temp, higher VPD, higher salinity, and lower rainfall amplify stress.
        let temp_term = self.delta_temp_c.scale(0.18);
        let vpd_term = self.vpd_kpa.scale(0.22);
        let sal_term = self.salinity_ds_m.scale(0.05);
        let rain_deficit = (Uncertain::exact(600.0) - self.annual_rain_mm).scale(0.0012);
        Uncertain::exact(0.5) + temp_term + vpd_term + sal_term + rain_deficit
    }
}
