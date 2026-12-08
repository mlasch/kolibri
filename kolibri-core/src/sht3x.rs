//! Sensirion `SHT3x` (SHT30, SHT31, SHT35) temperature and humidity sensor on I2C.
//!
//! Single-shot measurements without clock stretching, so the bus is free while
//! the sensor converts and the display can keep flushing in between.

use embassy_time::{Duration, Timer};
use embedded_hal_async::i2c::I2c;

use crate::temperature::{Celsius, Humidity, Reading, Source};

/// The two addresses the ADDR pin selects: low (`0x44`) or high (`0x45`).
pub const ADDRESSES: [u8; 2] = [0x44, 0x45];

/// Single shot, high repeatability, clock stretching disabled.
const MEASURE: [u8; 2] = [0x24, 0x00];

/// Worst-case conversion time at high repeatability is 15 ms.
const CONVERSION: Duration = Duration::from_millis(16);

/// Why a measurement failed.
#[derive(Debug)]
pub enum Error<E> {
    /// The bus transfer failed; a NACK here usually means nothing at that address.
    Bus(E),
    /// A word arrived with a bad checksum.
    Crc,
}

/// An `SHT3x` at whichever of [`ADDRESSES`] answers first.
pub struct Sht3x<I2C> {
    i2c: I2C,
    address: Option<u8>,
}

impl<I2C: I2c> Sht3x<I2C> {
    /// Wraps the bus. The address is found on the first [`Source::read`].
    #[must_use]
    pub const fn new(i2c: I2C) -> Self {
        Self { i2c, address: None }
    }

    async fn measure(&mut self, address: u8) -> Result<Reading, Error<I2C::Error>> {
        self.i2c
            .write(address, &MEASURE)
            .await
            .map_err(Error::Bus)?;
        Timer::after(CONVERSION).await;
        let mut frame = [0u8; 6];
        self.i2c
            .read(address, &mut frame)
            .await
            .map_err(Error::Bus)?;
        parse(frame)
    }
}

impl<I2C: I2c> Source for Sht3x<I2C> {
    const LABEL: &'static str = "sht3x";
    /// Power-up time is at most 1.5 ms.
    const WARMUP: Duration = Duration::from_millis(2);

    async fn read(&mut self) -> Option<Reading> {
        if let Some(address) = self.address {
            return self
                .measure(address)
                .await
                .inspect_err(|e| log::warn!("sht3x at 0x{address:02x}: {e:?}"))
                .ok();
        }
        for address in ADDRESSES {
            match self.measure(address).await {
                Ok(reading) => {
                    log::info!("sht3x on 0x{address:02x}");
                    self.address = Some(address);
                    return Some(reading);
                }
                // Something acknowledged, so this is the sensor; keep it.
                Err(Error::Crc) => {
                    log::warn!("sht3x on 0x{address:02x}: bad checksum");
                    self.address = Some(address);
                    return None;
                }
                Err(Error::Bus(_)) => {}
            }
        }
        log::warn!("no sht3x on 0x44 or 0x45 (check SDA/SCL and power)");
        None
    }
}

/// CRC-8, polynomial `0x31`, initial value `0xFF`, as the datasheet specifies.
fn crc8(data: [u8; 2]) -> u8 {
    let mut crc = 0xFF_u8;
    for byte in data {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 0x80 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x31
            };
        }
    }
    crc
}

/// Checks one big-endian word against the checksum byte that follows it.
fn word(bytes: [u8; 3]) -> Option<u16> {
    let data = [bytes[0], bytes[1]];
    (crc8(data) == bytes[2]).then(|| u16::from_be_bytes(data))
}

/// Decodes temperature word, checksum, humidity word, checksum.
fn parse<E>(frame: [u8; 6]) -> Result<Reading, Error<E>> {
    let [t0, t1, tc, h0, h1, hc] = frame;
    let t = word([t0, t1, tc]).ok_or(Error::Crc)?;
    let h = word([h0, h1, hc]).ok_or(Error::Crc)?;
    Ok(Reading {
        temperature: celsius(t),
        humidity: Some(humidity(h)),
    })
}

/// `T = -45 + 175 * raw / 65535`, rounded to a tenth. Spans -45.0..=130.0.
fn celsius(raw: u16) -> Celsius {
    let tenths = -450 + (1750 * i32::from(raw) + 32767) / 65535;
    Celsius::from_tenths(tenths as i16)
}

/// `RH = 100 * raw / 65535`, rounded to a tenth. Spans 0.0..=100.0.
fn humidity(raw: u16) -> Humidity {
    let tenths = (1000 * u32::from(raw) + 32767) / 65535;
    Humidity::from_tenths(tenths as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_the_datasheet_example() {
        assert_eq!(crc8([0xBE, 0xEF]), 0x92);
    }

    #[test]
    fn conversions_cover_the_full_range() {
        assert_eq!(celsius(0).tenths(), -450);
        assert_eq!(celsius(u16::MAX).tenths(), 1300);
        assert_eq!(humidity(0).tenths(), 0);
        assert_eq!(humidity(u16::MAX).tenths(), 1000);
    }

    #[test]
    fn parses_a_frame() {
        let reading = parse::<()>([0x66, 0x66, 0x93, 0x80, 0x00, 0xA2]).unwrap();
        assert_eq!(reading.temperature.tenths(), 250);
        assert_eq!(reading.humidity.map(Humidity::tenths), Some(500));
    }

    #[test]
    fn rejects_a_corrupt_word() {
        assert!(matches!(
            parse::<()>([0x66, 0x66, 0x93, 0x80, 0x01, 0xA2]),
            Err(Error::Crc)
        ));
        assert!(matches!(
            parse::<()>([0x66, 0x67, 0x93, 0x80, 0x00, 0xA2]),
            Err(Error::Crc)
        ));
    }
}
