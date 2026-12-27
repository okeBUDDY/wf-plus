//! Ogg Vorbis decoding into a [`SoundBuffer`](super::SoundBuffer).

use super::SoundBuffer;
use lewton::VorbisError;
use std::sync::Arc;

/// A file damaged or cut short gives what comes before that, as 1.08's
/// ov_read did (CSndFileOGG::Read 0x40e7d0); an error only when that is
/// nothing.
pub fn decode(bytes: &[u8], group: usize) -> Result<SoundBuffer, String> {
    let mut reader = lewton::inside_ogg::OggStreamReader::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let channels = reader.ident_hdr.audio_channels as usize;
    let rate = reader.ident_hdr.audio_sample_rate;
    let mut samples = Vec::new();
    loop {
        let packet = match reader.read_dec_packet_itl() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            // A bad packet is skipped, like libvorbis does.
            Err(VorbisError::BadAudio(_)) => continue,
            Err(e) if samples.is_empty() => return Err(e.to_string()),
            Err(e) => {
                crate::log::warn(&format!("ogg damaged, played up to there: {e}"));
                break;
            }
        };
        for frame in packet.chunks(channels.max(1)) {
            let l = frame[0] as f32 / 32768.0;
            let r = if channels > 1 { frame[1] as f32 / 32768.0 } else { l };
            samples.push(l);
            samples.push(r);
        }
    }
    Ok(SoundBuffer { samples: Arc::new(samples), rate, group })
}
