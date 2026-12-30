//! The files of `tests/fixtures/with-a-place` (made by its `make.py`): each says where it was taken, by what and when,
//! in every part that can say it.

use std::io::{Read, Write};
use std::time::Duration;

use zeroize::Zeroizing;

use super::{Cleaning, clean};

macro_rules! file {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!("../../../../tests/fixtures/with-a-place/", $name)) as &[u8],
        )
    };
}

const FILES: [(&str, &[u8]); 20] = [
    file!("photo.jpg"),
    file!("still.png"),
    file!("moving.png"),
    file!("still.webp"),
    file!("moving.webp"),
    file!("moving.gif"),
    file!("picture.heic"),
    file!("picture.avif"),
    file!("film.mp4"),
    file!("film.mov"),
    file!("track.mp4"),
    file!("fragments.mp4"),
    file!("sound.m4a"),
    file!("plain.mov"),
    file!("high.mov"),
    file!("gap.mov"),
    file!("gap.mp4"),
    file!("gap-ulaw.mov"),
    file!("frames.mov"),
    file!("flac.mp4"),
];

/// Said of a picture or a film that was not cleaned, or in part only.
const LEFT: Cleaning = Cleaning::NotCleaned { picture: true };

fn cleaned(file: &[u8]) -> (Vec<u8>, Cleaning) {
    let (out, cleaning) = clean(Zeroizing::new(file.to_vec()));
    (out.to_vec(), cleaning)
}

fn holds(file: &[u8], what: &[u8]) -> bool {
    file.windows(what.len()).any(|w| w == what)
}

/// What the files say, as it stands in them: texts, and the numbers of an EXIF place in both byte orders.
fn said(file: &[u8]) -> Vec<String> {
    let place = [48u32, 1, 51, 1, 3024, 100];
    let mut needles = vec![
        (
            "big-endian place",
            place.iter().flat_map(|n| n.to_be_bytes()).collect(),
        ),
        (
            "little-endian place",
            place
                .iter()
                .flat_map(|n| n.to_le_bytes())
                .collect::<Vec<u8>>(),
        ),
    ];
    for text in [
        "SERIAL-0815",
        "+48.8584",
        "PLACE-",
        "2026:05:04",
        "xmpmeta",
        "<serial",
        "tIME",
        "zTXt",
        "MPF",
        "8BIM",
        "udta",
        "libx264",
        "Lavf",
        "VideoHandler",
        "SoundHandler",
        "PlAc",
        "PLCM",
        "PLCR",
        "\0S\0C\0R\0E\0E\0N",
    ] {
        needles.push((text, text.as_bytes().to_vec()));
    }
    needles
        .into_iter()
        .filter(|(_, bytes)| holds(file, bytes))
        .map(|(name, _)| name.to_owned())
        .collect()
}

#[test]
fn nothing_of_the_place_the_device_or_the_time_is_left() {
    for (name, file) in FILES {
        assert!(!said(file).is_empty(), "{name} says something");
        let (out, cleaning) = cleaned(file);
        // Where a film in fragments has its samples is not read, and a frame that is a JPEG file may say what one says.
        let part = matches!(name, "fragments.mp4" | "frames.mov");
        let expected = |all| if part { LEFT } else { all };
        assert_eq!(cleaning, expected(Cleaning::Cleaned), "{name}");
        assert_eq!(said(&out), Vec::<String>::new(), "{name}");
        let (again, cleaning) = cleaned(&out);
        assert_eq!(
            (again == out, cleaning),
            (true, expected(Cleaning::Nothing)),
            "{name} a second time"
        );
    }
}

/// Films, sounds, HEIC and AVIF point into themselves by place: they keep their length, and the coded picture and sound
/// their bytes.
#[test]
fn a_film_keeps_its_length() {
    for (name, file) in &FILES[6..] {
        assert_eq!(cleaned(file).0.len(), file.len(), "{name}");
    }
}

/// The entries of a colour profile that are numbers, by name.
fn numbers(profile: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let at = |i: usize| u32::from_be_bytes(profile[i..i + 4].try_into().unwrap()) as usize;
    if profile.is_empty() {
        return Vec::new();
    }
    (0..at(128))
        .map(|row| 132 + 12 * row)
        .map(|row| {
            (
                profile[row..row + 4].to_vec(),
                profile[at(row + 4)..][..at(row + 8)].to_vec(),
            )
        })
        .filter(|(_, entry)| matches!(&entry[..4], b"XYZ " | b"para" | b"sf32" | b"chrm"))
        .collect()
}

