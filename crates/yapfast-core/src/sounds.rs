//! Yapfast's short sounds for calls and messages: joining and leaving, mute and
//! deafen, a new message or mention, someone starting or stopping a stream,
//! and someone starting or stopping watching one. They play Discord's own
//! sounds, either its default pack or its Winter holiday pack: each is
//! embedded as an MP3 in `assets/sounds/`, decoded once as 48 kHz stereo and
//! played on the call's speakers. Discord gives no Winter sound for messages
//! or streams, so those keep the default ones there.

use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, OnceLock, RwLock,
        atomic::{AtomicUsize, Ordering},
    },
};

use serde::{Deserialize, Serialize};

use crate::audio_io::Output;
pub use crate::audio_io::RATE;

/// Which of Discord's sound packs plays: its default sounds or its Winter
/// holiday sounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundSet {
    /// Discord's default sounds for each action.
    #[default]
    // Layouts saved before the packs replace them still name one of the old
    // sets; they open on Discord's default sounds.
    #[serde(
        alias = "new_kalimba",
        alias = "felt",
        alias = "marimba",
        alias = "rhodes",
        alias = "glow",
        alias = "flute"
    )]
    Discord,
    /// Discord's Winter holiday sounds, with its default sounds for the
    /// actions it has no Winter sound for.
    Winter,
}

impl SoundSet {
    /// In the order Settings lists them, which `layout.json` doesn't depend on.
    pub const ALL: [Self; 2] = [Self::Discord, Self::Winter];

    fn index(self) -> usize {
        match self {
            Self::Discord => 0,
            Self::Winter => 1,
        }
    }
}

/// What a sound announces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sound {
    /// Someone, this account included, joined the call this account is in.
    Join,
    /// Someone left that call, or this account did.
    Leave,
    Mute,
    Unmute,
    Deafen,
    Undeafen,
    /// A message that notifies.
    Message,
    /// A message that mentions this account.
    Mention,
    /// Someone else started watching this account's stream, or the one it
    /// watches.
    ViewerJoin,
    /// Someone else stopped watching it.
    ViewerLeave,
    /// This account or another participant started streaming.
    StreamStart,
    /// This account or another participant stopped streaming while in the call.
    StreamStop,
    /// Push-to-talk started transmitting.
    PttActivate,
    /// Push-to-talk stopped transmitting.
    PttDeactivate,
}

/// One replacement supplied by the active theme. Several files take turns,
/// so repeated events do not always sound identical.
#[derive(Clone)]
pub struct ThemedSound {
    pub samples: Vec<Arc<[i16]>>,
    pub volume: f32,
}

static THEMED: LazyLock<RwLock<HashMap<Sound, ThemedSound>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
static NEXT_THEMED: AtomicUsize = AtomicUsize::new(0);

/// Replaces Yapfast's event sounds with the active theme's decoded files.
/// An empty map restores the selected built-in sound pack.
pub fn set_themed(sounds: HashMap<Sound, ThemedSound>) {
    if let Ok(mut themed) = THEMED.write() {
        *themed = sounds;
    }
}

fn themed(sound: Sound) -> Option<(Arc<[i16]>, f32)> {
    let themed = THEMED.read().ok()?;
    let choice = themed.get(&sound)?;
    if choice.samples.is_empty() {
        return None;
    }
    let index = NEXT_THEMED.fetch_add(1, Ordering::Relaxed) % choice.samples.len();
    Some((choice.samples[index].clone(), choice.volume))
}

impl Sound {
    pub const ALL: [Self; 14] = [
        Self::Join,
        Self::Leave,
        Self::Mute,
        Self::Unmute,
        Self::Deafen,
        Self::Undeafen,
        Self::Message,
        Self::Mention,
        Self::ViewerJoin,
        Self::ViewerLeave,
        Self::StreamStart,
        Self::StreamStop,
        Self::PttActivate,
        Self::PttDeactivate,
    ];

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|sound| *sound == self)
            .expect("listed")
    }
}

