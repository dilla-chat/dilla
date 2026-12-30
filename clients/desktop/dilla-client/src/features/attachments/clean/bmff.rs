//! MP4, MOV, M4A, HEIC and AVIF: boxes. They point into the file by place, so nothing moves: a box that goes becomes a
//! `free` one of the same length, filled with zeros, and so does a field.
//!
//! A track that is no picture or sound goes whole: a camera writes the way it went into one of its own kind or, as a
//! drone does, into one of subtitles. And
//! whatever in the data no track or item that stays points at is zeroed: such a track's own samples, and what a camera
//! left between them. A film in fragments says where its samples are in another way, which is not read: its data stays
//! as it is, so it is cleaned in part only.

use std::ops::Range;

use zeroize::Zeroizing;

use super::{Done, be16, be32, be64, boxes, icc, take};

/// The most boxes and the most extents of items read of one file.
const MAX_BOXES: usize = 100_000;
const MAX_EXTENTS: usize = 100_000;

/// An EXIF item that says nothing: where its TIFF block begins, and an empty block.
const NO_EXIF: &[u8] = b"\0\0\0\0MM\0*\0\0\0\x08\0\0\0\0\0\0";

/// The same of XMP: a document of one empty element, filled up with spaces.
const NO_XMP: &[u8] = b"<x/>";

/// The tracks that stay: picture, depth and sound.
const SHOWN: [&[u8; 4]; 4] = [b"vide", b"pict", b"auxv", b"soun"];
/// The items that stay: the kinds of picture, and how one is put together from others.
const PICTURES: [&[u8; 4]; 13] = [
    b"hvc1", b"hev1", b"lhv1", b"vvc1", b"avc1", b"av01", b"jpeg", b"j2k1", b"unci", b"grid",
    b"iovl", b"iden", b"tmap",
];

/// The codings of a picture track whose frames are no files of their own.
const CODED: [&[u8; 4]; 54] = [
    b"avc1", b"avc2", b"avc3", b"avc4", b"hvc1", b"hev1", b"lhv1", b"dvh1", b"dvhe", b"dva1",
    b"dvav", b"dav1", b"av01", b"vp08", b"vp09", b"vvc1", b"vvi1", b"mp4v", b"s263", b"h263",
    b"apch", b"apcn", b"apcs", b"apco", b"ap4h", b"ap4x", b"aprn", b"aprh", b"raw ", b"rle ",
    b"2vuy", b"2Vuy", b"yuv2", b"yuvs", b"v210", b"v308", b"v408", b"v410", b"b16g", b"b48r",
    b"b64a", b"SVQ1", b"SVQ3", b"cvid", b"AVdn", b"AVdh", b"CFHD", b"FFV1", b"rpza", b"smc ",
    b"8BPS", b"drac", b"apv1", b"evc1",
];
/// Those whose frames are picture files, each of which may say what one says.
const FILES: [&[u8; 4]; 4] = [b"jpeg", b"mjpa", b"mjpb", b"png "];
/// The codings of a sound track.
const SOUNDS: [&[u8; 4]; 46] = [
    b"mp4a", b"alac", b"ac-3", b"ec-3", b"ac-4", b"MAC3", b"MAC6", b"Opus", b"fLaC", b"mlpa",
    b"dtsc", b"dtsh", b"dtsl", b"dtse", b"dtsx", b"mha1", b"mha2", b"mhm1", b"mhm2", b"iamf",
    b"samr", b"sawb", b"sawp", b".mp3", b"ima4", b"ulaw", b"alaw", b"in24", b"in32", b"fl32",
    b"fl64", b"twos", b"sowt", b"lpcm", b"ipcm", b"fpcm", b"raw ", b"NONE", b"Qclp", b"QDM2",
    b"QDMC", b"agsm", b"spex", b"sevc", b"dvi ", b"apac",
];
/// The properties of a picture that stay: what a decoder needs, the shape, the direction and the colours.
const PROPERTIES: [&[u8; 4]; 32] = [
    b"hvcC", b"lhvC", b"avcC", b"vvcC", b"av1C", b"jpgC", b"j2kH", b"uncC", b"cmpd", b"cmpC",
    b"icef", b"cpat", b"splz", b"colr", b"ispe", b"pasp", b"pixi", b"rloc", b"auxC", b"clap",
    b"irot", b"imir", b"lsel", b"a1op", b"a1lx", b"tols", b"oinf", b"iscl", b"mdcv", b"clli",
    b"cclv", b"amve",
];