/// A profile that does not add up stays, for without it the colours would be others, and the file says so. All else is
/// cleaned.
#[test]
fn a_damaged_colour_profile_stays_and_is_told() {
    for (name, file) in FILES {
        let Some(at) = file.windows(4).position(|w| w == b"acsp") else {
            continue;
        };
        let mut file = file.to_vec();
        file[at..at + 4].copy_from_slice(b"oops");
        let (out, cleaning) = cleaned(&file);
        assert_eq!(cleaning, LEFT, "{name}");
        assert!(holds(&out, b"PLCM"), "{name}");
        assert!(
            !holds(&out, b"SERIAL-0815 ") && !holds(&out, b"xmpmeta"),
            "{name}"
        );
    }
}

/// Where the colour profile's chunk lies in a PNG.
fn profile_chunk(png: &[u8]) -> std::ops::Range<usize> {
    let at = png.windows(4).position(|w| w == b"iCCP").unwrap() - 4;
    let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
    at..at + len + 12
}

/// A PNG has one colour profile: any other is not unpacked, and goes.
#[test]
fn a_second_colour_profile_of_a_png_goes() {
    for (name, file) in FILES.iter().filter(|(name, _)| name.ends_with(".png")) {
        let chunk = profile_chunk(file);
        let more = file[chunk.clone()].repeat(3);
        let file_with_more = [&file[..chunk.end], &more, &file[chunk.end..]].concat();
        assert!(cleaned(&file_with_more) == cleaned(file), "{name}");
    }
}

/// However many large profiles a PNG holds, one is unpacked. The bound is far above what that takes.
#[test]
fn many_colour_profiles_of_a_png_do_not_multiply_the_work() {
    let (_, file) = FILES.iter().find(|(name, _)| *name == "still.png").unwrap();
    let chunk = profile_chunk(file);
    let data = &file[chunk.start + 8..chunk.end - 4];
    let packed = data.iter().position(|c| *c == 0).unwrap() + 2;
    let mut profile = Vec::new();
    flate2::read::ZlibDecoder::new(&data[packed..])
        .read_to_end(&mut profile)
        .unwrap();
    profile.resize(8_000_000, 0);
    profile[..4].copy_from_slice(&8_000_000u32.to_be_bytes());
    let mut packer = flate2::write::ZlibEncoder::new(b"screen\0\0".to_vec(), Default::default());
    packer.write_all(&profile).unwrap();
    let data = packer.finish().unwrap();
    let len = u32::try_from(data.len()).unwrap().to_be_bytes();
    let large = [&len[..], b"iCCP", &data, b"\0\0\0\0"].concat();
    let file = [&file[..chunk.start], &large.repeat(200), &file[chunk.end..]].concat();
    let start = std::time::Instant::now();
    assert_eq!(cleaned(&file).1, Cleaning::Cleaned);
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
}

/// What stands behind the end of a packed profile goes, also when the profile itself has nothing to clean.
#[test]
fn nothing_stays_behind_a_packed_colour_profile() {
    for (name, file) in FILES.iter().filter(|(name, _)| name.ends_with(".png")) {
        let clean_file = cleaned(file).0;
        assert_eq!(cleaned(&clean_file).1, Cleaning::Nothing, "{name}");
        let chunk = profile_chunk(&clean_file);
        let hidden = b"PLACE-BEHIND";
        let mut file = clean_file.clone();
        let len = u32::try_from(chunk.len() - 12 + hidden.len()).unwrap();
        file[chunk.start..chunk.start + 4].copy_from_slice(&len.to_be_bytes());
        let end = chunk.end - 4;
        file.splice(end..end, *hidden);
        assert!(cleaned(&file) == (clean_file, Cleaning::Cleaned), "{name}");
    }
}

/// `film` with the first `from` after its first `after` called `to`, and where that lies.
fn renamed(film: &[u8], after: &[u8; 4], from: &[u8; 4], to: &[u8; 4]) -> (Vec<u8>, usize) {
    let find = |kind: &[u8; 4], from: usize| {
        film[from..].windows(4).position(|w| w == kind).unwrap() + from
    };
    let at = find(from, find(after, 0));
    let mut film = film.to_vec();
    film[at..at + 4].copy_from_slice(to);
    (film, at)
}

