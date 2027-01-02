use crate::error::{Error, Result};
use fdk_aac::enc::{AudioObjectType, BitRate, ChannelMode, Encoder, EncoderParams, Transport};
use symphonia_bundle_mp3::MpaDecoder;
use symphonia_core::audio::SampleBuffer;
use symphonia_core::codecs::{CodecParameters, Decoder, DecoderOptions, CODEC_TYPE_MP2};
use symphonia_core::formats::Packet;

pub(super) struct Mp2Audio {
    decoder: MpaDecoder,
    encoder: Option<Encoder>,
    pending: Vec<u8>,
    next_pts: Option<u64>,
    rate: u32,
}

/// 100 ms at 90 kHz.
const MAX_DRIFT: u64 = 9_000;

impl Mp2Audio {
    pub fn new() -> Result<Self> {
        let decoder = MpaDecoder::try_new(
            CodecParameters::new().for_codec(CODEC_TYPE_MP2),
            &DecoderOptions::default(),
        )
        .map_err(|error| Error::Protocol(error.to_string()))?;
        Ok(Self {
            decoder,
            encoder: None,
            pending: Vec::new(),
            next_pts: None,
            rate: 0,
        })
    }

    pub fn discard_input(&mut self) {
        self.pending.clear();
    }

    pub fn convert(&mut self, pts: u64, payload: &[u8]) -> Option<(u64, Vec<u8>)> {
        self.pending.extend_from_slice(payload);
        let mut output = Vec::new();
        let mut offset = 0;
        while let Some(header) = self.pending.get(offset..offset + 4) {
            let Some(size) = frame_size(header) else {
                offset += 1;
                continue;
            };
            let Some(frame) = self.pending.get(offset..offset + size) else {
                break;
            };
            offset += size;
            let packet = Packet::new_from_slice(0, 0, 1152, frame);
            let Ok(audio) = self.decoder.decode(&packet) else {
                continue;
            };
            let spec = *audio.spec();
            let channels = spec.channels.count();
            if !matches!(channels, 1 | 2) {
                continue;
            }
            if self.encoder.is_none() {
                self.rate = spec.rate;
                self.encoder = Some(
                    Encoder::new(EncoderParams {
                        bit_rate: BitRate::Cbr(if channels == 1 { 96000 } else { 192000 }),
                        sample_rate: self.rate,
                        transport: Transport::Adts,
                        channels: if channels == 1 {
                            ChannelMode::Mono
                        } else {
                            ChannelMode::Stereo
                        },
                        audio_object_type: AudioObjectType::Mpeg4LowComplexity,
                    })
                    .ok()?,
                );
            }
            let mut pcm = SampleBuffer::<i16>::new(audio.capacity() as u64, spec);
            pcm.copy_interleaved_ref(audio);
            let mut input = pcm.samples();
            let mut encoded = [0; 8192];
            while !input.is_empty() {
                let info = self.encoder.as_ref()?.encode(input, &mut encoded).ok()?;
                if info.input_consumed == 0 {
                    break;
                }
                output.extend_from_slice(&encoded[..info.output_size]);
                input = &input[info.input_consumed..];
            }
        }
        self.pending.drain(..offset);
        if output.is_empty() {
            return None;
        }
        // After lost packets, follow the broadcast again so that sound and picture match.
        let start = match self.next_pts {
            Some(next) if next.abs_diff(pts) < MAX_DRIFT => next,
            _ => pts,
        };
        let frames = super::aac::parse_adts(&output);
        self.next_pts = Some(start + frames.len() as u64 * 1024 * 90_000 / u64::from(self.rate));
        Some((start, output))
    }
}

fn frame_size(header: &[u8]) -> Option<usize> {
    if header[0] != 0xff || header[1] & 0xfe != 0xfc {
        return None;
    }
    let bitrate = [
        0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 0,
    ][(header[2] >> 4) as usize];
    let rate = *[44100, 48000, 32000].get(((header[2] >> 2) & 3) as usize)?;
    if bitrate == 0 {
        return None;
    }
    Some(144000 * bitrate / rate + usize::from((header[2] >> 1) & 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_split_mp2_frames_to_aac_lc() {
        let mut audio = Mp2Audio::new().unwrap();
        let mut frame = vec![0; 576];
        frame[..4].copy_from_slice(&[0xff, 0xfd, 0xa4, 0]);
        assert!(audio.convert(90000, &frame[..100]).is_none());
        let mut tail = frame[100..].to_vec();
        tail.extend_from_slice(&frame.repeat(5));
        let (_, encoded) = audio.convert(90000, &tail).unwrap();
        let frames = super::super::aac::parse_adts(&encoded);
        assert!(!frames.is_empty());
        assert_eq!(frames[0].codec_string(), "mp4a.40.2");
        assert_eq!(frames[0].sample_rate, 48000);
    }
}