/// A picture's or a sound's fields before its own boxes.
const PICTURE_HEAD: usize = 78;
const SOUND_HEAD: usize = 28;
/// The boxes of a picture track's coding that stay: what a decoder needs, the shape and the colours.
const PICTURE_CODING: [&[u8; 4]; 38] = [
    b"avcC", b"hvcC", b"lhvC", b"hvcE", b"avcE", b"dvcC", b"dvvC", b"dvwC", b"av1C", b"vpcC",
    b"vvcC", b"esds", b"d263", b"mvcC", b"svcC", b"jpgC", b"glbl", b"ACLR", b"APRG", b"ARES",
    b"ADHR", b"sinf", b"auxi", b"colr", b"pasp", b"clap", b"fiel", b"gama", b"btrt", b"mdcv",
    b"clli", b"cclv", b"SmDm", b"CoLL", b"amve", b"chrm", b"apvC", b"evcC",
];
/// Those of a sound's, and of the box a QuickTime file puts them in, which one without a name ends.
const SOUND_CODING: [&[u8; 4]; 22] = [
    b"wave", b"esds", b"alac", b"dac3", b"dec3", b"dac4", b"dOps", b"dfLa", b"dmlp", b"ddts",
    b"mhaC", b"iacb", b"damr", b"pcmC", b"chan", b"chnl", b"btrt", b"srat", b"sinf", b"glbl",
    b"SA3D", b"dapa",
];
const WAVE: [&[u8; 4]; 9] = [
    b"frma",
    b"mp4a",
    b"esds",
    b"enda",
    b"alac",
    b"samr",
    b"damr",
    b"chan",
    b"\0\0\0\0",
];

/// Whether `b` begins as such a file does.
pub(super) fn is(b: &[u8]) -> bool {
    matches!(
        take(b, 4, 4),
        Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip" | b"pnot")
    )
}

pub(super) fn clean(b: &[u8]) -> Option<Done> {
    // Canon's RAW photos: what they say of the camera is needed to develop them.
    if take(b, 4, 8) == Some(b"ftypcrx ") {
        return None;
    }
    let mut file = File {
        b,
        ..File::default()
    };
    file.read()?;
    file.agrees()?;
    let mut out = Zeroizing::new(b.to_vec());
    if !file.fragments {
        for data in file.unread() {
            out.get_mut(data)?.fill(0);
        }
    }
    for (at, fill) in &file.fills {
        out.get_mut(at.clone())?.fill(*fill);
    }
    for (at, bytes) in &file.puts {
        out.get_mut(*at..at.checked_add(bytes.len())?)?
            .copy_from_slice(bytes);
    }
    let mut partly = file.partly || file.fragments;
    for profile in &file.profiles {
        partly |= !icc::clean(out.get_mut(profile.clone())?);
    }
    Some(Done { bytes: out, partly })
}

#[derive(Clone, Copy)]
struct Part {
    kind: [u8; 4],
    at: usize,
    body: usize,
    end: usize,
}

#[derive(Default)]
struct File<'a> {
    b: &'a [u8],
    boxes: usize,
    /// What is overwritten: with one byte over a stretch, or with other bytes.
    fills: Vec<(Range<usize>, u8)>,
    puts: Vec<(usize, &'static [u8])>,
    /// The data's own boxes, and what in them is pointed at by what stays.
    data: Vec<Range<usize>>,
    kept: Vec<Range<usize>>,
    /// The items that go.
    blanked: Vec<Range<usize>>,
    fragments: bool,
    /// The numbers of the tracks that went, and the references of those that stay.
    gone: Vec<usize>,
    references: Vec<Part>,
    /// The colour profiles.
    profiles: Vec<Range<usize>>,
    /// A part could not be looked into.
    partly: bool,
}

impl<'a> File<'a> {
    fn read(&mut self) -> Option<()> {
        let mut shows = false;
        let parts = self.parts(0, self.b.len())?;
        for part in parts.iter().copied() {
            match &part.kind {
                b"ftyp" | b"styp" | b"sidx" | b"ssix" | b"pdin" => {}
                b"wide" => self.zero(part.body..part.end),
                b"mdat" => self.data.push(part.body..part.end),
                b"moov" => shows |= self.movie(part)?,
                b"moof" | b"mfra" => self.fragments = true,
                b"meta" if self.handler(part.body + 4, part.end) == Some(*b"pict") => {
                    self.pictures(part)?;
                    shows = true;
                }
                _ => self.free(part),
            }
        }
        self.gone.sort_unstable();
        // Once it is known which tracks went.
        for part in parts {
            match &part.kind {
                b"moof" => self.fragment(part)?,
                // An index, which names them too.
                b"mfra" if !self.gone.is_empty() => self.free(part),
                _ => {}
            }
        }
        for references in std::mem::take(&mut self.references) {
            for reference in self.parts(references.body, references.end)? {
                let ids = self.b.get(reference.body..reference.end)?;
                let (ids, _) = ids.as_chunks::<4>();
                let went = |id: &[u8; 4]| {
                    be32(id, 0).is_some_and(|id| self.gone.binary_search(&id).is_ok())
                };
                if ids.iter().any(went) {
                    self.free(references);
                    break;
                }
            }
        }
        shows.then_some(())
    }

