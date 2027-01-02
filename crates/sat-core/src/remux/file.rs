//! Writes a complete MP4 file, which every player can open and seek in.

use super::boxes::*;
use super::{
    audio_trak, push_mvhd, video_trak, Remuxer, Sample, TrackKind, MOVIE_TIMESCALE, VIDEO_TIMESCALE,
};
use crate::error::{Error, Result};
use std::io::{Seek, SeekFrom, Write};

/// Sample tables of a track. Equal neighbours are counted together.
#[derive(Debug, Default)]
pub(super) struct Track {
    sizes: Vec<u32>,
    durations: Vec<(u32, u32)>,
    offsets: Vec<(u32, i32)>,
    keyframes: Vec<u32>,
    /// File position and number of samples.
    chunks: Vec<(u64, u32)>,
    /// Start of the first sample and end of the last one.
    pub(super) start: u64,
    end: u64,
}

fn count<T: PartialEq>(runs: &mut Vec<(u32, T)>, value: T) {
    match runs.last_mut() {
        Some((number, last)) if *last == value => *number += 1,
        _ => runs.push((1, value)),
    }
}

impl Track {
    fn add(&mut self, sample: &Sample) {
        self.sizes.push(sample.data.len() as u32);
        count(&mut self.durations, sample.duration);
        count(&mut self.offsets, sample.cts_offset);
        if sample.keyframe {
            self.keyframes.push(self.sizes.len() as u32);
        }
        self.end += u64::from(sample.duration);
    }

    /// Shows the last sample longer to fill a gap.
    fn extend_last(&mut self, gap: u32) {
        let Some((number, duration)) = self.durations.pop() else {
            return;
        };
        if number > 1 {
            self.durations.push((number - 1, duration));
        }
        self.durations.push((1, duration + gap));
        self.end += u64::from(gap);
    }

    pub(super) fn duration(&self) -> u64 {
        self.end - self.start
    }

    pub(super) fn push_tables(&self, stbl: &mut Vec<u8>, all_are_keyframes: bool) {
        let mut stts = Vec::new();
        push_u32(&mut stts, self.durations.len() as u32);
        for (number, duration) in &self.durations {
            push_u32(&mut stts, *number);
            push_u32(&mut stts, *duration);
        }
        push_full_box(stbl, b"stts", 0, 0, &stts);

        if self.offsets.iter().any(|(_, offset)| *offset != 0) {
            let mut ctts = Vec::new();
            push_u32(&mut ctts, self.offsets.len() as u32);
            for (number, offset) in &self.offsets {
                push_u32(&mut ctts, *number);
                push_u32(&mut ctts, *offset as u32);
            }
            let signed = self.offsets.iter().any(|(_, offset)| *offset < 0);
            push_full_box(stbl, b"ctts", signed.into(), 0, &ctts);
        }
        if !all_are_keyframes {
            let mut stss = Vec::new();
            push_u32(&mut stss, self.keyframes.len() as u32);
            for number in &self.keyframes {
                push_u32(&mut stss, *number);
            }
            push_full_box(stbl, b"stss", 0, 0, &stss);
        }

        let mut runs: Vec<(u32, u32)> = Vec::new();
        for (index, (_, samples)) in self.chunks.iter().enumerate() {
            if runs.last().map(|(_, last)| last) != Some(samples) {
                runs.push((index as u32 + 1, *samples));
            }
        }
        let mut stsc = Vec::new();
        push_u32(&mut stsc, runs.len() as u32);
        for (first_chunk, samples) in runs {
            push_u32(&mut stsc, first_chunk);
            push_u32(&mut stsc, samples);
            push_u32(&mut stsc, 1);
        }
        push_full_box(stbl, b"stsc", 0, 0, &stsc);

        let mut stsz = Vec::new();
        push_u32(&mut stsz, 0);
        push_u32(&mut stsz, self.sizes.len() as u32);
        for size in &self.sizes {
            push_u32(&mut stsz, *size);
        }
        push_full_box(stbl, b"stsz", 0, 0, &stsz);

        let mut co64 = Vec::new();
        push_u32(&mut co64, self.chunks.len() as u32);
        for (position, _) in &self.chunks {
            push_u64(&mut co64, *position);
        }
        push_full_box(stbl, b"co64", 0, 0, &co64);
    }
}

