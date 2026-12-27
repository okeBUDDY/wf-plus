//! RIFF WAVE decoding (CSndFileWAV): 8-bit unsigned, 16, 24 or 32-bit signed
//! PCM and 32 or 64-bit float, mono or stereo, into a
//! [`SoundBuffer`](super::SoundBuffer).

use super::SoundBuffer;
use std::sync::Arc;

/// Decodes a WAVE file. A chunk of an odd size is followed by a pad byte;
/// the original never skips it, so a file written without one is read too.
pub fn decode(bytes: &[u8], group: usize) -> Result<SoundBuffer, String> {
    decode_chunks(bytes, group, true).or_else(|e| decode_chunks(bytes, group, false).map_err(|_| e))
}

fn decode_chunks(bytes: &[u8], group: usize, padded: bool) -> Result<SoundBuffer, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF WAVE file".into());
    }
    let u16_at = |o: usize| u16::from_le_bytes([bytes[o], bytes[o + 1]]);
    let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let mut at = 12usize;
    let mut format: Option<(u16, u16, u32, u16)> = None;
    while at.saturating_add(8) <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32_at(at + 4) as usize;
        let body = at + 8;
        let end = body.saturating_add(size).min(bytes.len());
        match id {
            b"fmt " if size >= 16 && end - body >= 16 => {
                let mut tag = u16_at(body);
                // WAVE_FORMAT_EXTENSIBLE: the format is the SubFormat's
                // first two bytes.
                if tag == 0xfffe && end - body >= 26 {
                    tag = u16_at(body + 24);
                }
                format = Some((tag, u16_at(body + 2), u32_at(body + 4), u16_at(body + 14)));
            }
            b"data" => {
                let (tag, channels, rate, bits) = format.ok_or("data before fmt")?;
                let channels = channels.max(1) as usize;
                let data = &bytes[body..end];
                let mut samples = Vec::new();
                let read: fn(&[u8]) -> f32 = match (tag, bits) {
                    (1, 8) => |b| (b[0] as f32 - 128.0) / 128.0,
                    (1, 16) => |b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0,
                    (1, 24) => |b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
                    (1, 32) => |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
                    (3, 32) => |b| finite(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                    (3, 64) => |b| finite(f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32),
                    _ => return Err(format!("unsupported WAVE format {tag}, {bits} bits")),
                };
                let width = bits as usize / 8;
                let sample = |i: usize| read(&data[i * width..][..width]);
                let frames = data.len() / width / channels;
                samples.reserve(frames * 2);
                for f in 0..frames {
                    let l = sample(f * channels);
                    let r = if channels > 1 { sample(f * channels + 1) } else { l };
                    samples.push(l);
                    samples.push(r);
                }
                return Ok(SoundBuffer { samples: Arc::new(samples), rate, group });
            }
            _ => {}
        }
        at = body.saturating_add(size).saturating_add(if padded { size & 1 } else { 0 });
    }
    Err("no data chunk".into())
}

/// A float sample within full scale; silence for a NaN.
fn finite(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(-1.0, 1.0) }
}

#[cfg(test)]
mod tests {
    fn wav(tag: u16, bits: u16, extensible: bool, data: &[u8]) -> Vec<u8> {
        let mut w = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        w.extend_from_slice(&if extensible { 40u32 } else { 16 }.to_le_bytes());
        w.extend_from_slice(&if extensible { 0xfffe } else { tag }.to_le_bytes());
        w.extend_from_slice(&[1, 0]);
        w.extend_from_slice(&48000u32.to_le_bytes());
        w.extend_from_slice(&(48000 * bits as u32 / 8).to_le_bytes());
        w.extend_from_slice(&(bits / 8).to_le_bytes());
        w.extend_from_slice(&bits.to_le_bytes());
        if extensible {
            w.extend_from_slice(&[22, 0]);
            w.extend_from_slice(&bits.to_le_bytes());
            w.extend_from_slice(&4u32.to_le_bytes());
            w.extend_from_slice(&tag.to_le_bytes());
            w.extend_from_slice(b"\0\0\0\0\x10\0\x80\0\0\xaa\0\x38\x9b\x71");
        }
        w.extend_from_slice(b"data");
        w.extend_from_slice(&(data.len() as u32).to_le_bytes());
        w.extend_from_slice(data);
        w
    }

    #[test]
    fn an_odd_chunk_may_lack_its_pad_byte() {
        let plain = wav(1, 16, false, &[0, 0x40]);
        for pad in [&[][..], &[0]] {
            let mut w = plain[..36].to_vec();
            w.extend_from_slice(b"LIST\x05\0\0\0hello");
            w.extend_from_slice(pad);
            w.extend_from_slice(&plain[36..]);
            assert_eq!(*super::decode(&w, 1).unwrap().samples, vec![0.5, 0.5], "{pad:?}");
        }
    }

    #[test]
    fn decodes_the_other_formats() {
        let floats: Vec<u8> = [0.5f32, -1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let doubles: Vec<u8> = [0.5f64, -1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        for extensible in [false, true] {
            for (tag, bits, data) in [
                (1, 8, &[192, 0][..]),
                (1, 16, &[0, 0x40, 0, 0x80]),
                (1, 24, &[0, 0, 0x40, 0, 0, 0x80]),
                (1, 32, &[0, 0, 0, 0x40, 0, 0, 0, 0x80]),
                (3, 32, &floats),
                (3, 64, &doubles),
            ] {
                let s = super::decode(&wav(tag, bits, extensible, data), 1).unwrap();
                assert_eq!(*s.samples, vec![0.5, 0.5, -1.0, -1.0], "{tag} {bits} {extensible}");
            }
        }
        assert!(super::decode(&wav(2, 4, false, &[0; 8]), 1).is_err());
        assert!(super::decode(&wav(1, 16, true, &[0; 4])[..30], 1).is_err());
    }

    #[test]
    fn decodes_16_bit_mono() {
        let mut w = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&[1, 0, 1, 0]);
        w.extend_from_slice(&22050u32.to_le_bytes());
        w.extend_from_slice(&44100u32.to_le_bytes());
        w.extend_from_slice(&[2, 0, 16, 0]);
        w.extend_from_slice(b"data");
        w.extend_from_slice(&4u32.to_le_bytes());
        w.extend_from_slice(&16384i16.to_le_bytes());
        w.extend_from_slice(&(-32768i16).to_le_bytes());
        let s = super::decode(&w, 1).unwrap();
        assert_eq!(s.rate, 22050);
        assert_eq!(*s.samples, vec![0.5, 0.5, -1.0, -1.0]);
    }
}
