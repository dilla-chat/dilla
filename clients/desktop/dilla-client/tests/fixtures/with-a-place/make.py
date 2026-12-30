"""Makes the files of this folder: small pictures, films and a sound with a place, a serial number and a time in every
part of the file that can hold one. Run by hand (`python3 make.py`; needs Pillow, ffmpeg and heif-enc); the tests read
what it made."""
import io, os, struct, subprocess, tempfile, zlib
from PIL import Image, ImageCms

SERIAL, PLACE, WHEN = "SERIAL-0815", "+48.8584+002.2945/", "2026:05:04 03:02:01"
W, H = 64, 48


def profile(name="SCREEN-OF-0815"):
    """An sRGB profile as a system makes one for a screen: the screen's name, maker, model and serial number, a date."""
    p = ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes()
    rows = [struct.unpack(">4sII", p[132 + 12 * i:144 + 12 * i]) for i in range(struct.unpack(">I", p[128:132])[0])]
    tags = [(tag, p[at:at + n]) for tag, at, n in rows if tag not in (b"desc", b"cprt")]
    text = name.encode("utf-16-be")
    tags += [(b"desc", b"mluc" + struct.pack(">IIIHHII", 0, 1, 12, 0x656E, 0x5553, len(text), 28) + text),
             (b"cprt", b"text\0\0\0\0PLACE-COPYRIGHT\0"), (b"dmnd", b"desc\0\0\0\0\0\0\0\x0cPLACE-MAKER\0" + b"\0" * 78),
             (b"mmod", b"mmod\0\0\0\0PLCM" + SERIAL.encode()), (b"calt", b"dtim\0\0\0\0" + struct.pack(">6H", *DATE))]
    table, data, at = b"", b"", 132 + 12 * len(tags)
    for tag, entry in tags:
        table += tag + struct.pack(">II", at + len(data), len(entry))
        data += entry + b"\0" * (-len(entry) % 4)
    head = bytearray(p[:128])
    head[:4] = struct.pack(">I", at + len(data))
    head[24:36], head[48:56], head[80:84] = struct.pack(">6H", *DATE), b"PLCMPLMO", b"PLCR"
    head[84:100] = b"PLACE-ID" * 2
    return bytes(head) + struct.pack(">I", len(tags)) + table + data


DATE = (2026, 5, 4, 3, 2, 1)
ICC = profile()


def exif(order=">", turn=6):
    """A TIFF block: direction, maker, camera, time, serial number and GPS."""
    def ifd(at, rows):
        out, extra = struct.pack(order + "H", len(rows)), b""
        data = at + 2 + 12 * len(rows) + 4
        for tag, kind, n, value in rows:
            if len(value) > 4:
                out += struct.pack(order + "HHII", tag, kind, n, data + len(extra))
                extra += value + b"\0" * (len(value) % 2)
            else:
                out += struct.pack(order + "HHI", tag, kind, n) + value.ljust(4, b"\0")
        return out + b"\0\0\0\0" + extra
    text = lambda tag, s: (tag, 2, len(s) + 1, s.encode() + b"\0")
    long = lambda tag, v: (tag, 4, 1, struct.pack(order + "I", v))
    sixty = lambda tag, d, m, s: (tag, 5, 3, struct.pack(order + "6I", d, 1, m, 1, s, 100))
    first = lambda a, b: ifd(8, [(0x0112, 3, 1, struct.pack(order + "H", turn)), text(0x010F, "PLACE-MAKER"),
                                 text(0x0110, "PLACE-CAMERA"), text(0x0132, WHEN), long(0x8769, a), long(0x8825, b)])
    n = 8 + len(first(0, 0))
    more = ifd(n, [text(0x9003, WHEN), text(0xA431, SERIAL)])
    gps = ifd(n + len(more), [text(1, "N"), sixty(2, 48, 51, 3024), text(3, "E"), sixty(4, 2, 17, 4020)])
    return (b"MM\0*" if order == ">" else b"II*\0") + struct.pack(order + "I", 8) + first(n, n + len(more)) + more + gps


XMP = (f'<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><place>{PLACE}</place>'
       f'<serial>{SERIAL}</serial></x:xmpmeta><?xpacket end="w"?>').encode()


def drawn(seed=0):
    return Image.frombytes("RGB", (W, H), bytes((x * 3 + seed * 40) % 256 if c == 0 else (y * 5) % 256 if c == 1 else
                                                (x + y) % 256 for y in range(H) for x in range(W) for c in range(3)))


def write(name, data):
    with open(name, "wb") as f:
        f.write(data)


def ffmpeg(name, *args, tail=()):
    subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", *args, "-metadata", f"location={PLACE}",
                    "-metadata", f"com.apple.quicktime.location.ISO6709={PLACE}", "-metadata", f"model={SERIAL}",
                    "-metadata", f"comment={SERIAL} {PLACE}", "-metadata", f"title=PLACE-TITLE",
                    "-metadata", "creation_time=2026-05-04T03:02:01Z", *tail, name], check=True)