    /// The boxes between `at` and `end`, which they fill (but for a rest too short to be one, which is zeroed). The last
    /// one of the file may leave its length out.
    fn parts(&mut self, mut at: usize, end: usize) -> Option<Vec<Part>> {
        let mut parts = Vec::new();
        while end.checked_sub(at)? >= 8 {
            self.boxes += 1;
            if self.boxes > MAX_BOXES {
                return None;
            }
            let (head, len) = match be32(self.b, at)? {
                0 if end == self.b.len() => (8, end - at),
                1 => (16, be64(self.b, at + 8)?),
                len => (8, len),
            };
            let next = at.checked_add(len)?;
            if len < head || next > end {
                return None;
            }
            parts.push(Part {
                kind: super::array(self.b, at + 4)?,
                at,
                body: at + head,
                end: next,
            });
            at = next;
        }
        self.zero(at..end);
        Some(parts)
    }

    fn zero(&mut self, at: Range<usize>) {
        if !at.is_empty() {
            self.fills.push((at, 0));
        }
    }

    /// `n` bytes of `part` from `from` in its body on are zeroed; a part that is shorter does not add up.
    fn blank(&mut self, part: Part, from: usize, n: usize) -> Option<()> {
        let at = part.body.checked_add(from)?;
        let end = at.checked_add(n)?;
        if end > part.end {
            return None;
        }
        self.zero(at..end);
        Some(())
    }

    fn free(&mut self, part: Part) {
        self.puts.push((part.at + 4, b"free"));
        self.zero(part.body..part.end);
    }

    /// `part`'s boxes from `from` in its body on: those of `kinds`, the others are freed.
    fn only(&mut self, part: Part, from: usize, kinds: &[&[u8; 4]]) -> Option<Vec<Part>> {
        let mut kept = self.parts(part.body.checked_add(from)?, part.end)?;
        kept.retain(|p| {
            let stays = kinds.contains(&&p.kind);
            if !stays {
                self.free(*p);
            }
            stays
        });
        Some(kept)
    }

    /// The kind the handler box between `at` and `end` names.
    fn handler(&mut self, at: usize, end: usize) -> Option<[u8; 4]> {
        // Looked at before it is known whether the box stays, so nothing is overwritten for it.
        let fills = self.fills.len();
        let parts = self.parts(at, end);
        self.fills.truncate(fills);
        // A box of another make (a film's own `meta` begins otherwise) names none.
        let found = parts?.into_iter().find(|p| &p.kind == b"hdlr")?;
        super::array(self.b.get(..found.end)?, found.body + 8)
    }

    /// The times a header begins with: when it was made and when it was changed.
    fn times(&mut self, part: Part) -> Option<()> {
        let n = if *self.b.get(part.body)? == 1 { 16 } else { 8 };
        self.blank(part, 4, n)
    }

    /// The handler's maker and its name.
    fn unnamed(&mut self, part: Part) -> Option<()> {
        self.blank(part, 12, (part.end - part.body).checked_sub(12)?)
    }

    /// Whether a track stays: with none, this is no film that is known here.
    fn movie(&mut self, moov: Part) -> Option<bool> {
        let mut shows = false;
        let parts = self.parts(moov.body, moov.end)?;
        for part in parts.iter().copied().filter(|p| &p.kind == b"trak") {
            shows |= self.track(part)?;
        }
        self.gone.sort_unstable();
        for part in parts {
            match &part.kind {
                b"trak" => {}
                b"mvhd" => self.times(part)?,
                b"mvex" => {
                    for part in self.only(part, 0, &[b"mehd", b"trex", b"leva", b"trep"])? {
                        if &part.kind == b"trex" && self.went(part)? {
                            self.free(part);
                        }
                    }
                }
                b"pssh" => {}
                // Packed: what is in it cannot be seen.
                b"cmov" => return None,
                _ => self.free(part),
            }
        }
        Some(shows)
    }

