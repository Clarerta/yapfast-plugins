//! The sounds of a DM call ringing: an incoming call's ring, and the
//! ringback heard while ringing someone else. Each repeats until dropped,
//! on the speakers chosen for calls, playing Discord's default or Winter
//! holiday call tones from the selected pack.

use std::{
    sync::{
        Arc, OnceLock, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result};

use crate::audio_io::{Output, RATE};
use crate::sounds::{self, SoundSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Someone is calling this account.
    Incoming,
    /// This account is ringing someone who hasn't answered yet.
    Outgoing,
}

impl Tone {
    pub const ALL: [Self; 2] = [Self::Incoming, Self::Outgoing];
}

/// Which pack's call tones ring: Discord's default ones until Settings picks
/// another.
static PACK: RwLock<SoundSet> = RwLock::new(SoundSet::Discord);

/// Rings with `pack`'s call tones from the next ring or preview on.
pub fn set_pack(pack: SoundSet) {
    if let Ok(mut selected) = PACK.write() {
        *selected = pack;
    }
}

/// Discord's call tone for `tone` in `set`: its incoming ring, `call_ringing`,
/// or its outgoing ringback, `call_calling`.
fn encoded(set: SoundSet, tone: Tone) -> &'static [u8] {
    match (set, tone) {
        (SoundSet::Discord, Tone::Incoming) => {
            &include_bytes!("../../../assets/sounds/discord/call_ringing.mp3")[..]
        }
        (SoundSet::Discord, Tone::Outgoing) => {
            &include_bytes!("../../../assets/sounds/discord/call_calling.mp3")[..]
        }
        (SoundSet::Winter, Tone::Incoming) => {
            &include_bytes!("../../../assets/sounds/winter/winter_call_ringing.mp3")[..]
        }
        (SoundSet::Winter, Tone::Outgoing) => {
            &include_bytes!("../../../assets/sounds/winter/winter_call_calling.mp3")[..]
        }
    }
}

/// Decoded tones: the two packs, each incoming then outgoing.
static DECODED: [[OnceLock<Arc<[i16]>>; 2]; 2] = [
    [const { OnceLock::new() }; 2],
    [const { OnceLock::new() }; 2],
];

/// `tone` in `set`, decoded once to 48 kHz stereo.
fn built_in(set: SoundSet, tone: Tone) -> Arc<[i16]> {
    let pack = match set {
        SoundSet::Discord => 0,
        SoundSet::Winter => 1,
    };
    DECODED[pack][tone as usize]
        .get_or_init(|| sounds::decode_embedded(encoded(set, tone), 30.0))
        .clone()
}

/// A theme's own ring and ringback, as 48 kHz interleaved stereo, in place
/// of the pack's tones; none plays the pack's.
static THEMED: std::sync::RwLock<[Option<Arc<[i16]>>; 2]> = std::sync::RwLock::new([None, None]);

/// Rings with a theme's sound for `tone` from the next ring on, or with the
/// pack's tone again for none.
pub fn set_themed(tone: Tone, samples: Option<Arc<[i16]>>) {
    if let Ok(mut themed) = THEMED.write() {
        themed[tone as usize] = samples;
    }
}

/// The user's own files for the ring and ringback, as 48 kHz interleaved
/// stereo, ahead of a theme's; none rings as without them.
static CUSTOM: std::sync::RwLock<[Option<Arc<[i16]>>; 2]> = std::sync::RwLock::new([None, None]);

/// Rings with the user's own files, incoming then outgoing, from the next
/// ring or preview on.
pub fn set_custom(tones: [Option<Arc<[i16]>>; 2]) {
    if let Ok(mut custom) = CUSTOM.write() {
        *custom = tones;
    }
}

