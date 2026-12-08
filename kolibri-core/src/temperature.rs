//! Reading a temperature, and a humidity where the source has one, from
//! wherever the board happens to keep them.

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, watch::Watch};
use embassy_time::{Duration, Ticker, Timer};

/// How often the source is sampled.
pub const PERIOD: Duration = Duration::from_secs(2);

/// The most recent reading. A `Watch` so readers can peek without consuming it.
pub static LATEST: Watch<CriticalSectionRawMutex, Reading, 1> = Watch::new();

/// A temperature in tenths of a degree Celsius; integer to avoid float formatting.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Celsius(i16);

impl Celsius {
    /// Wraps a reading that is already in tenths of a degree.
    #[must_use]
    pub const fn from_tenths(tenths: i16) -> Self {
        Self(tenths)
    }

    /// Converts from degrees, truncating toward zero.
    #[must_use]
    pub fn from_degrees(degrees: f32) -> Self {
        Self((degrees * 10.0) as i16)
    }

    /// The reading in tenths of a degree.
    #[must_use]
    pub const fn tenths(self) -> i16 {
        self.0
    }
}

impl core::fmt::Display for Celsius {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let whole = self.0 / 10;
        let frac = (self.0 % 10).unsigned_abs();
        // Integer division drops the sign between -0.9 and 0.0, so write it out.
        let sign = if self.0 < 0 && whole == 0 { "-" } else { "" };
        write!(f, "{sign}{whole}.{frac}")
    }
}

/// Relative humidity in tenths of a percent, 0..=1000.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Humidity(u16);

impl Humidity {
    /// Wraps a reading that is already in tenths of a percent.
    #[must_use]
    pub const fn from_tenths(tenths: u16) -> Self {
        Self(tenths)
    }

    /// The reading in tenths of a percent.
    #[must_use]
    pub const fn tenths(self) -> u16 {
        self.0
    }
}

impl core::fmt::Display for Humidity {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}.{}", self.0 / 10, self.0 % 10)
    }
}

/// One sample from a [`Source`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Reading {
    /// The temperature.
    pub temperature: Celsius,
    /// The relative humidity, if the source measures one.
    pub humidity: Option<Humidity>,
}

/// Something that can be asked for a temperature. `async` so I2C parts fit too.
// Single-threaded executor, so no `Send` bounds needed.
#[allow(async_fn_in_trait)]
pub trait Source {
    /// Short on-screen label for what the reading describes.
    const LABEL: &'static str;

    /// Settling time after power-up before the first read.
    const WARMUP: Duration;

    /// Takes one reading; `None` if it failed (the caller retries).
    async fn read(&mut self) -> Option<Reading>;
}

/// Samples `source` every [`PERIOD`] and publishes each reading to [`LATEST`].
pub async fn run<S: Source>(mut source: S) {
    let sender = LATEST.sender();

    Timer::after(S::WARMUP).await;

    let mut ticker = Ticker::every(PERIOD);

    loop {
        match source.read().await {
            Some(reading) => {
                match reading.humidity {
                    Some(rh) => log::info!(
                        "{} temperature {} C, humidity {rh} %",
                        S::LABEL,
                        reading.temperature
                    ),
                    None => log::info!("{} temperature {} C", S::LABEL, reading.temperature),
                }
                sender.send(reading);
            }
            None => log::warn!("temperature read failed"),
        }
        ticker.next().await;
    }
}

#[cfg(test)]
mod tests {
    use std::string::ToString;

    use super::*;

    #[test]
    fn celsius_keeps_the_sign_below_zero() {
        assert_eq!(Celsius::from_tenths(-5).to_string(), "-0.5");
        assert_eq!(Celsius::from_tenths(-125).to_string(), "-12.5");
        assert_eq!(Celsius::from_tenths(217).to_string(), "21.7");
    }

    #[test]
    fn humidity_prints_one_decimal() {
        assert_eq!(Humidity::from_tenths(0).to_string(), "0.0");
        assert_eq!(Humidity::from_tenths(452).to_string(), "45.2");
        assert_eq!(Humidity::from_tenths(1000).to_string(), "100.0");
    }
}
