//! Safe sample conversion, also used to test the tap without an audio device.
#![forbid(unsafe_code)]

pub const FFT_SIZE: usize = 1024;

#[cfg(any(not(windows), test))]
#[derive(Clone, Copy, Default)]
pub(super) struct Buffer<'a> {
    pub bytes: &'a [u8],
    pub channels: usize,
}

pub(super) struct Ring {
    samples: [f32; FFT_SIZE],
    pos: usize,
    fresh: bool,
}
impl Default for Ring {
    fn default() -> Self {
        Self {
            samples: [0.0; FFT_SIZE],
            pos: 0,
            fresh: false,
        }
    }
}

impl Ring {
    // All buffers represent the same interval. Never wait or allocate here.
    #[cfg(any(not(windows), test))]
    pub fn push(&mut self, buffers: &[Buffer<'_>]) {
        let mut frames = usize::MAX;
        let mut channels = 0;
        if !(1..=32).contains(&buffers.len()) {
            return;
        }
        for b in buffers {
            if !(1..=32).contains(&b.channels) {
                return;
            }
            channels += b.channels;
            frames = frames.min(b.bytes.len() / (4 * b.channels));
        }
        for i in frames.saturating_sub(FFT_SIZE)..frames {
            let mut sum = 0.0;
            for b in buffers {
                let stride = b.channels * 4;
                for sample in b.bytes[i * stride..(i + 1) * stride].as_chunks::<4>().0 {
                    sum += f32::from_ne_bytes(*sample);
                }
            }
            self.samples[self.pos] = if sum.is_finite() {
                sum / channels as f32
            } else {
                0.0
            };
            self.pos = (self.pos + 1) % FFT_SIZE;
            self.fresh = true;
        }
    }

    #[cfg(any(windows, test))]
    pub fn push_interleaved(&mut self, data: &[f32], channels: usize) {
        if !(1..=32).contains(&channels) {
            return;
        }
        let frames = data.len() / channels;
        for frame in data[frames.saturating_sub(FFT_SIZE) * channels..].chunks_exact(channels) {
            let level = frame.iter().sum::<f32>() / (channels as f32);
            self.samples[self.pos] = if level.is_finite() { level } else { 0. };
            self.pos = (self.pos + 1) % FFT_SIZE;
            self.fresh = true;
        }
    }
    pub fn take(&mut self) -> Option<([f32; FFT_SIZE], usize)> {
        if !std::mem::take(&mut self.fresh) {
            return None;
        }
        Some((self.samples, self.pos))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bytes(data: &[f32]) -> Vec<u8> {
        data.iter().flat_map(|x| x.to_ne_bytes()).collect()
    }
    #[test]
    fn mono_mix_is_identical_for_planar_and_interleaved() {
        let mut ring = Ring::default();
        ring.push(&[Buffer {
            bytes: &bytes(&[0.5, -0.5, 1.0, 0.5]),
            channels: 2,
        }]);
        let a = ring.take().unwrap();
        assert_eq!(&a.0[..2], &[0.0, 0.75]);
        assert!(ring.take().is_none());
        let mut ring = Ring::default();
        ring.push(&[
            Buffer {
                bytes: &bytes(&[0.5, 1.0]),
                channels: 1,
            },
            Buffer {
                bytes: &bytes(&[-0.5, 0.5]),
                channels: 1,
            },
        ]);
        assert_eq!(a, ring.take().unwrap());
    }
    #[test]
    fn invalid_or_truncated_input_never_leaks_into_next_frame() {
        let mut ring = Ring::default();
        ring.push(&[Buffer::default()]);
        ring.push(&[Buffer {
            bytes: &[1, 2, 3],
            channels: 1,
        }]);
        assert!(ring.take().is_none());
        ring.push(&[Buffer {
            bytes: &bytes(&[f32::NAN; FFT_SIZE + 3]),
            channels: 1,
        }]);
        let (data, pos) = ring.take().unwrap();
        assert_eq!(pos, 0);
        assert!(data.iter().all(|v| *v == 0.0));
    }
}

#[test]
fn loopback_averages_complete_frames_only() {
    let mut ring = Ring::default();
    ring.push_interleaved(&[1., 0.5, f32::NAN, 0., 0.2], 2);
    let (values, n) = ring.take().unwrap();
    assert_eq!(n, 2);
    assert_eq!(values[..2], [0.75, 0.]);
    assert!(ring.take().is_none());
}
