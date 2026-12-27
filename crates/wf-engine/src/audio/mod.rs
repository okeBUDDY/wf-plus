//! The game's sound system (SoundSystem / Channel / CSndBuf), on a software
//! mixer. Game code plays decoded sounds on numbered channels with volume
//! groups; the platform layer only pulls mixed stereo samples
//! ([`Mixer::mix`]) from its audio callback.

pub mod ogg;
pub mod seq;
pub mod wav;

use std::sync::{Arc, Mutex};

/// The mixer's output rate.
pub const OUTPUT_RATE: u32 = 44100;
pub const GROUPS: usize = 4;

/// A decoded sound (CSndBuf): interleaved stereo f32 at `rate`, and its
/// volume group (0 effects, 1 music).
pub struct SoundBuffer {
    pub samples: Arc<Vec<f32>>,
    pub rate: u32,
    pub group: usize,
}

impl SoundBuffer {
    pub fn seconds(&self) -> f32 {
        (self.samples.len() / 2) as f32 / self.rate as f32
    }
}

/// The music: a sound, or a .seq of pieces (g_bgm, a CSndStrm).
#[derive(Clone)]
pub enum Music {
    Sound(Arc<SoundBuffer>),
    Seq(Arc<seq::SeqData>),
}

impl Music {
    /// Seeds a .seq's random picks.
    pub fn seed(&self, seed: u32) {
        if let Music::Seq(d) = self {
            d.seed(seed);
        }
    }

    /// g_bgm.Load: bgm.seq, else bgm.ogg, else bgm.wav, in `dir`. Files
    /// are read through the platform (on Android a relative `dir` is in
    /// the APK's assets).
    pub fn load(dir: &std::path::Path) -> Option<Music> {
        let read = crate::platform::read_file;
        let seq = dir.join("bgm.seq");
        if read(&seq).is_ok() {
            match seq::SeqData::load(&seq) {
                Ok(d) => return Some(Music::Seq(d)),
                Err(e) => crate::log::warn(&format!("{}: {e}", seq.display())),
            }
        }
        let ogg = dir.join("bgm.ogg");
        if let Ok(b) = read(&ogg) {
            match ogg::decode(&b, 1) {
                Ok(s) => return Some(Music::Sound(Arc::new(s))),
                Err(e) => crate::log::warn(&format!("{}: {e}", ogg.display())),
            }
        }
        let wav = dir.join("bgm.wav");
        if let Ok(b) = read(&wav) {
            match wav::decode(&b, 1) {
                Ok(s) => return Some(Music::Sound(Arc::new(s))),
                Err(e) => crate::log::warn(&format!("{}: {e}", wav.display())),
            }
        }
        None
    }
}

/// DirectSound volume curve the game was tuned for: level 1 is 0 dB and
/// level 0+ is -50 dB (Channel::SetVolume 0x408f10).
fn gain(level: f32) -> f32 {
    if level <= 0.0 {
        0.0
    } else {
        let hundredths_db = -5000.0 + level.min(1.0) * 5000.0;
        10f32.powf(hundredths_db / 2000.0)
    }
}

/// Pan from -1 to 1 attenuates the other side by up to 50 dB
/// (Channel::SetPan 0x40f4c0).
fn pan_gains(pan: f32) -> (f32, f32) {
    let att = 10f32.powf(-(pan.abs().min(1.0) * 5000.0) / 2000.0);
    if pan < 0.0 { (1.0, att) } else { (att, 1.0) }
}

#[derive(Default, Clone)]
struct Voice {
    samples: Option<Arc<Vec<f32>>>,
    rate: u32,
    group: usize,
    /// Position in source frames (fractional, for resampling).
    pos: f64,
    looping: bool,
    volume: f32,
    pan: f32,
    fade: Option<Fade>,
    /// A .seq: where the next piece comes from.
    seq: Option<Box<seq::SeqPlayer>>,
    /// What follows `samples`: the same again or a .seq's next piece, found
    /// at the last frame, which runs into its first.
    next: Option<Arc<Vec<f32>>>,
}

impl Voice {
    /// What plays after `samples`, if anything.
    fn following(&mut self, samples: &Arc<Vec<f32>>) -> Option<Arc<Vec<f32>>> {
        let next = match &mut self.seq {
            // CSndFileSEQ::Read: on to the next piece; at the end, a
            // looping channel starts the music again (Seek(0)).
            Some(player) => {
                let mut next = player.next_piece();
                if next.is_none() && self.looping {
                    player.rewind();
                    next = player.next_piece();
                }
                next
            }
            None => self.looping.then(|| samples.clone()),
        };
        let next = next.filter(|n| n.len() >= 2);
        if next.is_none() {
            // The end: nothing is asked for again.
            (self.seq, self.looping) = (None, false);
        }
        next
    }
}

#[derive(Clone, Copy)]
struct Fade {
    from: f32,
    delta: f32,
    time: f32,
    elapsed: f32,
    stop: bool,
}

struct MixerState {
    voices: Vec<Voice>,
    group_volume: [f32; GROUPS],
    muted: u32,
    paused: bool,
}

