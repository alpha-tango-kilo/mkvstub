# Attachment stubs

mkvstub attachments carry no user data, only a name and a content type.
These 1×1 images are the stub content for the four image types ffmpeg
decodes. They're embedded with `include_bytes!` by
[`src/attachments.rs`](../../src/attachments.rs).

## Why real images are needed

Every attachment needs some content: ffmpeg ("incomplete attachment") and
mkvmerge both ignore empty ones. For most content types a single zero byte is
enough, because nothing tries to read it.

ffmpeg treats four content types differently: `image/gif`, `image/jpeg`,
`image/png` and `image/tiff`, its `ff_mkv_image_mime_tags` table, matched by
prefix. It turns those attachments into cover-art video streams
(`attached_pic`) and decodes them, whatever the file name. A one-byte stub
then fails, e.g. "Invalid PNG signature" and "Could not find codec
parameters … unspecified size". So those four types get a valid image.

## Why they're precomputed

A decision made when adding them: four tiny fixed files are simpler than
four image-encoder dependencies (png, gif, jpeg-encoder, tiff) or
hand-written encoders. Being fixed bytes, they also keep output
deterministic. Each was made once, checked to decode cleanly with ffmpeg in
strict mode (`ffmpeg -err_detect explode -xerror -i FILE -f null -`), and
committed.

## How each was made

| File | Size | Made with |
|---|---|---|
| `stub.png` | 67 B | `magick -size 1x1 xc:black -strip -define png:color-type=0 -define png:bit-depth=1 -define png:exclude-chunks=all PNG:stub.png` |
| `stub.gif` | 43 B | `magick -size 1x1 xc:black -strip -colors 2 GIF:stub.gif` |
| `stub.jpg` | 159 B | `magick -size 1x1 xc:black -strip -colorspace Gray -quality 1 -sampling-factor 1x1 JPEG:stub.jpg` |
| `stub.tif` | 100 B | Written by hand (below) |

`stub.tif` couldn't come from a tool. In strict mode, ffmpeg's TIFF decoder
rejects tags it doesn't handle. ImageMagick always writes Orientation (274),
and even ffmpeg's own TIFF encoder writes ResolutionUnit (296). The file is
laid out as:

- a little-endian header, `II*\0`, pointing at the directory at offset 10;
- one byte of pixel data at offset 8, plus a pad byte so the directory
  starts on an even offset;
- a directory of seven entries: ImageWidth 1, ImageLength 1,
  BitsPerSample 1, Compression 1 (none), PhotometricInterpretation 1
  (BlackIsZero), StripOffsets 8 and StripByteCounts 1;
- a zero next-directory offset.
