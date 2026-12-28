// Buffer position arithmetic of the Synchronous Audio Router driver, from its
// `driver/docs/behavior.md`, sections 6 and 9 (MIT).

pub(crate) const FRAMES: usize = crate::speaker::SAMPLE_RATE as usize / 100;
const SAMPLE_BYTES: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Registers {
    pub(crate) generation: u32,
    pub(crate) position: usize,
    pub(crate) offset: usize,
    pub(crate) size: usize,
    pub(crate) notifications: u32,
    pub(crate) channels: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) samples: Vec<[usize; 2]>,
    pub(crate) position: usize,
    pub(crate) notify: bool,
}

impl Registers {
    pub(crate) fn step(&self, area: usize) -> Option<Step> {
        let running = self.generation & 1 == 1;
        let bytes = FRAMES * SAMPLE_BYTES * self.channels;
        let end = self.offset.checked_add(self.size)?;
        let mut places = [self.size, self.position, self.offset].into_iter();
        let aligned = places.all(|at| at.is_multiple_of(SAMPLE_BYTES));
        let valid = (1..=2).contains(&self.channels)
            && aligned
            && end <= area
            && bytes <= self.size
            && self.position < self.size;
        if !running || !valid {
            return None;
        }
        let at = |frame: usize, channel: usize| {
            let sample = frame * self.channels + channel.min(self.channels - 1);
            self.offset + (self.position + sample * SAMPLE_BYTES) % self.size
        };
        let position = (self.position + bytes) % self.size;
        let half = self.size / 2;
        let wrapped = self.position >= half && position < half;
        let passed_half = self.position < half && position >= half;
        Some(Step {
            samples: (0..FRAMES).map(|f| [at(f, 0), at(f, 1)]).collect(),
            position,
            notify: self.notifications >= 1 && wrapped || self.notifications >= 2 && passed_half,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: usize = 1 << 16;

    fn registers() -> Registers {
        Registers {
            generation: 3,
            position: 0,
            offset: 1000,
            size: FRAMES * 2 * 4,
            notifications: 2,
            channels: 2,
        }
    }

    #[test]
    fn goes_around_the_buffer_and_notifies_twice() {
        let mut r = registers();
        let first = r.step(AREA).unwrap();
        assert_eq!(first.samples.len(), FRAMES);
        assert_eq!(first.samples[..2], [[1000, 1002], [1004, 1006]]);
        assert_eq!((first.position, first.notify), (FRAMES * 4, true));
        r.position = first.position;
        let second = r.step(AREA).unwrap();
        assert_eq!((second.position, second.notify), (0, true));
        r.notifications = 1;
        assert!(r.step(AREA).unwrap().notify);
        r.position = 0;
        assert!(!r.step(AREA).unwrap().notify);
    }

    #[test]
    fn wraps_within_a_step() {
        let mut r = registers();
        r.position = r.size - 4;
        let step = r.step(AREA).unwrap();
        assert_eq!(step.samples[0], [1000 + r.size - 4, 1000 + r.size - 2]);
        assert_eq!(step.samples[1], [1000, 1002]);
    }

    #[test]
    fn plays_mono_on_both_sides() {
        let mut r = registers();
        r.channels = 1;
        let step = r.step(AREA).unwrap();
        assert_eq!(step.samples[..2], [[1000, 1000], [1002, 1002]]);
        assert_eq!(step.position, FRAMES * 2);
    }

    #[test]
    fn ignores_stopped_streams_and_invalid_registers() {
        let good = registers();
        let bad = [
            Registers {
                generation: 2,
                ..good
            },
            Registers {
                position: good.size,
                ..good
            },
            Registers {
                position: 1,
                ..good
            },
            Registers {
                offset: AREA,
                ..good
            },
            Registers {
                offset: usize::MAX,
                ..good
            },
            Registers { size: 0, ..good },
            Registers { size: 100, ..good },
            Registers {
                channels: 0,
                ..good
            },
            Registers {
                channels: 8,
                ..good
            },
        ];
        for r in bad {
            assert_eq!(r.step(AREA), None, "{r:?}");
        }
    }
}
