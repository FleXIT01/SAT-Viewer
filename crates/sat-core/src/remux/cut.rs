//! Cuts MP4 files written by this program without changing the picture.

use super::file::{Track, TrackBuilder, Writer};
use super::{push_trak, Sample, TrackKind, TrakSpec};
use crate::error::{Error, Result};
use std::io::{Read, Seek, SeekFrom, Write};

struct Entry {
    position: u64,
    size: u32,
    dts: u64,
    offset: i32,
    duration: u32,
    keyframe: bool,
}

struct Source {
    kind: TrackKind,
    timescale: u32,
    width: u32,
    height: u32,
    /// Codec description, copied unchanged.
    format: Vec<u8>,
    entries: Vec<Entry>,
}

fn damaged() -> Error {
    Error::Unsupported("Diese MP4-Datei lässt sich nicht schneiden.".into())
}

fn number(data: &[u8], position: usize) -> Result<u32> {
    let bytes = data.get(position..position + 4).ok_or_else(damaged)?;
    Ok(u32::from_be_bytes(bytes.try_into().unwrap()))
}

/// Contents of the boxes in `data`.
fn children(mut data: &[u8]) -> Result<Vec<([u8; 4], &[u8])>> {
    let mut found = Vec::new();
    while data.len() >= 8 {
        let size = number(data, 0)? as usize;
        if size < 8 || size > data.len() {
            return Err(damaged());
        }
        found.push((data[4..8].try_into().unwrap(), &data[8..size]));
        data = &data[size..];
    }
    Ok(found)
}

fn child<'a>(data: &'a [u8], path: &[&[u8; 4]]) -> Result<&'a [u8]> {
    path.iter().try_fold(data, |data, kind| {
        children(data)?
            .into_iter()
            .find(|(name, _)| name == *kind)
            .map(|(_, content)| content)
            .ok_or_else(damaged)
    })
}

/// A table after version, flags and the number of its rows.
fn rows<const N: usize>(table: &[u8]) -> Result<Vec<[u32; N]>> {
    (0..number(table, 4)? as usize)
        .map(|row| {
            let mut values = [0; N];
            for (column, value) in values.iter_mut().enumerate() {
                *value = number(table, 8 + (row * N + column) * 4)?;
            }
            Ok(values)
        })
        .collect()
}

fn read_track(trak: &[u8]) -> Result<Source> {
    let header = child(trak, &[b"tkhd"])?;
    let media = child(trak, &[b"mdia"])?;
    let timescale = number(child(media, &[b"mdhd"])?, 12)?.max(1);
    let kind = match child(media, &[b"hdlr"])?.get(8..12) {
        Some(b"vide") => TrackKind::Video,
        Some(b"soun") => TrackKind::Audio,
        _ => return Err(damaged()),
    };
    let table = child(media, &[b"minf", b"stbl"])?;
    let optional = |kind| child(table, &[kind]).ok();

    // Milliseconds before the track starts.
    let start = match child(trak, &[b"edts", b"elst"]) {
        Ok(list) => u64::from(number(list, 8)?) * u64::from(timescale) / 1_000,
        Err(_) => 0,
    };
    let sizes = child(table, &[b"stsz"])?;
    let mut entries = Vec::with_capacity(number(sizes, 8)? as usize);
    for index in 0..number(sizes, 8)? as usize {
        entries.push(Entry {
            position: 0,
            size: number(sizes, 12 + index * 4)?,
            dts: 0,
            offset: 0,
            duration: 0,
            keyframe: false,
        });
    }
    let mut time = start;
    let mut next = entries.iter_mut();
    for [count, duration] in rows(child(table, &[b"stts"])?)? {
        for entry in next.by_ref().take(count as usize) {
            entry.dts = time;
            entry.duration = duration;
            time += u64::from(duration);
        }
    }
    if let Some(offsets) = optional(b"ctts") {
        let mut next = entries.iter_mut();
        for [count, offset] in rows(offsets)? {
            for entry in next.by_ref().take(count as usize) {
                entry.offset = offset as i32;
            }
        }
    }
    match optional(b"stss") {
        Some(keyframes) => {
            for [sample] in rows(keyframes)? {
                let entry = entries.get_mut((sample as usize).wrapping_sub(1));
                entry.ok_or_else(damaged)?.keyframe = true;
            }
        }
        None => entries.iter_mut().for_each(|entry| entry.keyframe = true),
    }
    let chunks = rows::<2>(child(table, &[b"co64"])?)?;
    let runs = rows::<3>(child(table, &[b"stsc"])?)?;
    let mut run = 0;
    let mut next = entries.iter_mut();
    for (index, [high, low]) in chunks.iter().enumerate() {
        while runs
            .get(run + 1)
            .is_some_and(|next| next[0] as usize <= index + 1)
        {
            run += 1;
        }
        let mut position = u64::from(*high) << 32 | u64::from(*low);
        for entry in next
            .by_ref()
            .take(runs.get(run).ok_or_else(damaged)?[1] as usize)
        {
            entry.position = position;
            position += u64::from(entry.size);
        }
    }
    Ok(Source {
        kind,
        timescale,
        width: number(header, 76)? >> 16,
        height: number(header, 80)? >> 16,
        format: child(table, &[b"stsd"])?
            .get(8..)
            .ok_or_else(damaged)?
            .to_vec(),
        entries,
    })
}