/// One repetition of what rings for `tone`, and the silence after it: the
/// user's file, padded to the tone's three seconds, a theme's sound, or the
/// selected pack's call tone.
fn repetition(tone: Tone) -> (Arc<[i16]>, usize) {
    if let Some(samples) = CUSTOM
        .read()
        .ok()
        .and_then(|custom| custom[tone as usize].clone())
    {
        let pause = (3 * RATE as usize * 2).saturating_sub(samples.len());
        return (samples, pause);
    }
    if let Some(samples) = THEMED
        .read()
        .ok()
        .and_then(|themed| themed[tone as usize].clone())
    {
        return (samples, 0);
    }
    let pack = PACK.read().map_or(SoundSet::Discord, |pack| *pack);
    (built_in(pack, tone), 0)
}

/// Plays a tone over and over until dropped.
pub struct Ringer {
    stop: Arc<AtomicBool>,
}

impl Ringer {
    /// Starts ringing on `speaker`, a device id as in [`crate::voice::State`],
    /// or the default output.
    pub fn start(tone: Tone, speaker: Option<&str>) -> Result<Self> {
        Self::spawn(tone, speaker, true)
    }

    /// Plays one repetition, at most six seconds of it, which stops early if
    /// the preview is dropped.
    pub fn preview(tone: Tone, speaker: Option<&str>) -> Result<Self> {
        Self::spawn(tone, speaker, false)
    }

    fn spawn(tone: Tone, speaker: Option<&str>, repeat: bool) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let speaker = speaker.map(str::to_owned);
        std::thread::Builder::new()
            .name("yapfast-ring".into())
            .spawn(move || {
                // Little queued, so the ring stops soon after it's answered.
                let output = Output::<i16>::open_or_default(
                    speaker.as_deref(),
                    "Ringing",
                    RATE,
                    2,
                    Some(Duration::from_millis(100)),
                );
                match output {
                    Ok(output) => {
                        let (samples, pause) = repetition(tone);
                        let samples = if !repeat {
                            let limit = 6 * RATE as usize * 2;
                            if samples.len() > limit {
                                Arc::from(&samples[..limit])
                            } else {
                                samples
                            }
                        } else {
                            samples
                        };
                        if let Err(error) = play(&samples, pause, output, &stopped, repeat) {
                            tracing::warn!(error = format!("{error:#}"), "stopped ringing");
                        }
                    }
                    Err(error) => tracing::warn!(
                        error = format!("{error:#}"),
                        "could not open the speakers to ring"
                    ),
                }
            })
            .context("could not start ringing")?;
        Ok(Self { stop })
    }
}

impl Drop for Ringer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// 20 ms at a time.
const CHUNK: usize = RATE as usize / 50 * 2;

fn play(
    samples: &[i16],
    pause: usize,
    mut output: Output<i16>,
    stop: &AtomicBool,
    repeat: bool,
) -> Result<()> {
    const QUIET: [i16; CHUNK] = [0; CHUNK];
    let pause = if repeat { pause } else { 0 };
    loop {
        let silence = (0..pause)
            .step_by(CHUNK)
            .map(|at| &QUIET[..(pause - at).min(CHUNK)]);
        let chunks = samples.chunks(CHUNK).chain(silence);
        for chunk in chunks {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            output.write(chunk)?;
        }
        if !repeat {
            return output.drain().context("could not finish the ring preview");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_packs_ring_with_decoded_sounds_without_clipping() {
        for set in SoundSet::ALL {
            for tone in Tone::ALL {
                let samples = built_in(set, tone);
                assert!(!samples.is_empty(), "{set:?} {tone:?} decoded");
                let seconds = samples.len() as f32 / 2.0 / RATE as f32;
                assert!(
                    seconds > 1.0 && seconds < 30.0,
                    "{set:?} {tone:?} lasts {seconds} s"
                );
                let peak = samples
                    .iter()
                    .map(|sample| sample.unsigned_abs())
                    .max()
                    .unwrap();
                assert!(
                    peak > 1000 && peak <= 8192,
                    "{set:?} {tone:?} peaks at {peak}"
                );
            }
        }
    }

    #[test]
    fn winter_rings_with_its_own_tones() {
        for tone in Tone::ALL {
            assert_ne!(
                encoded(SoundSet::Winter, tone),
                encoded(SoundSet::Discord, tone),
                "{tone:?}"
            );
        }
    }
}