def box(kind, data):
    return struct.pack(">I", len(data) + 8) + kind + data


def put_into(name, entry, boxes):
    """Boxes at the end of a track's coding `entry`."""
    into_box(name, [b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stsd", entry], boxes)


def into_box(name, want, boxes):
    """Bytes at the end of a box of a file whose index comes last, so that no place in it moves."""
    data = open(name, "rb").read()
    at, end, holders = 0, len(data), []

    def find(at, end, want, holders):
        while at + 8 <= end:
            n, kind = struct.unpack(">I4s", data[at:at + 8])
            if kind == want[0]:
                if len(want) == 1:
                    return holders + [at], at + n
                found = find(at + {b"stsd": 16, b"fLaC": 36}.get(kind, 8), at + n, want[1:], holders + [at])
                if found:
                    return found
            at += n
        return None

    holders, end = find(0, len(data), want, [])
    new = bytearray(data[:end] + boxes + data[end:])
    for h in holders:
        new[h:h + 4] = struct.pack(">I", struct.unpack(">I", data[h:h + 4])[0] + len(boxes))
    write(name, bytes(new))


film = ["-f", "lavfi", "-i", f"testsrc2=size={W}x{H}:rate=10:duration=0.5", "-f", "lavfi", "-i",
        "sine=frequency=440:duration=0.5"]
coded = ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "32k"]
ffmpeg("film.mp4", *film, *coded)
ffmpeg("film.mov", *film, *coded, "-timecode", "03:02:01:00", tail=["-movflags", "use_metadata_tags"])
put_into("film.mov", b"avc1", box(b"colr", b"prof" + ICC) + box(b"PlAc", SERIAL.encode()))
put_into("film.mov", b"mp4a", box(b"PlAc", SERIAL.encode()))
put_into("film.mp4", b"mp4a", box(b"PlAc", SERIAL.encode()))
ffmpeg("fragments.mp4", *film, *coded, tail=["-movflags", "frag_keyframe+empty_moov"])
# Its index first, and its sound uncompressed: the tables of such a sound count its samples in their own way.
ffmpeg("plain.mov", *film, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-ar", "8000", "-c:a", "pcm_f32le",
       tail=["-movflags", "+faststart"])


def with_a_gap(name):
    """What some dashcams do: a block with the place in the data right after a piece of the sound. The index comes last."""
    data = open(name, "rb").read()
    block = b"freeGPS " + (SERIAL + " " + PLACE).encode() + b"\0" * 20
    index = data.index(b"moov")
    sound = data.index(b"soun", index)
    u32 = lambda at: struct.unpack(">I", data[at:at + 4])[0]
    sizes, chunks, runs = (data.index(k, sound) for k in (b"stsz", b"stco", b"stsc"))
    # The sample size is that of a frame here, or one byte of u-law.
    end = u32(chunks + 12) + u32(sizes + 8) * u32(runs + 16)
    new = bytearray(data)
    at = index
    while (at := data.find(b"stco", at + 1)) > 0:
        for i in range(u32(at + 8)):
            place = u32(at + 12 + 4 * i)
            if place >= end:
                new[at + 12 + 4 * i:at + 16 + 4 * i] = struct.pack(">I", place + len(block))
    box_at = data.index(b"mdat") - 4
    new[box_at:box_at + 4] = struct.pack(">I", u32(box_at) + len(block))
    write(name, bytes(new[:end]) + block + bytes(new[end:]))


ffmpeg("gap.mov", *film, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-ar", "8000", "-c:a", "pcm_s16le")
ffmpeg("gap.mp4", *film, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-ar", "8000", "-c:a", "pcm_s16le")
ffmpeg("gap-ulaw.mov", *film, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-ar", "8000", "-c:a", "pcm_mulaw")
for name in ("gap.mov", "gap.mp4", "gap-ulaw.mov"):
    with_a_gap(name)
ffmpeg("frames.mov", *film, "-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-c:a", "aac", "-b:a", "32k")
ffmpeg("high.mov", "-f", "lavfi", "-i", "sine=frequency=440:duration=0.02", "-ar", "96000", "-c:a", "pcm_s24le")
put_into("high.mov", b"lpcm", box(b"PlAc", SERIAL.encode()))
ffmpeg("flac.mp4", "-f", "lavfi", "-i", "sine=frequency=440:duration=0.1", "-c:a", "flac", "-strict", "-2")


def with_blocks(name):
    """What a FLAC file's own blocks say, behind the one of numbers: a seek table, texts, a cover."""
    data = open(name, "rb").read()
    at = data.index(b"dfLa") + 8
    assert data[at] == 0x80 and data[at + 3] == 34
    write(name, data[:at] + b"\0" + data[at + 1:])
    blocks = [(3, b"\0" * 18), (4, f"PLACE-VENDOR {SERIAL} {PLACE}".encode()), (6, b"PLACE-COVER"), (1, SERIAL.encode())]
    last = len(blocks) - 1
    into_box(name, [b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stsd", b"fLaC", b"dfLa"], b"".join(
        bytes([kind | (0x80 if i == last else 0)]) + struct.pack(">I", len(b))[1:] + b for i, (kind, b) in enumerate(blocks)))


with_blocks("flac.mp4")
ffmpeg("sound.m4a", "-f", "lavfi", "-i", "sine=frequency=440:duration=0.5", "-c:a", "aac", "-b:a", "32k")
with tempfile.TemporaryDirectory() as d:
    srt = os.path.join(d, "a.srt")
    write(srt, f"1\n00:00:00,000 --> 00:00:00,400\n{SERIAL} {PLACE}\n".encode())
    ffmpeg("track.mp4", *film, "-i", srt, "-i", srt, "-map", "0", "-map", "1", "-map", "2", "-map", "3", *coded, "-c:s", "mov_text")
    # The places a camera writes along the film: a track of its own kind, and one of subtitles.
    data = open("track.mp4", "rb").read()
    assert data.count(b"sbtl") == 2
    write("track.mp4", data.replace(b"sbtl", b"meta", 1))
    png = os.path.join(d, "a.png")
    drawn().save(png)
    jpg = os.path.join(d, "a.jpg")
    write(jpg, b"")
    out = io.BytesIO()
    drawn().save(out, "JPEG", quality=90)
    plain = out.getvalue()
    seg = lambda m, b: bytes([0xFF, m]) + struct.pack(">H", len(b) + 2) + b
    jfif = 2 + 2 + struct.unpack(">H", plain[4:6])[0]
    iptc = b"Photoshop 3.0\0" + b"8BIM\x04\x04\0\0" + struct.pack(">I", 5 + len(PLACE)) + b"\x1c\x02\x5a" + \
        struct.pack(">H", len(PLACE)) + PLACE.encode()
    head = (seg(0xE1, b"Exif\0\0" + exif()) + seg(0xE1, b"http://ns.adobe.com/xap/1.0/\0" + XMP)
            + seg(0xE2, b"ICC_PROFILE\0\x02\x02" + ICC[300:]) + seg(0xE2, b"ICC_PROFILE\0\x01\x02" + ICC[:300]) + seg(0xE2, b"MPF\0" + SERIAL.encode()) + seg(0xED, iptc)
            + seg(0xFE, f"{SERIAL} {PLACE}".encode()))
    photo = plain[:jfif] + head + plain[jfif:]
    write("photo.jpg", photo + open("film.mp4", "rb").read())
    write(jpg, photo)
    for name in ("picture.heic", "picture.avif"):
        subprocess.run(["heif-enc", "-q", "60", *(["-A"] if name.endswith("avif") else []), jpg, "-o", name], check=True,
                       stdout=subprocess.DEVNULL)


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


said = (chunk(b"eXIf", exif("<")) + chunk(b"tEXt", b"Comment\0" + PLACE.encode())
        + chunk(b"zTXt", b"Serial\0\0" + zlib.compress(SERIAL.encode())) + chunk(b"iTXt", b"XML:com.adobe.xmp\0\0\0\0\0" + XMP)
        + chunk(b"tIME", struct.pack(">HBBBBB", 2026, 5, 4, 3, 2, 1)) + chunk(b"plAc", SERIAL.encode()))
for name, more in (("still.png", {}), ("moving.png", {"save_all": True, "append_images": [drawn(1), drawn(2)],
                                                      "duration": 100})):
    out = io.BytesIO()
    drawn().save(out, "PNG", icc_profile=ICC, **more)
    data = out.getvalue()
    write(name, data[:33] + said + data[33:] + f"{SERIAL} {PLACE}".encode())
drawn().save("still.webp", quality=80, icc_profile=ICC, exif=b"Exif\0\0" + exif(), xmp=XMP)
drawn().save("moving.webp", quality=80, icc_profile=ICC, exif=b"Exif\0\0" + exif(turn=1), xmp=XMP, save_all=True,
             append_images=[drawn(1), drawn(2)], duration=100, loop=0)
out = io.BytesIO()
drawn().save(out, "GIF", save_all=True, append_images=[drawn(1), drawn(2)], duration=100, loop=0,
             comment=f"{SERIAL} {PLACE}".encode())
data = out.getvalue()
assert data[-1:] == b";"
first = 13 + (3 << ((data[10] & 7) + 1) if data[10] & 0x80 else 0)
pieces = b"".join(bytes([len(ICC[i:i + 255])]) + ICC[i:i + 255] for i in range(0, len(ICC), 255))
data = data[:first] + b"\x21\xff\x0bICCRGBG1012" + pieces + b"\0" + data[first:]
trailer = b"\x01" + bytes(range(255, -1, -1)) + b"\0"
write("moving.gif", data[:-1] + b"\x21\xff\x0bXMP DataXMP" + XMP + trailer + b";" + PLACE.encode())