fn read_tracks<R: Read + Seek>(input: &mut R) -> Result<Vec<Source>> {
    let length = input.seek(SeekFrom::End(0))?;
    let mut position = 0;
    loop {
        if position + 16 > length {
            return Err(damaged());
        }
        let mut head = [0; 16];
        input.seek(SeekFrom::Start(position))?;
        input.read_exact(&mut head)?;
        let size = match number(&head, 0)? {
            1 => u64::from_be_bytes(head[8..].try_into().unwrap()),
            size => u64::from(size),
        };
        if size < 8 || size > length - position {
            return Err(damaged());
        }
        if &head[4..8] == b"moov" {
            let mut moov = vec![0; size as usize - 8];
            input.seek(SeekFrom::Start(position + 8))?;
            input.read_exact(&mut moov)?;
            return children(&moov)?
                .into_iter()
                .filter(|(kind, _)| kind == b"trak")
                .map(|(_, trak)| read_track(trak))
                .collect();
        }
        position += size;
    }
}

impl Source {
    fn seconds(&self, time: u64) -> f64 {
        time as f64 / f64::from(self.timescale)
    }

    /// The samples of a part and its real limits in seconds. Pictures can only
    /// start at a keyframe.
    fn part(&self, from: f64, until: f64) -> Option<(Vec<usize>, f64, f64)> {
        let time = |index: usize| self.seconds(self.entries[index].dts);
        let keyframes = || (0..self.entries.len()).filter(|index| self.entries[*index].keyframe);
        let first = keyframes()
            .take_while(|index| time(*index) <= from + 0.02)
            .last()
            .or_else(|| keyframes().next())?;
        let last = keyframes()
            .find(|index| *index > first && time(*index) >= until - 0.02)
            .unwrap_or(self.entries.len());
        if time(first) >= until {
            return None;
        }
        let shown = |entry: &Entry| entry.dts as i64 + i64::from(entry.offset);
        let begin = shown(&self.entries[first]);
        // Pictures shown before the keyframe need the removed ones.
        let samples = (first..last)
            .filter(|index| shown(&self.entries[*index]) >= begin)
            .collect();
        let end = self.entries.get(last).map_or_else(
            || {
                let entry = &self.entries[last - 1];
                self.seconds(entry.dts + u64::from(entry.duration))
            },
            |entry| self.seconds(entry.dts),
        );
        Some((samples, time(first), end))
    }

    fn samples_between(&self, from: f64, until: f64) -> Vec<usize> {
        let index = |second: f64| {
            self.entries
                .partition_point(|entry| self.seconds(entry.dts) < second)
        };
        (index(from)..index(until)).collect()
    }
}