/// How a coding nobody here knows is decoded is not known either: its description stays whole, and the film says so. All
/// else is cleaned.
#[test]
fn an_unknown_coding_keeps_what_its_decoder_needs() {
    let film = FILES
        .iter()
        .find(|(name, _)| *name == "film.mov")
        .unwrap()
        .1;
    for coding in [b"avc1", b"mp4a"] {
        let (film, at) = renamed(film, b"stsd", coding, b"what");
        let len = u32::from_be_bytes(film[at - 4..at].try_into().unwrap()) as usize;
        let entry = at - 4..at - 4 + len;
        assert!(holds(&film[entry.clone()], b"PlAc"));
        let (out, cleaning) = cleaned(&film);
        assert_eq!(cleaning, LEFT);
        assert!(out[entry.clone()] == film[entry]);
        assert!(!holds(&out, b"+48.8584"));
    }
}

/// The codings of newer phones stay with their decoder's own box; one whose content is not known here is told.
#[test]
fn a_newer_coding_keeps_its_decoders_box() {
    let film = FILES
        .iter()
        .find(|(name, _)| *name == "film.mp4")
        .unwrap()
        .1;
    for (coding, its_box, to, to_box, expected) in [
        (b"avc1", b"avcC", b"apv1", b"apvC", Cleaning::Cleaned),
        (b"avc1", b"avcC", b"evc1", b"evcC", LEFT),
        (b"mp4a", b"esds", b"apac", b"dapa", LEFT),
    ] {
        let (film, _) = renamed(film, b"stsd", coding, to);
        let (film, at) = renamed(&film, to, its_box, to_box);
        let len = u32::from_be_bytes(film[at - 4..at].try_into().unwrap()) as usize;
        let (out, cleaning) = cleaned(&film);
        assert_eq!(cleaning, expected);
        assert!(!holds(&out, b"SERIAL-0815"));
        assert!(out[at - 4..at - 4 + len] == film[at - 4..at - 4 + len]);
    }
}

/// FLAC's own blocks in an MP4 that do not add up stay, and the file says so.
#[test]
fn flac_blocks_that_do_not_add_up_are_told() {
    let (_, file) = FILES.iter().find(|(name, _)| *name == "flac.mp4").unwrap();
    assert_eq!(cleaned(file).1, Cleaning::Cleaned);
    let first = file.windows(4).position(|w| w == b"dfLa").unwrap() + 8;
    // The first block's kind and length, and the second's length.
    for (at, byte) in [
        (first, 4),
        (first, 0x80),
        (first + 3, 33),
        (first + 41, 255),
    ] {
        let mut file = file.to_vec();
        file[at] = byte;
        assert_eq!(cleaned(&file).1, Cleaning::NotCleaned { picture: false });
    }
}

/// A box that stays holds its numbers and nothing else: a text in it, or a block of another kind, is told.
#[test]
fn a_kept_box_holds_nothing_but_its_numbers() {
    use super::boxes::plain;
    let avc = b"\x01\x42\0\x0a\xff\xe1\0\x02\x67\x42\x01\0\x02\x68\xce";
    let hevc = |kind: u8| [&[1; 22][..], &[1, kind, 0, 1, 0, 3, kind << 1, 1, 9]].concat();
    let aac =
        b"\0\0\0\0\x03\x19\0\0\0\x04\x11\x40\x15\0\0\0\0\0\0\0\0\0\0\0\x05\x02\x12\x10\x06\x01\x02";
    let with = |b: &[u8], at: usize, byte: u8| {
        let mut b = b.to_vec();
        b[at] = byte;
        b
    };
    for (kind, good) in [
        (b"avcC", avc.to_vec()),
        (b"hvcC", hevc(33)),
        (b"av1C", b"\x81\0\0\0\x0a\x03\0\0\0".to_vec()),
        (b"esds", aac.to_vec()),
        (b"dOps", vec![0; 11]),
        (b"chan", vec![0; 16]),
        (b"pasp", vec![0; 8]),
        (b"auxC", b"\0\0\0\0urn:mpeg:hevc:2015:auxid:1\0".to_vec()),
    ] {
        let name = String::from_utf8_lossy(kind);
        assert!(plain(kind, &good), "{name}");
        assert!(!plain(kind, &[&good[..], &[b'P'; 128]].concat()), "{name}");
        for cut in 0..good.len() {
            plain(kind, &good[..cut]);
        }
    }
    let told = |kind: &[u8; 4], b: &[u8]| assert!(!plain(kind, b));
    // User data (SEI) among the parameter sets, and an AV1 block of a maker's own.
    told(b"avcC", &with(avc, 8, 0x66));
    told(b"hvcC", &hevc(39));
    told(b"av1C", b"\x81\0\0\0\x2a\x03\x04\0\0");
    // An address, a layout that can hold a comment, and the words of the program that made an MPEG-4 picture.
    told(b"esds", &with(aac, 8, 0x40));
    told(b"esds", &with(aac, 27, 0));
    let mut picture = with(aac, 11, 0x20);
    picture.splice(24..28, *b"\x05\x05\0\0\x01\xb2L");
    (picture[5], picture[10]) = (0x1c, 0x14);
    told(b"esds", &picture);
    picture[29] = 0xb0;
    assert!(plain(b"esds", &picture));
    for kind in [b"glbl", b"iacb", b"mhaC", b"sinf", b"jpgC", b"dac4"] {
        told(kind, &[]);
    }
}