    fn fragment(&mut self, moof: Part) -> Option<()> {
        for part in self.only(moof, 0, &[b"mfhd", b"traf"])? {
            if &part.kind != b"traf" {
                continue;
            }
            const STAYS: [&[u8; 4]; 10] = [
                b"tfhd", b"tfdt", b"trun", b"sbgp", b"sgpd", b"subs", b"saiz", b"saio", b"senc",
                b"sdtp",
            ];
            let mark = (self.fills.len(), self.puts.len());
            let head = self
                .only(part, 0, &STAYS)?
                .into_iter()
                .find(|p| &p.kind == b"tfhd")?;
            if self.went(head)? {
                self.fills.truncate(mark.0);
                self.puts.truncate(mark.1);
                self.free(part);
            }
        }
        Some(())
    }

    /// Whether the track that `part` names first is one that went.
    fn went(&self, part: Part) -> Option<bool> {
        let id = be32(self.b, part.body + 4)?;
        Some(self.gone.binary_search(&id).is_ok())
    }

    /// Whether the track stays.
    fn track(&mut self, trak: Part) -> Option<bool> {
        const STAYS: [&[u8; 4]; 6] = [b"tkhd", b"edts", b"tref", b"trgr", b"mdia", b"tapt"];
        let mark = (self.fills.len(), self.puts.len());
        let parts = self.only(trak, 0, &STAYS)?;
        if twice(&parts) {
            return None;
        }
        let part = |kind: &[u8; 4]| parts.iter().copied().find(|p| &p.kind == kind);
        let (head, media) = (part(b"tkhd")?, part(b"mdia")?);
        let kind = self
            .handler(media.body, media.end)
            .filter(|kind| SHOWN.contains(&kind));
        let version = *self.b.get(head.body)?;
        self.times(head)?;
        self.media(media, kind)?;
        if kind.is_some() {
            self.references.extend(part(b"tref"));
        } else {
            let id = head.body + if version == 1 { 20 } else { 12 };
            self.gone.push(be32(self.b, id)?);
            // The whole box goes instead of its parts.
            self.fills.truncate(mark.0);
            self.puts.truncate(mark.1);
            self.free(trak);
        }
        Some(kind.is_some())
    }