/// The MP3 each action plays from `set`: Discord's own sound under the name
/// it has in Discord's client, so the action and the sound match.
fn encoded(set: SoundSet, sound: Sound) -> &'static [u8] {
    match set {
        SoundSet::Discord => match sound {
            // Someone joining or leaving the call.
            Sound::Join => &include_bytes!("../../../assets/sounds/discord/user_join.mp3")[..],
            Sound::Leave => &include_bytes!("../../../assets/sounds/discord/user_leave.mp3")[..],
            Sound::Mute | Sound::PttDeactivate => {
                &include_bytes!("../../../assets/sounds/discord/mute.mp3")[..]
            }
            Sound::Unmute | Sound::PttActivate => {
                &include_bytes!("../../../assets/sounds/discord/unmute.mp3")[..]
            }
            Sound::Deafen => &include_bytes!("../../../assets/sounds/discord/deafen.mp3")[..],
            Sound::Undeafen => &include_bytes!("../../../assets/sounds/discord/undeafen.mp3")[..],
            // Discord's notification sound and its mention ping.
            Sound::Message => &include_bytes!("../../../assets/sounds/discord/message1.mp3")[..],
            Sound::Mention => &include_bytes!("../../../assets/sounds/discord/mention1.mp3")[..],
            // Someone starting or stopping watching a stream, and someone
            // starting or stopping streaming.
            Sound::ViewerJoin => {
                &include_bytes!("../../../assets/sounds/discord/stream_user_joined.mp3")[..]
            }
            Sound::ViewerLeave => {
                &include_bytes!("../../../assets/sounds/discord/stream_user_left.mp3")[..]
            }
            Sound::StreamStart => {
                &include_bytes!("../../../assets/sounds/discord/stream_started.mp3")[..]
            }
            Sound::StreamStop => {
                &include_bytes!("../../../assets/sounds/discord/stream_ended.mp3")[..]
            }
        },
        SoundSet::Winter => match sound {
            Sound::Join => {
                &include_bytes!("../../../assets/sounds/winter/winter_user_join.mp3")[..]
            }
            Sound::Leave => {
                &include_bytes!("../../../assets/sounds/winter/winter_user_leave.mp3")[..]
            }
            Sound::Mute | Sound::PttDeactivate => {
                &include_bytes!("../../../assets/sounds/winter/winter_mute.mp3")[..]
            }
            Sound::Unmute | Sound::PttActivate => {
                &include_bytes!("../../../assets/sounds/winter/winter_unmute.mp3")[..]
            }
            Sound::Deafen => &include_bytes!("../../../assets/sounds/winter/winter_deafen.mp3")[..],
            Sound::Undeafen => {
                &include_bytes!("../../../assets/sounds/winter/winter_undeafen.mp3")[..]
            }
            // Discord's Winter pack replaces only its voice and call sounds.
            Sound::Message
            | Sound::Mention
            | Sound::ViewerJoin
            | Sound::ViewerLeave
            | Sound::StreamStart
            | Sound::StreamStop => encoded(SoundSet::Discord, sound),
        },
    }
}

/// Decoded samples of each built-in sound: the two packs, each in
/// `Sound::ALL`'s order.
static DECODED: [[OnceLock<Arc<[i16]>>; Sound::ALL.len()]; 2] = [
    [const { OnceLock::new() }; Sound::ALL.len()],
    [const { OnceLock::new() }; Sound::ALL.len()],
];

/// The loudest built-in sounds play before any volume: 12 dB under full
/// scale, so twice the volume, the slider's 200%, reaches it. A quieter
/// sound stays as quiet.
#[cfg(feature = "discord")]
const PEAK: f32 = 0.25;

/// Decodes an embedded sound file, at most `seconds` long, to 48 kHz
/// interleaved stereo, lowered to [`PEAK`] if it's louder, and keeps it for
/// reuse.
pub(crate) fn decode_embedded(bytes: &[u8], seconds: f32) -> Arc<[i16]> {
    #[cfg(feature = "discord")]
    {
        match crate::soundboard::decode_at_most(bytes, seconds) {
            Ok(mut samples) => {
                let peak = samples
                    .iter()
                    .map(|sample| sample.unsigned_abs())
                    .max()
                    .unwrap_or(0);
                let most = (PEAK * f32::from(i16::MAX)) as u16;
                if peak > most {
                    let gain = f32::from(most) / f32::from(peak);
                    for sample in &mut samples {
                        *sample = (f32::from(*sample) * gain) as i16;
                    }
                }
                samples.shrink_to_fit();
                samples.into()
            }
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "could not decode a built-in sound"
                );
                Arc::from([])
            }
        }
    }
    #[cfg(not(feature = "discord"))]
    {
        let _ = (bytes, seconds);
        Arc::from([])
    }
}

/// The decoded samples for `sound` in `set`.
fn pack_samples(set: SoundSet, sound: Sound) -> Arc<[i16]> {
    DECODED[set.index()][sound.index()]
        .get_or_init(|| decode_embedded(encoded(set, sound), 6.0))
        .clone()
}

/// A volume slider's percentage, up to 200%, as a gain. Loudness is heard on a
/// log scale, so the square spreads quiet settings along more of the slider.
/// At 200% the loudest sounds reach full scale.
pub fn gain(percent: u8) -> f32 {
    (f32::from(percent.min(200)) / 100.0).powi(2)
}

/// Plays `sound` once on `speaker`, a device id as in [`crate::voice::State`],
/// or the default output, at `volume` from [`gain`]. It's made and played on a
/// thread of its own, decoding the sound first if it hasn't been yet, and
/// overlaps any sound still playing.
pub fn play(set: SoundSet, sound: Sound, volume: f32, speaker: Option<&str>) {
    if volume <= 0.0 {
        return;
    }
    if let Some((samples, themed_volume)) = themed(sound) {
        play_decoded(samples, volume * themed_volume, speaker);
        return;
    }
    let speaker: Option<Arc<str>> = speaker.map(Into::into);
    let started = std::thread::Builder::new()
        .name("yapfast-sound".into())
        .spawn(move || {
            play_decoded(pack_samples(set, sound), volume, speaker.as_deref());
        });
    if let Err(error) = started {
        tracing::warn!(%error, "could not start a sound");
    }
}