fn made(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len() + 8).unwrap().to_be_bytes();
    [&len[..], kind, body].concat()
}

/// An item of a HEIC picture: its kind, and its parts by their place in the data and their length.
type Item<'a> = (&'a [u8; 4], Vec<(u32, u32)>);

/// A HEIC file of these items and properties (and which of them the first item needs), with `data` in a box of `kind`.
fn heic(items: &[Item], properties: &[u8], needs: &[u8], kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let count = u16::try_from(items.len()).unwrap().to_be_bytes();
    let with_data_at = |begin: u32| {
        let mut infos = [&b"\0\0\0\0"[..], &count].concat();
        let mut places = [&b"\0\0\0\0\x44\0"[..], &count].concat();
        for (id, (kind, parts)) in (1u16..).zip(items) {
            let info = [
                &b"\x02\0\0\0"[..],
                &id.to_be_bytes(),
                b"\0\0",
                &kind[..],
                b"\0",
            ]
            .concat();
            infos.extend(made(b"infe", &info));
            places.extend(
                [
                    id.to_be_bytes(),
                    [0, 0],
                    u16::try_from(parts.len()).unwrap().to_be_bytes(),
                ]
                .concat(),
            );
            for (at, len) in parts {
                places.extend([(begin + at).to_be_bytes(), len.to_be_bytes()].concat());
            }
        }
        let used = [
            &b"\0\0\0\0\0\0\0\x01\0\x01"[..],
            &[needs.len() as u8],
            needs,
        ]
        .concat();
        let meta = [
            b"\0\0\0\0".to_vec(),
            made(b"hdlr", b"\0\0\0\0\0\0\0\0pict\0\0\0\0\0\0\0\0\0\0\0\0\0"),
            made(b"iinf", &infos),
            made(b"iloc", &places),
            made(
                b"iprp",
                &[made(b"ipco", properties), made(b"ipma", &used)].concat(),
            ),
        ]
        .concat();
        [made(b"ftyp", b"heic\0\0\0\0"), made(b"meta", &meta)].concat()
    };
    let begin = u32::try_from(with_data_at(0).len() + 8).unwrap();
    [with_data_at(begin), made(kind, data)].concat()
}

/// What goes never lies over what stays, and both lie in the data: any other file is left as it is.
#[test]
fn a_picture_is_never_written_over() {
    let ispe = made(b"ispe", &[0; 12]);
    let at = |place| [(b"hvc1", vec![(0, 50)]), (b"Exif", vec![(place, 50)])];
    let data = [&[7; 50][..], &[9; 50]].concat();
    let good = heic(&at(50), &ispe, &[0x81], b"mdat", &data);
    let (out, cleaning) = cleaned(&good);
    assert_eq!(cleaning, Cleaning::Cleaned);
    assert!(holds(&out, &[7; 50]) && !holds(&out, &[9; 4]));
    let same = |file: Vec<u8>| assert_eq!(cleaned(&file), (file, LEFT));
    same(heic(&at(49), &ispe, &[0x81], b"mdat", &data));
    same(heic(&at(0), &ispe, &[0x81], b"mdat", &data));
    same(heic(&at(50), &ispe, &[0x81], b"plAc", &data));
}

/// A property nobody here knows goes; one the picture cannot be shown without keeps the file as it is.
#[test]
fn an_unknown_property_goes_unless_it_is_needed() {
    let properties = [made(b"ispe", &[0; 12]), made(b"itai", b"PLACE-TIME")].concat();
    let file = |needs| {
        heic(
            &[(b"hvc1", vec![(0, 50)])],
            &properties,
            needs,
            b"mdat",
            &[7; 50],
        )
    };
    let (out, cleaning) = cleaned(&file(&[0x81, 0x02]));
    assert_eq!(cleaning, Cleaning::Cleaned);
    assert!(!holds(&out, b"PLACE-TIME") && !holds(&out, b"itai"));
    let needed = file(&[0x81, 0x82]);
    assert_eq!(cleaned(&needed), (needed, LEFT));
}