/// Converts a transport stream to an MP4 file.
pub struct Mp4File<W> {
    remuxer: Remuxer,
    output: W,
    position: u64,
    data_start: u64,
    video: Track,
    audio: Track,
}

impl<W: Write + Seek> Mp4File<W> {
    pub fn new(remuxer: Remuxer, mut output: W) -> Result<Self> {
        let mut head = make_box(b"ftyp", b"isom\0\0\x02\0isomiso2avc1mp41");
        let data_start = head.len() as u64;
        // The size of the media data follows at the end.
        push_u32(&mut head, 1);
        head.extend_from_slice(b"mdat");
        push_u64(&mut head, 0);
        output.write_all(&head)?;
        Ok(Mp4File {
            remuxer,
            output,
            position: head.len() as u64,
            data_start,
            video: Track::default(),
            audio: Track::default(),
        })
    }

    pub fn push_ts(&mut self, data: &[u8]) -> Result<()> {
        for (track, samples) in self.remuxer.push_ts_for_file(data) {
            self.write(track, samples)?;
        }
        Ok(())
    }

    fn write(&mut self, kind: TrackKind, samples: Vec<Sample>) -> Result<()> {
        let track = match kind {
            TrackKind::Video => &mut self.video,
            TrackKind::Audio => &mut self.audio,
        };
        let tolerance = match kind {
            TrackKind::Video => 0,
            // Times of audio frames are rounded. Correct only real gaps.
            TrackKind::Audio => u64::from(self.remuxer.audio_rate) / 50,
        };
        let chunk = self.position;
        let mut written = 0;
        for sample in &samples {
            if track.sizes.is_empty() {
                track.start = sample.dts;
                track.end = sample.dts;
            } else if sample.dts + tolerance < track.end {
                continue;
            } else if sample.dts > track.end + tolerance {
                track.extend_last((sample.dts - track.end) as u32);
            }
            self.output.write_all(&sample.data)?;
            self.position += sample.data.len() as u64;
            track.add(sample);
            written += 1;
        }
        if written > 0 {
            track.chunks.push((chunk, written));
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<W> {
        for (track, samples) in self.remuxer.finish_for_file() {
            self.write(track, samples)?;
        }
        let description = self.remuxer.description();
        let mut tracks = Vec::new();
        let mut duration = 0;
        let mut add = |track: &Track, timescale: u32, trak: Vec<u8>| {
            tracks.push(trak);
            let end = track.end * u64::from(MOVIE_TIMESCALE) / u64::from(timescale);
            duration = end.max(duration);
        };
        if let (Some(video), Some(avcc)) = (&description.video, self.remuxer.avcc()) {
            if !self.video.sizes.is_empty() {
                let trak = video_trak(1, video, &avcc, Some(&self.video));
                add(&self.video, VIDEO_TIMESCALE, trak);
            }
        }
        if let (Some(audio), Some(asc)) = (&description.audio, self.remuxer.asc) {
            if !self.audio.sizes.is_empty() {
                let trak = audio_trak(2, audio, asc, Some(&self.audio));
                add(&self.audio, audio.sample_rate, trak);
            }
        }
        if tracks.is_empty() {
            return Err(Error::Unsupported(
                "Die Aufnahme enthält kein Bild und keinen Ton.".into(),
            ));
        }
        let mut moov = Vec::new();
        push_mvhd(&mut moov, duration, 3);
        for trak in tracks {
            push_box(&mut moov, b"trak", &trak);
        }
        self.output.write_all(&make_box(b"moov", &moov))?;
        self.output.seek(SeekFrom::Start(self.data_start + 8))?;
        let size = self.position - self.data_start;
        self.output.write_all(&size.to_be_bytes())?;
        self.output.flush()?;
        Ok(self.output)
    }
}