    /// `kind`: what a track that stays shows.
    fn media(&mut self, mdia: Part, kind: Option<[u8; 4]>) -> Option<()> {
        let parts = self.only(mdia, 0, &[b"mdhd", b"hdlr", b"minf", b"elng"])?;
        if twice(&parts) {
            return None;
        }
        for part in parts {
            match &part.kind {
                b"mdhd" => self.times(part)?,
                b"hdlr" => self.unnamed(part)?,
                b"minf" => {
                    const STAYS: [&[u8; 4]; 5] = [b"vmhd", b"smhd", b"hdlr", b"dinf", b"stbl"];
                    let parts = self.only(part, 0, &STAYS)?;
                    if twice(&parts) {
                        return None;
                    }
                    for part in parts {
                        match &part.kind {
                            b"hdlr" => self.unnamed(part)?,
                            b"dinf" => self.sources(part)?,
                            b"stbl" => self.samples(part, kind)?,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        Some(())
    }

    /// Where the data lies: in this file, or it cannot be told what stays.
    fn sources(&mut self, dinf: Part) -> Option<()> {
        for dref in self.only(dinf, 0, &[b"dref"])? {
            for source in self.parts(dref.body.checked_add(8)?, dref.end)? {
                if *self.b.get(source.body.checked_add(3)?)? & 1 == 0 {
                    return None;
                }
                // The path it was made at.
                self.blank(source, 4, (source.end - source.body).checked_sub(4)?)?;
            }
        }
        Some(())
    }

    fn samples(&mut self, stbl: Part, kind: Option<[u8; 4]>) -> Option<()> {
        const STAYS: [&[u8; 4]; 19] = [
            b"stsd", b"stts", b"ctts", b"cslg", b"stsc", b"stsz", b"stz2", b"stco", b"co64",
            b"stss", b"stsh", b"stps", b"padb", b"stdp", b"sdtp", b"sbgp", b"sgpd", b"subs",
            b"saio",
        ];
        let parts = self.only(stbl, 0, &STAYS)?;
        if twice(&parts) {
            return None;
        }
        let part = |kinds: &[&[u8; 4]]| parts.iter().copied().find(|p| kinds.contains(&&p.kind));
        // It points at more data than the samples (a locked film's).
        if part(&[b"saio"]).is_some() {
            return None;
        }
        let formats = part(&[b"stsd"])?;
        let plain = *self.b.get(formats.body)? == 1;
        let formats = self.parts(formats.body.checked_add(8)?, formats.end)?;
        let packet = match formats[..] {
            [format] if kind == Some(*b"soun") => self.sound_packet(format, plain),
            _ => None,
        };
        for format in formats {
            match kind.as_ref() {
                Some(b"soun") => self.sound(format, plain)?,
                Some(_) => self.picture(format)?,
                None => {}
            }
        }
        let shown = kind.is_some();
        let chunks = part(&[b"stco", b"co64"])?;
        let runs = part(&[b"stsc"])?;
        let sizes = part(&[b"stsz", b"stz2"])?;

        let wide = &chunks.kind == b"co64";
        let count = be32(self.b, chunks.body + 4)?;
        let begins = self.table(chunks, 8, count, if wide { 8 } else { 4 })?;
        let run_count = be32(self.b, runs.body + 4)?;
        let run_table = self.table(runs, 8, run_count, 12)?;
        let n = be32(self.b, sizes.body + 8)?;
        let field = if &sizes.kind == b"stz2" {
            usize::from(*self.b.get(sizes.body + 7)?)
        } else {
            32
        };
        let same = if field == 32 {
            be32(self.b, sizes.body + 4)?
        } else {
            0
        };
        let each: &[u8] = match (same, field) {
            (0, 4) => self.table(sizes, 12, n.div_ceil(2), 1)?,
            (0, 8 | 16 | 32) => self.table(sizes, 12, n, field / 8)?,
            (0, _) => return None,
            _ => &[],
        };
        let size = |i: usize| match field {
            4 => Some(usize::from(*each.get(i / 2)? >> (4 * (1 - i % 2)) & 15)),
            8 => each.get(i).copied().map(usize::from),
            16 => be16(each, 2 * i),
            _ => be32(each, 4 * i),
        };

        let (mut run, mut sample) = (0, 0usize);
        for chunk in 0..count {
            let begin = if wide {
                be64(begins, 8 * chunk)?
            } else {
                be32(begins, 4 * chunk)?
            };
            // The last run that begins at this chunk (they count from one) or before it.
            while run + 1 < run_count && be32(run_table, 12 * (run + 1))? <= chunk + 1 {
                run += 1;
            }
            let of_chunk = be32(run_table, 12 * run + 4)?.min(n - sample);
            let len = match (same, packet) {
                (0, _) => {
                    let mut len = 0usize;
                    for i in sample..sample + of_chunk {
                        len = len.checked_add(size(i)?)?;
                    }
                    len
                }
                // An old way to say that the sound's description tells it.
                (1, _) if kind == Some(*b"soun") => {
                    let (bytes, samples) = packet?;
                    of_chunk.div_ceil(samples).checked_mul(bytes)?
                }
                // Two that do not agree: what lies between the chunks could be sound.
                (_, Some((bytes, 1))) if bytes != same => return None,
                _ => same.checked_mul(of_chunk)?,
            };
            self.points(begin, len, shown)?;
            sample += of_chunk;
        }
        Some(())
    }

    /// `count` rows of `row` bytes each, from `from` in `part`'s body on: all there, whatever the count says.
    fn table(&self, part: Part, from: usize, count: usize, row: usize) -> Option<&'a [u8]> {
        let at = part.body.checked_add(from)?;
        let end = at.checked_add(count.checked_mul(row)?)?;
        self.b
            .get(at..end.min(part.end))
            .filter(|t| t.len() == end - at)
    }

    fn points(&mut self, begin: usize, len: usize, stays: bool) -> Option<()> {
        let end = begin.checked_add(len)?;
        if end > self.b.len() {
            return None;
        }
        if stays && len > 0 {
            match self.kept.last_mut() {
                Some(last) if last.end == begin => last.end = end,
                _ => self.kept.push(begin..end),
            }
        }
        Some(())
    }

    /// How many bytes one sample of an uncompressed or evenly packed sound has, as bytes for a number of samples. `None`
    /// where its description does not say so.
    fn sound_packet(&self, format: Part, plain: bool) -> Option<(usize, usize)> {
        let channels = be16(self.b, format.body + 16)?;
        let bits = be16(self.b, format.body + 18)?;
        let packet = match be16(self.b, format.body + 8)? {
            1 if !plain => (
                be32(self.b, format.body + 36)?,
                be32(self.b, format.body + 28)?,
            ),
            2 => (
                be32(self.b, format.body + 56)?,
                be32(self.b, format.body + 60)?,
            ),
            0 | 1 => {
                let each = match &format.kind {
                    b"ulaw" | b"alaw" => 1,
                    b"in24" => 3,
                    b"in32" | b"fl32" => 4,
                    b"fl64" => 8,
                    b"raw " | b"twos" | b"sowt" | b"NONE" | b"lpcm" | b"ipcm" if bits % 8 == 0 => {
                        bits / 8
                    }
                    _ => return None,
                };
                (channels * each, 1)
            }
            _ => return None,
        };
        (packet.0 > 0 && packet.1 > 0).then_some(packet)
    }

    /// How a picture track's samples are coded: the maker's mark, the coder's name, and what a camera added.
    fn picture(&mut self, format: Part) -> Option<()> {
        let files = FILES.contains(&&format.kind);
        if !files && !CODED.contains(&&format.kind) {
            // What its decoder needs is not known either.
            self.partly = true;
            return Some(());
        }
        self.partly |= files;
        self.blank(format, 12, 4)?;
        self.blank(format, 42, 32)?;
        self.coding(format, PICTURE_HEAD, &PICTURE_CODING);
        Some(())
    }

    /// How a sound's samples are coded. `plain`: a version 1 that is not QuickTime's, and has no more fields.
    fn sound(&mut self, format: Part, plain: bool) -> Option<()> {
        if !SOUNDS.contains(&&format.kind) {
            self.partly = true;
            return Some(());
        }
        self.blank(format, 12, 4)?;
        let head = match be16(self.b, format.body + 8)? {
            0 => SOUND_HEAD,
            1 if plain => SOUND_HEAD,
            1 => SOUND_HEAD + 16,
            // It says how long it is, from the box's beginning.
            2 => be32(self.b, format.body + SOUND_HEAD)?.checked_sub(format.body - format.at)?,
            _ => {
                self.partly = true;
                return Some(());
            }
        };
        self.coding(format, head, &SOUND_CODING);
        Some(())
    }

    /// The boxes of `part` from `from` in its body on: those of `kinds` stay. What is no box there (an old film's colour
    /// table) stays as it is.
    fn coding(&mut self, part: Part, from: usize, kinds: &[&[u8; 4]]) {
        let mark = (self.fills.len(), self.puts.len());
        let Some(parts) = self.only(part, from, kinds) else {
            self.fills.truncate(mark.0);
            self.puts.truncate(mark.1);
            self.partly = true;
            return;
        };
        for part in parts {
            self.stays(part);
            match &part.kind {
                b"wave" => self.coding(part, 0, &WAVE),
                // Whose decoder it is.
                b"damr" | b"d263" => self.zero(part.body..part.end.min(part.body + 4)),
                _ => {}
            }
        }
    }

    /// A box of a coding that stays, and may hold more than the numbers it is there for.
    fn stays(&mut self, part: Part) {
        self.partly |= !boxes::plain(&part.kind, &self.b[part.body..part.end]);
        match &part.kind {
            b"colr" => self.colours(part),
            b"dfLa" if self.blocks(part).is_none() => self.partly = true,
            _ => {}
        }
    }

    /// A FLAC sound's blocks: the first, of numbers, stays. Any other (texts, a cover) becomes one that fills a gap.
    fn blocks(&mut self, part: Part) -> Option<()> {
        let b = self.b.get(..part.end)?;
        let mut at = part.body + 4;
        let mut others = Vec::new();
        loop {
            let head = be32(b, at)?;
            let (last, kind, len) = (head >> 31 == 1, (head >> 24) & 127, head & 0xff_ffff);
            let end = (at + 4).checked_add(len)?;
            if end > b.len() || (at == part.body + 4) != (kind == 0) || (kind == 0 && len != 34) {
                return None;
            }
            if kind != 0 {
                others.push((at, last, end));
            }
            at = end;
            if last {
                break;
            }
        }
        if at != part.end {
            return None;
        }
        for (at, last, end) in others {
            self.puts.push((at, if last { b"\x81" } else { b"\x01" }));
            self.zero(at + 4..end);
        }
        Some(())
    }

    /// Colours, told by numbers or by a profile.
    fn colours(&mut self, colr: Part) {
        match take(self.b, colr.body, 4) {
            Some(b"nclx" | b"nclc") if colr.end - colr.body <= 11 => {}
            Some(b"prof" | b"rICC") if colr.end - colr.body >= 4 => {
                self.profiles.push(colr.body + 4..colr.end);
            }
            _ => self.partly = true,
        }
    }

    /// A picture's items (HEIC, AVIF): the pictures stay, their EXIF and XMP and what else is no picture is blanked.
    fn pictures(&mut self, meta: Part) -> Option<()> {
        const STAYS: [&[u8; 4]; 9] = [
            b"hdlr", b"pitm", b"iinf", b"iloc", b"iprp", b"iref", b"idat", b"grpl", b"dinf",
        ];
        let parts = self.only(meta, 4, &STAYS)?;
        if twice(&parts) {
            return None;
        }
        let part = |kind: &[u8; 4]| parts.iter().copied().find(|p| &p.kind == kind);
        if let Some(handler) = part(b"hdlr") {
            self.unnamed(handler)?;
        }
        if let Some(sources) = part(b"dinf") {
            self.sources(sources)?;
        }
        if let Some(properties) = part(b"iprp") {
            let parts = self.only(properties, 0, &[b"ipco", b"ipma"])?;
            let all = parts.iter().copied().find(|p| &p.kind == b"ipco")?;
            if twice(&parts) {
                return None;
            }
            // Counted by their place, which a freed one keeps.
            let mut gone = Vec::new();
            for one in self.parts(all.body, all.end)? {
                let stays = PROPERTIES.contains(&&one.kind);
                gone.push(!stays);
                if !stays {
                    self.free(one);
                } else {
                    self.stays(one);
                }
            }
            for uses in parts.iter().filter(|p| &p.kind == b"ipma") {
                self.unneeded(*uses, &gone)?;
            }
        }
        let items = self.items(part(b"iinf")?)?;
        // An item that is a file of its own may say what one says.
        self.partly |= items.iter().any(|i| matches!(&i.1, b"jpeg" | b"j2k1"));
        let idat = part(b"idat");
        self.data.extend(idat.map(|p| p.body..p.end));
        self.places(part(b"iloc")?, &items, idat)
    }

    /// Whether no item needs a property that is `gone` to be shown: `uses` says which it has.
    fn unneeded(&self, uses: Part, gone: &[bool]) -> Option<()> {
        let b = self.b.get(..uses.end)?;
        let (version, wide) = (*b.get(uses.body)?, *b.get(uses.body + 3)? & 1 == 1);
        let mut at = uses.body + 8;
        for _ in 0..be32(b, uses.body + 4)? {
            at += if version == 0 { 2 } else { 4 };
            let count = *b.get(at)?;
            at += 1;
            for _ in 0..count {
                let (needed, which) = if wide {
                    let use_ = be16(b, at)?;
                    (use_ & 0x8000 != 0, use_ & 0x7fff)
                } else {
                    let use_ = usize::from(*b.get(at)?);
                    (use_ & 0x80 != 0, use_ & 0x7f)
                };
                at += if wide { 2 } else { 1 };
                // Counted from one.
                if needed && which > 0 && gone.get(which - 1) != Some(&false) {
                    return None;
                }
            }
        }
        Some(())
    }

    /// The items: their numbers and kinds, by number. The names they were given are blanked.
    fn items(&mut self, iinf: Part) -> Option<Vec<(usize, [u8; 4])>> {
        let from = if *self.b.get(iinf.body)? == 0 { 6 } else { 8 };
        let mut items = Vec::new();
        for item in self.only(iinf, from, &[b"infe"])? {
            let (id, kind) = match *self.b.get(item.body)? {
                2 => (be16(self.b, item.body + 4)?, item.body + 8),
                3 => (be32(self.b, item.body + 4)?, item.body + 10),
                _ => return None,
            };
            if kind + 4 > item.end {
                return None;
            }
            let name = self.b.get(kind + 4..item.end)?;
            let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            // Spaces: what follows the name is found by where it ends.
            self.fills.push((kind + 4..kind + 4 + len, b' '));
            let of = super::array(self.b, kind)?;
            if PICTURES.contains(&&of) {
                self.zero(kind + 4 + len..item.end);
            }
            items.push((id, of));
        }
        items.sort_unstable();
        Some(items)
    }

    /// Where the items lie: what stays is kept, the rest is blanked.
    fn places(&mut self, iloc: Part, items: &[(usize, [u8; 4])], idat: Option<Part>) -> Option<()> {
        let b: &'a [u8] = self.b.get(..iloc.end)?;
        let version = *b.get(iloc.body)?;
        let (one, two) = (*b.get(iloc.body + 4)?, *b.get(iloc.body + 5)?);
        let sizes = [
            one >> 4,
            one & 15,
            two >> 4,
            if version == 0 { 0 } else { two & 15 },
        ];
        if version > 2 || sizes.iter().any(|s| !matches!(s, 0 | 4 | 8)) {
            return None;
        }
        let [offset_size, len_size, base_size, index_size] = sizes;
        let mut at = iloc.body + 6;
        let mut number = |size: u8| {
            let n = match size {
                0 => Some(0),
                2 => be16(b, at),
                4 => be32(b, at),
                _ => be64(b, at),
            };
            at += usize::from(size);
            n
        };
        let (mut extents, mut blanked) = (0, 0usize);
        for _ in 0..number(if version < 2 { 2 } else { 4 })? {
            let id = number(if version < 2 { 2 } else { 4 })?;
            let method = if version == 0 { 0 } else { number(2)? & 15 };
            // In another file.
            if number(2)? != 0 {
                return None;
            }
            let base = number(base_size)?;
            let kind = items
                .binary_search_by_key(&id, |i| i.0)
                .ok()
                .and_then(|i| items.get(i))
                .map(|i| i.1);
            let picture = kind.is_some_and(|k| PICTURES.contains(&&k));
            let mut first = true;
            for _ in 0..number(2)? {
                extents += 1;
                if extents > MAX_EXTENTS {
                    return None;
                }
                number(index_size)?;
                let offset = base.checked_add(number(offset_size)?)?;
                let len = number(len_size)?;
                let begin = match (method, idat) {
                    (0, _) => offset,
                    (1, Some(idat)) => idat.body.checked_add(offset)?,
                    // Made of other items, which are there themselves.
                    (2, _) if picture => continue,
                    _ => return None,
                };
                // To the end of whatever holds it: not told how much that is.
                if len == 0 {
                    return None;
                }
                self.points(begin, len, picture)?;
                if !picture {
                    // Items may share their bytes, but not so that the file is overwritten again and again.
                    blanked += len;
                    if blanked > self.b.len() {
                        return None;
                    }
                    let (blank, empty) = match kind.as_ref() {
                        Some(b"mime") => (b' ', NO_XMP),
                        Some(b"Exif") => (0, NO_EXIF),
                        _ => (0, &[][..]),
                    };
                    self.blanked.push(begin..begin + len);
                    self.fills.push((begin..begin + len, blank));
                    if first && len >= empty.len() {
                        self.puts.push((begin, empty));
                    }
                }
                first = false;
            }
        }
        Some(())
    }

    /// Whether what is pointed at lies in the data, and nothing that stays is overwritten. Sorts both on the way.
    fn agrees(&mut self) -> Option<()> {
        self.data.sort_unstable_by_key(|d| d.start);
        self.kept.sort_unstable_by_key(|k| k.start);
        self.blanked.sort_unstable_by_key(|b| b.start);
        let mut blanked = self.blanked.iter().peekable();
        // To where the stretches that go have reached: they may lie over each other.
        let mut gone_to = 0;
        for kept in &self.kept {
            while let Some(b) = blanked.next_if(|b| b.start < kept.end) {
                gone_to = gone_to.max(b.end);
            }
            if gone_to > kept.start {
                return None;
            }
        }
        let data = |stretch: &Range<usize>| {
            let at = self.data.partition_point(|d| d.end < stretch.end);
            self.data.get(at).is_some_and(|d| d.start <= stretch.start)
        };
        self.kept
            .iter()
            .chain(&self.blanked)
            .all(data)
            .then_some(())
    }

    /// The stretches of the data that nothing that stays points at.
    fn unread(&self) -> Vec<Range<usize>> {
        let mut kept = self.kept.iter().peekable();
        let mut unread = Vec::new();
        // The data's boxes come in order, so each stretch is met once.
        let mut read_to = 0;
        for data in &self.data {
            read_to = read_to.max(data.start);
            while let Some(next) = kept.next_if(|k| k.start < data.end) {
                if next.start > read_to {
                    unread.push(read_to..next.start);
                }
                read_to = read_to.max(next.end);
            }
            if read_to < data.end {
                unread.push(read_to..data.end);
            }
        }
        unread
    }
}

/// Whether a box is there twice of which there is one. Some kinds may come more often.
fn twice(parts: &[Part]) -> bool {
    let mut kinds: Vec<_> = parts
        .iter()
        .map(|p| p.kind)
        .filter(|k| {
            !matches!(
                k,
                b"sbgp" | b"sgpd" | b"subs" | b"trgr" | b"ipma" | b"colr" | b"free"
            )
        })
        .collect();
    kinds.sort_unstable();
    kinds.windows(2).any(|two| two[0] == two[1])
}