/// Items may name the same bytes over and over: such a file is not written over and over.
#[test]
fn items_that_share_their_bytes_do_not_multiply_the_work() {
    let file = overlapping(1_000);
    assert_eq!(cleaned(&file), (file, LEFT));
}

/// A HEIC picture with `len` bytes of data and an EXIF item of 65,535 parts, each of which is all of it.
fn overlapping(len: u32) -> Vec<u8> {
    let parts = vec![(0, len); 65_535];
    heic(
        &[(b"Exif", parts)],
        &[],
        &[],
        b"mdat",
        &vec![7; len as usize],
    )
}

/// Two of what there is one of, a RAW photo, and a locked film's coding: not known here, so not `Cleaned`.
#[test]
fn in_doubt_a_film_is_not_cleaned() {
    let film = FILES[8].1;
    let with = |from: &[u8; 4], to: &[u8; 4]| {
        let at = film.windows(4).position(|w| w == from).unwrap();
        let mut film = film.to_vec();
        film[at..at + 4].copy_from_slice(to);
        film
    };
    for file in [
        with(b"edts", b"tkhd"),
        with(b"vmhd", b"stbl"),
        with(b"isom", b"crx "),
    ] {
        assert_eq!(cleaned(&file), (file, LEFT));
    }
    for file in [with(b"pasp", b"sinf"), with(b"avcC", b"sinf")] {
        assert_eq!(cleaned(&file).1, LEFT);
    }
}

/// The same pixels, the same frames, the direction and the colour profile.
#[test]
fn the_picture_stays_as_it_was() {
    use image::ImageDecoder;
    let seen = |file: &[u8]| {
        let mut decoder = image::ImageReader::new(std::io::Cursor::new(file))
            .with_guessed_format()
            .unwrap()
            .into_decoder()
            .unwrap();
        let direction = decoder.orientation().unwrap();
        let profile = decoder.icc_profile().unwrap().unwrap_or_default();
        let picture = image::DynamicImage::from_decoder(decoder)
            .unwrap()
            .into_rgba8();
        (
            picture.into_raw(),
            direction,
            profile,
            super::super::decoded_size(file),
        )
    };
    for (name, file) in &FILES[..6] {
        let (before, after) = (seen(file), seen(&cleaned(file).0));
        assert!(
            (&before.0, before.1, before.3) == (&after.0, after.1, after.3),
            "{name}"
        );
        // The colour profile keeps its length and its numbers, and says no more whose screen it is of.
        assert_eq!(before.2.len(), after.2.len(), "{name}");
        assert!(numbers(&before.2) == numbers(&after.2), "{name}");
        assert_eq!(said(&after.2), Vec::<String>::new(), "{name}");
        let turned = matches!(
            *name,
            "photo.jpg" | "still.png" | "moving.png" | "still.webp"
        );
        assert_eq!(
            after.1 == image::metadata::Orientation::Rotate90,
            turned,
            "{name}"
        );
        assert!(
            numbers(&after.2).len() == 9 && !said(&before.2).is_empty(),
            "{name} keeps its colours"
        );
    }
    let loops = |file: &[u8]| holds(file, b"NETSCAPE2.0\x03\x01\0\0\0");
    assert!(loops(&cleaned(FILES[5].1).0), "the GIF goes on repeating");
}

/// A camera's own track goes with its samples, and so do subtitles, which a drone writes its places into. Picture and
/// sound stay; a film without either is not known here, and is not emptied.
#[test]
fn a_track_of_places_goes_whole() {
    let (_, file) = FILES[10];
    let kinds = |file: &[u8]| {
        [&b"trak"[..], b"vmhd", b"smhd"].map(|k| file.windows(4).filter(|w| *w == k).count())
    };
    assert_eq!(kinds(file), [4, 1, 1]);
    assert_eq!(kinds(&cleaned(file).0), [2, 1, 1]);
    let mut other = file.to_vec();
    for i in 0..file.len() - 4 {
        if matches!(&file[i..i + 4], b"vide" | b"soun") && file[i - 12..i - 8] == *b"hdlr" {
            other[i..i + 4].copy_from_slice(b"meta");
        }
    }
    assert_ne!(other, file);
    assert_eq!(cleaned(&other), (other, LEFT));
}

