use std::f32::consts::TAU;

pub const SAMPLE_RATE: u32 = 48_000;
const FADE_FRAMES: u32 = SAMPLE_RATE / 20;

#[derive(Clone, Copy)]
pub enum Channel {
    Left,
    Right,
    Both,
}

pub struct Tone {
    channel: Channel,
    start_hz: f32,
    end_hz: f32,
    amplitude: i16,
    frames: u32,
    position: u32,
    phase: f32,
}

impl Tone {
    pub fn new(channel: Channel, start_hz: f32, end_hz: f32, amplitude: i16, seconds: u32) -> Self {
        Self {
            channel,
            start_hz,
            end_hz,
            amplitude,
            frames: SAMPLE_RATE * seconds,
            position: 0,
            phase: 0.0,
        }
    }
}

impl Iterator for Tone {
    type Item = [u8; 4];

    fn next(&mut self) -> Option<Self::Item> {
        if self.position >= self.frames {
            return None;
        }
        let remaining = self.frames - 1 - self.position;
        let envelope = self.position.min(remaining).min(FADE_FRAMES) as f32 / FADE_FRAMES as f32;
        let value = (self.phase.sin() * self.amplitude as f32 * envelope) as i16;
        let progress = self.position as f32 / (self.frames - 1).max(1) as f32;
        let frequency = self.start_hz + (self.end_hz - self.start_hz) * progress;
        self.phase += TAU * frequency / SAMPLE_RATE as f32;
        if self.phase >= TAU {
            self.phase -= TAU;
        }
        self.position += 1;

        let (left, right) = match self.channel {
            Channel::Left => (value, 0),
            Channel::Right => (0, value),
            Channel::Both => (value, value),
        };
        let left = left.to_le_bytes();
        let right = right.to_le_bytes();
        Some([left[0], left[1], right[0], right[1]])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(frame: [u8; 4]) -> (i16, i16) {
        (
            i16::from_le_bytes([frame[0], frame[1]]),
            i16::from_le_bytes([frame[2], frame[3]]),
        )
    }

    #[test]
    fn channels_duration_bounds_and_fades() {
        for channel in [Channel::Left, Channel::Right, Channel::Both] {
            let frames: Vec<_> = Tone::new(channel, 440.0, 440.0, 2048, 1).collect();
            assert_eq!(frames.len(), SAMPLE_RATE as usize);
            assert_eq!(frames.first(), Some(&[0; 4]));
            assert_eq!(frames.last(), Some(&[0; 4]));
            let mut peak = 0;
            let mut negative = false;
            for frame in frames {
                let (left, right) = decode(frame);
                match channel {
                    Channel::Left => assert_eq!(right, 0),
                    Channel::Right => assert_eq!(left, 0),
                    Channel::Both => assert_eq!(left, right),
                }
                peak = peak.max(left.abs()).max(right.abs());
                negative |= left < 0 || right < 0;
            }
            assert!((2040..=2048).contains(&peak));
            assert!(negative);
        }
    }

    #[test]
    fn sweep_increases_pitch_and_level_steps_increase_amplitude() {
        let samples: Vec<_> = Tone::new(Channel::Both, 200.0, 2000.0, 2048, 2)
            .map(|frame| decode(frame).0)
            .collect();
        let crossings = |slice: &[i16]| {
            slice
                .windows(2)
                .filter(|pair| pair[0] <= 0 && pair[1] > 0)
                .count()
        };
        let quarter = SAMPLE_RATE as usize / 4;
        let early = crossings(&samples[quarter..2 * quarter]);
        let late = crossings(&samples[6 * quarter..7 * quarter]);
        assert!((130..=140).contains(&early));
        assert!((410..=420).contains(&late));

        let mut previous = 0;
        for amplitude in [512, 1024, 2048, 4096] {
            let peak = Tone::new(Channel::Both, 440.0, 440.0, amplitude, 1)
                .map(|frame| decode(frame).0.abs())
                .max()
                .unwrap();
            assert!((amplitude - 8..=amplitude).contains(&peak));
            assert!(peak > previous);
            previous = peak;
        }
    }
}