/// Writes the given parts, in seconds, one after the other. `go_on` gets the
/// progress from 0 to 1. Returns `None` if it stopped.
pub fn cut_mp4<R: Read + Seek, W: Write + Seek>(
    input: &mut R,
    output: W,
    parts: &[(f64, f64)],
    go_on: &mut dyn FnMut(f64) -> bool,
) -> Result<Option<W>> {
    let tracks = read_tracks(input)?;
    let leading = tracks
        .iter()
        .find(|track| track.kind == TrackKind::Video)
        .or(tracks.first())
        .ok_or_else(damaged)?;
    let mut writer = Writer::new(output)?;
    let total: f64 = parts.iter().map(|(from, until)| until - from).sum();
    let mut written = 0.0;
    for (from, until) in parts {
        let Some((samples, begin, end)) = leading.part(*from, *until) else {
            continue;
        };
        // About a second of each track in turn keeps the file easy to read.
        let mut next = samples.into_iter().peekable();
        let mut position = begin;
        while position < end {
            let limit = (position + 1.0).min(end);
            for track in &tracks {
                let indexes: Vec<usize> = if std::ptr::eq(track, leading) {
                    let in_time = |index: &usize| {
                        limit >= end || track.seconds(track.entries[*index].dts) < limit
                    };
                    std::iter::from_fn(|| next.next_if(in_time)).collect()
                } else {
                    track.samples_between(position, limit)
                };
                let shift = |dts: u64| {
                    let scale = f64::from(track.timescale);
                    (dts as f64 + (written - begin) * scale).round().max(0.0) as u64
                };
                let mut copied = Vec::with_capacity(indexes.len());
                for index in indexes {
                    let entry = &track.entries[index];
                    let mut data = vec![0; entry.size as usize];
                    input.seek(SeekFrom::Start(entry.position))?;
                    input.read_exact(&mut data)?;
                    copied.push(Sample {
                        dts: shift(entry.dts),
                        cts_offset: entry.offset,
                        duration: entry.duration,
                        keyframe: entry.keyframe,
                        data,
                    });
                }
                writer.write(track.kind, &copied, track.timescale)?;
            }
            position = limit;
            if !go_on(((written + position - begin) / total.max(0.1)).min(1.0)) {
                return Ok(None);
            }
        }
        written += end - begin;
    }
    let descriptions: Vec<(TrackKind, u32, TrackBuilder<'_>)> = tracks
        .iter()
        .map(|track| {
            let build: TrackBuilder<'_> = Box::new(move |id, samples: &Track| {
                let is_video = track.kind == TrackKind::Video;
                let mut trak = Vec::new();
                push_trak(
                    &mut trak,
                    &TrakSpec {
                        track_id: id,
                        handler: if is_video { b"vide" } else { b"soun" },
                        handler_name: if is_video {
                            "VideoHandler"
                        } else {
                            "SoundHandler"
                        },
                        timescale: track.timescale,
                        width: track.width,
                        height: track.height,
                        volume: if is_video { 0 } else { 0x0100 },
                        sample_entry: &track.format,
                        is_video,
                        samples: Some(samples),
                    },
                );
                trak
            });
            (track.kind, track.timescale, build)
        })
        .collect();
    writer.finish(&descriptions).map(Some)
}

#[cfg(test)]
mod tests {
    use super::super::tests::sample_mp4;
    use super::*;
    use std::io::Cursor;

    #[test]
    fn removes_the_middle() {
        let source = sample_mp4();
        let original = read_tracks(&mut Cursor::new(&source)).unwrap();
        assert_eq!(original[0].entries.len(), 100);
        // The pictures have 40 ms each, with a gap from 2 to 4 seconds.
        let parts = [(0.4, 1.0), (4.2, 5.0)];
        let result = cut_mp4(
            &mut Cursor::new(&source),
            Cursor::new(Vec::new()),
            &parts,
            &mut |_| true,
        );
        let result = result.unwrap().unwrap().into_inner();
        let cut = read_tracks(&mut Cursor::new(&result)).unwrap();
        assert_eq!(cut[0].entries.len(), 15 + 20);
        assert_eq!(
            (cut[0].width, cut[0].format.len()),
            (1280, original[0].format.len())
        );
        let end = cut[0].entries.last().unwrap();
        assert_eq!(end.dts + u64::from(end.duration), 35 * 3_600);
        // Every sample still has its own content.
        let content = |data: &[u8], entry: &Entry| {
            let start = entry.position as usize;
            data[start..start + entry.size as usize].to_vec()
        };
        for (new, old) in (0..15)
            .map(|index| (index, index + 10))
            .chain([(15, 55), (34, 74)])
        {
            assert_eq!(
                content(&result, &cut[0].entries[new]),
                content(&source, &original[0].entries[old])
            );
        }
        assert!((30..=36).contains(&cut[1].entries.len()));
        assert!(cut_mp4(
            &mut Cursor::new(b"nichts"),
            Cursor::new(Vec::new()),
            &parts,
            &mut |_| true
        )
        .is_err());
    }
}