/// The mixer shared by the game and the audio callback.
#[derive(Clone)]
pub struct Mixer(Arc<Mutex<MixerState>>);

impl Mixer {
    /// Mixes interleaved stereo samples at [`OUTPUT_RATE`] into `out`
    /// (overwriting it).
    #[allow(clippy::mut_range_bound)]
    pub fn mix(&self, out: &mut [f32]) {
        out.fill(0.0);
        let mut s = self.0.lock().unwrap();
        if s.paused {
            return;
        }
        let dt = 1.0 / OUTPUT_RATE as f32;
        let frames = out.len() / 2;
        let MixerState { voices, group_volume, muted, .. } = &mut *s;
        for v in voices.iter_mut() {
            if *muted & (1 << v.group) != 0 {
                continue;
            }
            let step = v.rate as f64 / OUTPUT_RATE as f64;
            let (pl, pr) = pan_gains(v.pan);
            let mut start = 0;
            'piece: while let Some(samples) = v.samples.clone() {
                let src_frames = samples.len() / 2;
                for f in start..frames {
                    let i = v.pos as usize;
                    if i + 1 >= src_frames && v.next.is_none() {
                        v.next = v.following(&samples);
                    }
                    if i >= src_frames {
                        // The next piece starts at this frame: the outer
                        // loop builds a new range from it.
                        v.pos -= src_frames as f64;
                        v.samples = v.next.take();
                        start = f;
                        continue 'piece;
                    }
                    if let Some(fade) = &mut v.fade {
                        fade.elapsed += dt;
                        if fade.elapsed >= fade.time {
                            v.volume = fade.from + fade.delta;
                            let stop = fade.stop;
                            v.fade = None;
                            if stop {
                                v.samples = None;
                                break 'piece;
                            }
                        } else {
                            v.volume = fade.from + fade.delta * fade.elapsed / fade.time;
                        }
                    }
                    let frac = (v.pos - i as f64) as f32;
                    let [l0, r0] = [samples[2 * i], samples[2 * i + 1]];
                    let [l1, r1] = match &v.next {
                        _ if i + 1 < src_frames => [samples[2 * i + 2], samples[2 * i + 3]],
                        Some(n) => [n[0], n[1]],
                        None => [l0, r0],
                    };
                    let l = l0 + (l1 - l0) * frac;
                    let r = r0 + (r1 - r0) * frac;
                    let g = gain(v.volume * group_volume[v.group]);
                    out[2 * f] += l * g * pl;
                    out[2 * f + 1] += r * g * pr;
                    v.pos += step;
                }
                break;
            }
        }
        for s in out.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
    }
}

/// The game-facing sound system.
pub struct SoundSystem {
    mixer: Mixer,
    seq_flags: seq::SeqFlags,
}

impl SoundSystem {
    pub fn new(channels: usize) -> Self {
        SoundSystem {
            mixer: Mixer(Arc::new(Mutex::new(MixerState {
                voices: vec![Voice::default(); channels],
                group_volume: [1.0; GROUPS],
                muted: 0,
                paused: false,
            }))),
            seq_flags: Arc::new(Default::default()),
        }
    }

    /// The handle the platform audio callback mixes from.
    pub fn mixer(&self) -> Mixer {
        self.mixer.clone()
    }

    fn with<R>(&self, f: impl FnOnce(&mut MixerState) -> R) -> R {
        f(&mut self.mixer.0.lock().unwrap())
    }

    /// Plays `sound` on `channel` (Channel::Assign), replacing what it played.
    pub fn play(&self, channel: usize, sound: &SoundBuffer, looping: bool, volume: f32) {
        self.with(|s| {
            if let Some(v) = s.voices.get_mut(channel) {
                *v = Voice {
                    samples: Some(sound.samples.clone()),
                    rate: sound.rate,
                    group: sound.group.min(GROUPS - 1),
                    pos: 0.0,
                    looping,
                    volume,
                    pan: 0.0,
                    fade: None,
                    seq: None,
                    next: None,
                };
            }
        });
    }

    /// Plays the music on `channel` (Channel::Assign of g_bgm), from its
    /// start.
    pub fn play_music(&self, channel: usize, music: &Music, looping: bool, volume: f32) {
        match music {
            Music::Sound(s) => self.play(channel, s, looping, volume),
            Music::Seq(d) => {
                let mut player = seq::SeqPlayer::new(d.clone(), self.seq_flags.clone());
                let Some(first) = player.next_piece() else {
                    // Nothing to play: what the channel played still ends.
                    return self.stop_channel(channel);
                };
                self.with(|s| {
                    if let Some(v) = s.voices.get_mut(channel) {
                        *v = Voice {
                            samples: Some(first),
                            rate: d.rate,
                            group: 1,
                            pos: 0.0,
                            looping,
                            volume,
                            pan: 0.0,
                            fade: None,
                            seq: Some(Box::new(player)),
                            next: None,
                        };
                    }
                });
            }
        }
    }

