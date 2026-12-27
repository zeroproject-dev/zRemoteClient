//! FreeRDP cumulative RDPGFX counters. Surface commands, decoder pictures
//! and complete graphics frames have independent cardinalities.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Totals {
    pub frames: u64,
    pub pending: u64,
    pub avc_commands: u64,
    pub avc_bytes: u64,
    pub avc420: u64,
    pub avc444: u64,
    pub errors: u64,
    pub buffered: u64,
    pub decode_ns: u64,
    pub planar_bytes: u64,
    pub progressive_bytes: u64,
}
impl Totals {
    pub fn pictures(self) -> u64 {
        self.avc420.saturating_add(self.avc444)
    }
    pub fn label(self) -> &'static str {
        match (self.avc420 > 0, self.avc444 > 0) {
            (true, true) => "RDPGFX · H.264",
            (true, false) => "H.264 · AVC420",
            (false, true) => "H.264 · AVC444",
            _ => "RDPGFX",
        }
    }
    fn calls(self) -> u64 {
        self.pictures()
            .saturating_add(self.buffered)
            .saturating_add(self.errors)
    }
    pub fn decode_ms(self, previous: Self) -> Option<f64> {
        let attempts = self.calls().checked_sub(previous.calls())?;
        let time = self.decode_ns.checked_sub(previous.decode_ns)?;
        (attempts != 0 && time > 0).then(|| time as f64 / attempts as f64 / 1e6)
    }
}

#[derive(Default)]
pub struct Counters {
    pub totals: Totals,
    pub decode_ms: Option<f64>,
}
impl Counters {
    pub fn update(&mut self, next: Totals) {
        self.decode_ms = next.decode_ms(self.totals);
        self.totals = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn h264_requires_decoded_pictures_and_resets_between_connections() {
        let mut meter = Counters::default();
        let received = Totals {
            avc_commands: 3,
            avc_bytes: 100,
            errors: 1,
            buffered: 2,
            decode_ns: 12_000_000,
            ..Default::default()
        };
        meter.update(received);
        assert_eq!(meter.totals.label(), "RDPGFX");
        assert_eq!(meter.decode_ms, Some(4.));
        let first = Totals {
            avc420: 5,
            decode_ns: 22_000_000,
            ..received
        };
        meter.update(first);
        assert_eq!(meter.totals.label(), "H.264 · AVC420");
        assert_eq!(meter.decode_ms, Some(2.));
        meter.update(first);
        assert_eq!(meter.decode_ms, None);
        meter.update(Default::default());
        assert_eq!(meter.decode_ms, None);
        assert_eq!(meter.totals.pictures(), 0);
    }
}