/// What cannot be looked through is sent as it is, and says so, and whether it is a picture or a film: by its bytes, which
/// need no name.
#[test]
fn another_kind_is_left_as_it_is() {
    let film = |handler: &[u8; 4], brand: &[u8; 8]| {
        let hdlr = made(b"hdlr", &[&[0; 8][..], handler, &[0; 13]].concat());
        let trak = made(b"trak", &made(b"mdia", &hdlr));
        [made(b"ftyp", brand), made(b"moov", &trak)].concat()
    };
    let matroska = |coding: &[u8]| {
        let len = 0x80 | u8::try_from(coding.len()).unwrap();
        [
            b"\x1a\x45\xdf\xa3\x80\x86",
            &[len][..],
            coding,
            b"\x1f\x43\xb6\x75\x86\x85V_VP9",
        ]
        .concat()
    };
    let stream = |every: usize, from: usize| {
        let mut b = vec![1; every * 6];
        (0..6).for_each(|n| b[from + n * every] = b'G');
        b
    };
    for file in [
        &[0xff, 0xd8, 0xff][..],
        &heic(&[(b"hvc1", vec![(0, 500)])], b"", &[], b"mdat", b"cut"),
        &film(b"vide", b"isom\0\0\0\0"),
        b"\0\0\0\x18ftypcrx \0\0\0\0",
        b"\0\0\0\x08wide\0\x10\0\0mdat",
        b"II*\0\x08\0\0\0",
        b"MM\0*\0\0\0\x08",
        b"II+\0\x08\0\0\0",
        b"IIU\0\x18\0\0\0",
        b"IIRO\x08\0\0\0",
        b"MMOR\0\0\0\x08",
        b"FUJIFILMCCD-RAW 0201",
        b"\xff\x0a\xfa\x1f",
        b"\0\0\0\x0cJXL \x0d\x0a\x87\x0a",
        b"RIFF\0\x10\0\0AVI LIST",
        b"\0\0\x01\xba\x44\0",
        b"\0\0\x01\xb3\x14\0",
        &matroska(b"V_MPEG4/ISO/AVC"),
        &stream(188, 0),
        &stream(192, 4),
    ] {
        assert_eq!(cleaned(file), (file.to_vec(), LEFT));
    }
    for file in [
        &b""[..],
        b"%PDF-1.7 ...",
        b"plain text",
        b"I'm free on Monday",
        b"the wide road",
        b"II",
        b"MMORPG nights, a list",
        b"IIROM",
        b"Good Morning",
        b"BMW, and what it costs",
        b"RIFF\0\x10\0\0WAVEfmt ",
        b"ID3\x04\0\0",
        b"\xff\xfb\x90\x64",
        b"OggS\0\x02",
        &film(b"soun", b"isom\0\0\0\0"),
        b"\0\0\0\x10ftypM4A \0\0\0\0",
        &matroska(b"A_OPUS"),
    ] {
        let (out, cleaning) = cleaned(file);
        assert_eq!(out, file);
        assert_eq!(
            cleaning,
            Cleaning::NotCleaned { picture: false },
            "{file:?}"
        );
    }
}

/// Cut anywhere, a file is cleaned, or it says that it is not.
#[test]
fn a_cut_file_never_passes_for_a_clean_one() {
    for (name, file) in FILES {
        for len in 0..file.len() {
            let (out, cleaning) = cleaned(&file[..len]);
            match cleaning {
                Cleaning::NotCleaned { .. } => assert!(out.len() <= len + 64, "{name} at {len}"),
                _ => assert_eq!(said(&out), Vec::<String>::new(), "{name} at {len}"),
            }
        }
    }
}

/// A file may say anything of its own lengths, places and counts: numbers that hurt are put all over it, and it is
/// cleaned or left alone.
#[test]
fn a_lying_file_ends_nothing() {
    const LIES: [[u8; 4]; 5] = [
        [0; 4],
        [0xff; 4],
        [0x7f, 0xff, 0xff, 0xff],
        [0, 0, 0, 1],
        [1, 0, 0, 0],
    ];
    for (_, file) in FILES {
        let mut file = file.to_vec();
        // A third of the places, each with one of the lies; every place with every one of them has been run by hand.
        for at in (0..file.len() - 4).step_by(3) {
            let before: [u8; 4] = file[at..at + 4].try_into().unwrap();
            file[at..at + 4].copy_from_slice(&LIES[at % LIES.len()]);
            drop(clean(Zeroizing::new(file.clone())));
            file[at..at + 4].copy_from_slice(&before);
        }
    }
}