    /// Sets one of g_seq_flags. Only what the game sets is written: the
    /// music may keep values of its own in the others.
    pub fn set_seq_flag(&self, flag: usize, value: u8) {
        self.seq_flags[flag].store(value, std::sync::atomic::Ordering::Relaxed);
    }

    /// ClearSeqFlags.
    pub fn clear_seq_flags(&self) {
        for i in 0..self.seq_flags.len() {
            self.set_seq_flag(i, 0);
        }
    }

    pub fn is_playing(&self, channel: usize) -> bool {
        self.with(|s| s.voices.get(channel).is_some_and(|v| v.samples.is_some()))
    }

    pub fn stop_channel(&self, channel: usize) {
        self.with(|s| {
            if let Some(v) = s.voices.get_mut(channel) {
                v.samples = None;
            }
        });
    }

    /// Stops every channel of `group` (`None`: all) (SoundSystem::Stop).
    pub fn stop_group(&self, group: Option<usize>) {
        self.with(|s| {
            for v in &mut s.voices {
                if group.is_none_or(|g| v.group == g) {
                    v.samples = None;
                }
            }
        });
    }

    pub fn set_volume(&self, channel: usize, volume: f32) {
        self.with(|s| {
            if let Some(v) = s.voices.get_mut(channel) {
                v.volume = volume;
            }
        });
    }

    pub fn set_pan(&self, channel: usize, pan: f32) {
        self.with(|s| {
            if let Some(v) = s.voices.get_mut(channel) {
                v.pan = pan;
            }
        });
    }

    /// Channel::Fade: from `from` to `to` (negative: the current volume) in
    /// `seconds`, then stops the channel when `stop`.
    pub fn fade(&self, channel: usize, from: f32, to: f32, seconds: f32, stop: bool) {
        self.with(|s| {
            if let Some(v) = s.voices.get_mut(channel) {
                let from = if from < 0.0 { v.volume } else { from };
                let to = if to < 0.0 { v.volume } else { to };
                v.volume = from;
                v.fade = Some(Fade { from, delta: to - from, time: seconds.max(1e-3), elapsed: 0.0, stop });
            }
        });
    }

    /// SoundSystem::SetGroupVolume (`None`: every group).
    pub fn set_group_volume(&self, volume: f32, group: Option<usize>) {
        self.with(|s| match group {
            Some(g) if g < GROUPS => s.group_volume[g] = volume,
            _ => s.group_volume = [volume; GROUPS],
        });
    }

    /// SoundSystem::MuteGroup (`None`: every group).
    pub fn mute_group(&self, mute: bool, group: Option<usize>) {
        self.with(|s| {
            let bits = group.map_or(u32::MAX, |g| 1 << g);
            if mute { s.muted |= bits } else { s.muted &= !bits }
        });
    }

    /// Pauses and resumes all output (the application's pause).
    pub fn set_paused(&self, paused: bool) {
        self.with(|s| s.paused = paused);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_and_ends() {
        let system = SoundSystem::new(4);
        let sound = SoundBuffer { samples: Arc::new(vec![0.5; 2 * 100]), rate: OUTPUT_RATE, group: 0 };
        system.play(1, &sound, false, 1.0);
        let mut out = vec![0.0; 2 * 64];
        system.mixer().mix(&mut out);
        assert!((out[0] - 0.5).abs() < 1e-4, "full volume is 0 dB");
        assert!(system.is_playing(1));
        system.mixer().mix(&mut out);
        assert!(!system.is_playing(1), "a one-shot sound stops at its end");
        system.set_group_volume(0.5, Some(0));
        system.play(1, &sound, true, 1.0);
        system.mixer().mix(&mut out);
        assert!((out[0] - 0.5 * 10f32.powf(-1.25)).abs() < 1e-4, "half level is -25 dB");
    }

    /// Music that repeats plays every frame, also over the join.
    #[test]
    fn loops_without_a_gap() {
        let ramp: Vec<f32> = (0..5).flat_map(|i| [i as f32 / 8.0; 2]).collect();
        let play = |rate: u32, looping: bool| {
            let system = SoundSystem::new(1);
            system.play(0, &SoundBuffer { samples: Arc::new(ramp.clone()), rate, group: 0 }, looping, 1.0);
            let mut out = [0.0; 2 * 12];
            // In two parts: a join may fall between them.
            let (a, b) = out.split_at_mut(2 * 5);
            system.mixer().mix(a);
            system.mixer().mix(b);
            out.chunks(2).map(|f| (f[0] * 16.0).round() as i32).collect::<Vec<_>>()
        };
        assert_eq!(play(OUTPUT_RATE, true), [0, 2, 4, 6, 8, 0, 2, 4, 6, 8, 0, 2]);
        assert_eq!(play(OUTPUT_RATE, false), [0, 2, 4, 6, 8, 0, 0, 0, 0, 0, 0, 0]);
        // At half the rate the last frame runs into the first.
        assert_eq!(play(OUTPUT_RATE / 2, true), [0, 1, 2, 3, 4, 5, 6, 7, 8, 4, 0, 1]);
    }
}