/// How many decoded sounds play at once; more are dropped, so a pointer
/// sweeping across buttons can't pile up streams.
const MOST_AT_ONCE: usize = 4;

static PLAYING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Plays shared, decoded 48 kHz interleaved stereo at `volume` from [`gain`].
/// Dropped while [`MOST_AT_ONCE`] are still playing.
pub fn play_decoded(samples: Arc<[i16]>, volume: f32, speaker: Option<&str>) {
    use std::sync::atomic::Ordering;
    if volume <= 0.0 || samples.is_empty() {
        return;
    }
    if PLAYING.fetch_add(1, Ordering::AcqRel) >= MOST_AT_ONCE {
        PLAYING.fetch_sub(1, Ordering::AcqRel);
        return;
    }
    let speaker: Option<Arc<str>> = speaker.map(Into::into);
    let started = std::thread::Builder::new()
        .name("yapfast-sound".into())
        .spawn(move || {
            let scaled = samples
                .iter()
                .map(|sample| f32::from(*sample) / f32::from(i16::MAX) * volume);
            if let Err(error) = play_samples(scaled, speaker.as_deref()) {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "could not play a decoded sound"
                );
            }
            PLAYING.fetch_sub(1, Ordering::AcqRel);
        });
    if let Err(error) = started {
        PLAYING.fetch_sub(1, Ordering::AcqRel);
        tracing::warn!(%error, "could not start a sound");
    }
}

/// Plays interleaved stereo samples to the end.
fn play_samples(
    mut samples: impl ExactSizeIterator<Item = f32>,
    speaker: Option<&str>,
) -> anyhow::Result<()> {
    use anyhow::Context;
    // Speakers that are gone play on the default ones.
    let mut output = Output::<i16>::open_or_default(speaker, "Sound", RATE, 2, None)
        .context("could not open the speakers")?;
    let mut chunk = [0i16; RATE as usize / 50 * 2];
    while samples.len() > 0 {
        let filled = samples.len().min(chunk.len());
        let part = &mut chunk[..filled];
        for (sample, value) in part.iter_mut().zip(&mut samples) {
            *sample = (value.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
        }
        output.write(part).context("could not play")?;
    }
    output.drain().context("could not finish playing")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pack_sound_decodes_and_stays_within_yapfasts_peak() {
        for set in SoundSet::ALL {
            for sound in Sound::ALL {
                let samples = pack_samples(set, sound);
                assert!(!samples.is_empty(), "{set:?} {sound:?} decoded");
                let seconds = samples.len() as f32 / 2.0 / RATE as f32;
                assert!(
                    (0.1..=5.0).contains(&seconds),
                    "{set:?} {sound:?} lasts {seconds} s"
                );
                let peak = samples
                    .iter()
                    .map(|sample| sample.unsigned_abs())
                    .max()
                    .unwrap();
                let most = (0.25 * f32::from(i16::MAX)) as u16 + 1;
                assert!(
                    peak > 1000 && peak <= most,
                    "{set:?} {sound:?} peaks at {peak}"
                );
            }
        }
    }

    #[test]
    fn winter_swaps_discord_voice_sounds_and_keeps_the_others() {
        for sound in [
            Sound::Join,
            Sound::Leave,
            Sound::Mute,
            Sound::Unmute,
            Sound::Deafen,
            Sound::Undeafen,
        ] {
            assert_ne!(
                encoded(SoundSet::Winter, sound),
                encoded(SoundSet::Discord, sound),
                "{sound:?}"
            );
        }
        for sound in [
            Sound::Message,
            Sound::Mention,
            Sound::ViewerJoin,
            Sound::ViewerLeave,
            Sound::StreamStart,
            Sound::StreamStop,
        ] {
            assert_eq!(
                encoded(SoundSet::Winter, sound),
                encoded(SoundSet::Discord, sound),
                "{sound:?}"
            );
        }
    }

    #[test]
    fn older_sets_open_as_discord() {
        for old in ["new_kalimba", "felt", "marimba", "rhodes", "glow", "flute"] {
            let json = format!("\"{old}\"");
            assert_eq!(
                serde_json::from_str::<SoundSet>(&json).unwrap(),
                SoundSet::Discord
            );
        }
        assert_eq!(
            serde_json::from_str::<SoundSet>("\"winter\"").unwrap(),
            SoundSet::Winter
        );
    }

    #[test]
    fn volume_follows_the_square_of_the_slider() {
        assert_eq!(gain(0), 0.0);
        assert_eq!(gain(100), 1.0);
        assert!((gain(50) - 0.25).abs() < 1e-6);
        assert_eq!(gain(200), 4.0);
        assert_eq!(gain(255), 4.0);
    }
}
