#!/usr/bin/env python3
"""Offline Swift host checks and locally generated image fixtures. No Apple SDK or account is used."""
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import zlib

ios = Path(__file__).resolve().parent.parent
compiler = os.environ.get("SWIFTC", "swiftc")
with tempfile.TemporaryDirectory(prefix=".file-privacy-", dir=ios / "HostTests") as temporary:
    work = Path(temporary)
    media = (ios / "Pigeon/Media.swift").read_text()
    sheets = (ios / "Pigeon/Sheets.swift").read_text()
    section = sheets[sheets.index("struct SendFiles:"):sheets.index("// MARK: Forwarding")]
    assert 'Label(FilePrivacy.warning' in section and 'Text(FilePrivacy.disclosure)' in section
    assert 'if originalFiles {' in section
    assert 'asFiles || files.contains { !pictured($0) || FileType.mime($0) == "image/gif" }' in section
    assert section.index('Label(FilePrivacy.warning') < section.index('Button("Send", action: send)')
    assert 'static let plainMost = 25_000_000, sealedMost = 100_000_000' in media
    start = media.index("    @MainActor static func file(_ source:")
    method = media[start:media.index("\n}", start)]
    production = work / "ProductionMaker.swift"
    production.write_text("import Foundation\nextension Maker {\n" + method + "\n}\n")
    sources = []
    for file in sorted((ios / "Pigeon").glob("FilePrivacy*.swift")):
        snapshot = work / file.name
        snapshot.write_bytes(file.read_bytes())
        sources.append(str(snapshot))
    binary = work / "tests"
    subprocess.run([compiler, "-swift-version", "5", "-O", "-strict-concurrency=complete", "-warnings-as-errors",
                    "-module-cache-path", str(work / "modules"), *sources, str(ios / "Pigeon/SoundNote.swift"), str(production),
                    str(ios / "HostTests/FilePrivacyMakerHost.swift"), str(ios / "HostTests/FilePrivacyTests.swift"),
                    "-o", str(binary)], check=True)
    subprocess.run([str(binary)], check=True, cwd=work)
    for flags in [[], ["-D", "DEMO"]]:
        subprocess.run([compiler, "-frontend", "-parse", "-swift-version", "5", *flags, *sources,
                        str(ios / "Pigeon/Media.swift"), str(ios / "Pigeon/Sheets.swift")], check=True)
    print("SendFiles disclosure and production Swift syntax passed (normal and DEMO; no Apple SDK typecheck)", flush=True)

    try:
        from PIL import Image, ImageCms, ImageOps, PngImagePlugin, TiffImagePlugin
    except ImportError:
        print("Pillow unavailable: real synthetic image decoding checks skipped. No package is downloaded.")
    else:
        secret = "PRIVATE-camera-location"
        profile = ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes()
        def picture(frame=0, rgba=False):
            image = Image.new("RGBA" if rgba else "RGB", (16, 12))
            for y in range(12):
                for x in range(16):
                    pixel = ((x * 17 + frame * 41) % 256, (y * 23 + frame * 13) % 256, (x * 5 + y * 9) % 256)
                    image.putpixel((x, y), pixel + ((x * 13 + y * 7) % 256,) if rgba else pixel)
            return image

        def exif(turn):
            metadata = Image.Exif()
            metadata[0x112] = turn
            metadata[0x10f] = secret
            metadata[0x132] = "2020:01:02 03:04:05"
            metadata[0x11a] = TiffImagePlugin.IFDRational(300, 1)
            metadata[0x11b] = TiffImagePlugin.IFDRational(200, 1)
            metadata[0x128] = 2
            metadata[0x8769] = {0xa001: 1, 0xa500: TiffImagePlugin.IFDRational(11, 5), 0x9003: "2020:01:02 03:04:05"}
            metadata[0x8825] = {1: "N", 2: (TiffImagePlugin.IFDRational(12), TiffImagePlugin.IFDRational(34), TiffImagePlugin.IFDRational(56))}
            return metadata

        def chunk(name, payload):
            body = name.encode() + payload
            return struct.pack(">I", len(payload)) + body + struct.pack(">I", zlib.crc32(body))

        def image_payloads(raw, png):
            at = 8 if png else 12
            kept = []
            while at < len(raw):
                length = struct.unpack(">I" if png else "<I", raw[at:at+4] if png else raw[at+4:at+8])[0]
                name = raw[at+4:at+8] if png else raw[at:at+4]
                end = at + (12 + length if png else 8 + length + length % 2)
                if name not in [b"eXIf", b"tEXt", b"zTXt", b"iTXt", b"tIME", b"EXIF"]:
                    kept.append(raw[at:end])
                at = end
            return kept

        def transform(path, expected="cleaned"):
            before = path.read_bytes()
            target = path.with_name(path.stem + "-sent" + path.suffix)
            result = subprocess.run([str(binary), str(path), str(target)], check=True, text=True, capture_output=True)
            assert result.stdout.strip() == expected, (path.name, result.stdout)
            assert path.read_bytes() == before, "input mutated"
            assert target.stat().st_size <= len(before), "attachment grew"
            if expected == "original":
                assert target.read_bytes() == before, "unsupported original altered"
            else:
                raw = target.read_bytes()
                assert secret.encode() not in raw and b"2020:01:02" not in raw, "private metadata remained"
                if path.suffix in [".png", ".webp"]:
                    assert image_payloads(before, path.suffix == ".png") == image_payloads(raw, path.suffix == ".png"), "encoded pixels or rendering/animation chunks changed"
                with Image.open(path) as original, Image.open(target) as cleaned:
                    assert original.size == cleaned.size and original.format == cleaned.format
                    assert original.info.get("icc_profile") == cleaned.info.get("icc_profile")
                    assert original.info.get("dpi") == cleaned.info.get("dpi")
                    source_exif, target_exif = original.getexif(), cleaned.getexif()
                    assert source_exif.get(0x112) == target_exif.get(0x112)
                    for tag in [0x11a, 0x11b, 0x128]:
                        assert source_exif.get(tag) == target_exif.get(tag), (path.name, tag)
                    assert target_exif.get_ifd(0x8769)[0xa001] == 1
                    assert target_exif.get_ifd(0x8769)[0xa500] == TiffImagePlugin.IFDRational(11, 5)
                    assert 0x10f not in target_exif and 0x132 not in target_exif and 0x8825 not in target_exif
                    assert 0x9003 not in target_exif.get_ifd(0x8769)
                    assert getattr(original, "n_frames", 1) == getattr(cleaned, "n_frames", 1)
                    assert original.info.get("loop") == cleaned.info.get("loop")
                    for index in range(getattr(original, "n_frames", 1)):
                        original.seek(index); cleaned.seek(index)
                        assert original.convert("RGBA").tobytes() == cleaned.convert("RGBA").tobytes(), (path.name, index)
                        for key in ["duration", "disposal", "blend"]:
                            assert original.info.get(key) == cleaned.info.get(key), (path.name, key)
                    original.seek(0); cleaned.seek(0)
                    assert ImageOps.exif_transpose(original).size == ImageOps.exif_transpose(cleaned).size
                    assert ImageOps.exif_transpose(original).convert("RGBA").tobytes() == ImageOps.exif_transpose(cleaned).convert("RGBA").tobytes()
            return target

        info = PngImagePlugin.PngInfo()
        info.add_text("Author", secret)
        info.add_text("Location", secret, zip=True)
        info.add_itxt("Description", secret, zip=True)
        for turn in range(1, 9):
            for extension, image, options in [
                ("jpg", picture(), {"quality": 93}),
                ("png", picture(rgba=True), {"pnginfo": info, "dpi": (300, 200)}),
                ("webp", picture(rgba=True), {"lossless": True}),
            ]:
                path = work / f"oriented-{turn}.{extension}"
                image.save(path, exif=exif(turn), icc_profile=profile, **options)
                target = transform(path)
                if extension == "jpg":
                    before, after = path.read_bytes(), target.read_bytes()
                    assert before[before.index(bytes([255, 218])):] == after[after.index(bytes([255, 218])):], "JPEG scan changed"
        print("Synthetic JPEG/PNG/WebP: all eight EXIF rotations/mirrors, pixels, resolution, color hints and ICC match; GPS/camera/dates removed", flush=True)

        for name, image, options in [
            ("progressive.jpg", picture(), {"progressive": True, "quality": 93}),
            ("cmyk.jpg", picture().convert("CMYK"), {}),
            ("grayscale.jpg", picture().convert("L"), {}),
            ("palette.png", picture().quantize(colors=16), {"transparency": 3, "bits": 4}),
            ("sixteen-bit.png", Image.frombytes("I;16", (16, 12), b"".join(struct.pack("<H", (index * 331) % 65536) for index in range(192))), {}),
        ]:
            path = work / name
            image.save(path, exif=exif(7), **options)
            transform(path)
        print("Synthetic progressive/grayscale/CMYK JPEG and palette/transparency/16-bit PNG preserve their encoded and displayed image data", flush=True)

        for extension in ["png", "webp"]:
            path = work / ("animation." + extension)
            frames = [picture(index, rgba=True) for index in range(3)]
            options = {"save_all": True, "append_images": frames[1:], "duration": [90, 150, 230], "loop": 3}
            if extension == "png":
                options.update(pnginfo=info, disposal=[0, 1, 2], blend=[0, 1, 0])
            else:
                options.update(lossless=True)
            frames[0].save(path, exif=exif(6), icc_profile=profile, **options)
            transform(path)
        print("Synthetic APNG/WebP animations: every decoded frame, alpha, timing, loop, disposal/blending and orientation match", flush=True)

        # Real ordinary GIFs remain byte-identical, including frames, comments and loop control.
        gif = work / "original.gif"
        picture().save(gif, save_all=True, append_images=[picture(1)], loop=7, duration=[50, 130], comment=secret.encode())
        transform(gif, "original")
        unknown = work / "unknown.png"
        raw = (work / "oriented-1.png").read_bytes()
        unknown.write_bytes(raw[:33] + chunk("vpAg", secret.encode()) + raw[33:])
        transform(unknown, "original")
        motion = work / "motion.jpg"
        motion.write_bytes((work / "oriented-1.jpg").read_bytes() + b"synthetic second image / video")
        transform(motion, "original")
        xmp = work / "hdr-xmp.jpg"
        payload = b"http://ns.adobe.com/xap/1.0/" + bytes([0]) + b"hdrgm:GainMapMax" + secret.encode()
        raw = (work / "oriented-1.jpg").read_bytes()
        xmp.write_bytes(raw[:2] + bytes([255, 225]) + struct.pack(">H", len(payload) + 2) + payload + raw[2:])
        transform(xmp, "original")
        print("Synthetic GIF, unfamiliar PNG extension, motion-photo trailer and HDR/XMP preserve original bytes and warning", flush=True)
