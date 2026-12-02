//! Remote media: one task per subscribed audio track (into the mixer, with its own gain) and per
//! video track (into a latest-frame slot, with adaptive-stream hints and pause while hidden).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use libwebrtc::audio_stream::native::NativeAudioStream;
use libwebrtc::video_stream::native::NativeVideoStream;
use livekit::prelude::{
    RemoteAudioTrack, RemoteTrackPublication, RemoteVideoTrack, TrackDimension,
};
use pa_audio::{Mixer, SAMPLE_RATE, SourceConfig, SourceGroup, SourceId};
use tokio::task::JoinHandle;

use super::convert;
use crate::VideoSlot;

/// A running remote audio track.
pub(crate) struct RemoteAudio {
    /// The playback gain, `f32` bits; the task applies it to its mixer source.
    pub gain: Arc<AtomicU32>,
    pub identity: String,
    task: JoinHandle<()>,
}

impl RemoteAudio {
    pub(crate) fn set_gain(&self, g: f32) {
        self.gain.store(g.to_bits(), Ordering::Relaxed);
    }
}

impl Drop for RemoteAudio {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Starts playing a subscribed audio track through the mixer's `Conference` group.
pub(crate) fn spawn_audio(
    track: RemoteAudioTrack,
    mixer: Mixer,
    id: String,
    identity: String,
    gain: f32,
) -> RemoteAudio {
    let gain = Arc::new(AtomicU32::new(gain.to_bits()));
    let g = gain.clone();
    let task = tokio::spawn(async move {
        let mut handle = mixer.add_source_in(
            SourceGroup::Conference,
            SourceId(id),
            SourceConfig {
                capacity: SAMPLE_RATE as usize / 2,
                prebuffer: 0,
                ceiling: 0,
            },
        );
        let mut stream = NativeAudioStream::new(track.rtc_track(), SAMPLE_RATE as i32, 1);
        let mut last = f32::NAN;
        let mut pcm = Vec::<f32>::with_capacity(960);
        while let Some(frame) = stream.next().await {
            let gain = f32::from_bits(g.load(Ordering::Relaxed));
            if gain.to_bits() != last.to_bits() {
                handle.set_gain(gain);
                last = gain;
            }
            pcm.clear();
            pcm.extend(frame.data.iter().map(|&s| f32::from(s) / 32768.0));
            handle.push(&pcm);
        }
    });
    RemoteAudio {
        gain,
        identity,
        task,
    }
}

/// Starts draining a subscribed video track into `slot`. While the slot is hidden frames are
/// dropped unconverted and the SFU is told to stop sending (`set_enabled(false)`); while it is
/// shown the layer follows the size the UI draws it at.
pub(crate) fn spawn_video(
    track: RemoteVideoTrack,
    publication: RemoteTrackPublication,
    slot: VideoSlot,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut stream = NativeVideoStream::new(track.rtc_track());
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        let mut dims: Option<(u32, u32)> = None;
        let mut paused = false;
        loop {
            tokio::select! {
                frame = stream.next() => {
                    let Some(frame) = frame else { break };
                    // Hidden, or the last picture still untaken: no conversion (see `wants_frame`).
                    if !slot.wants_frame() {
                        continue;
                    }
                    let i420 = frame.buffer.to_i420();
                    let (w, h) = (i420_dims(&i420).0, i420_dims(&i420).1);
                    slot.publish(w, h, convert::to_rgba(&i420));
                }
                _ = tick.tick() => {
                    let hidden = slot.is_hidden();
                    if hidden != paused {
                        paused = hidden;
                        publication.set_enabled(!hidden);
                    }
                    if !hidden
                        && let Some(want) = slot.wanted()
                            && dims != Some(want) {
                                dims = Some(want);
                                publication.update_video_dimensions(TrackDimension(want.0, want.1));
                            }
                }
            }
        }
    })
}

fn i420_dims(b: &libwebrtc::video_frame::I420Buffer) -> (u32, u32) {
    use libwebrtc::video_frame::VideoBuffer;
    (b.width(), b.height())
}
