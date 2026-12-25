# Original silent VP9 test fixtures

Both WebM files are original synthetic moving test patterns generated locally with the already-installed FFmpeg 7.1.6 and libvpx-vp9; no internet content, soundtrack, or user's media. Each is a single 1280×720 / 30 fps VP9 video stream, 15 seconds, no audio. `video-manifest.json` records actual ffprobe verification, lengths and SHA-256. `video_fixture.py` requires these exact bytes, so native Windows playback QA does not need FFmpeg and cannot silently skip video because a tool is absent.

Reproduction recipe (A and horizontal-flipped B; encoder versions may affect bitwise output; **do not** replace pins without verifying the new streams):

```sh
ffmpeg -f lavfi -i 'testsrc=size=1280x720:rate=30' -vf format=yuv420p -t 15 -an -c:v libvpx-vp9 -b:v 350k -maxrate 500k -bufsize 700k -deadline realtime -cpu-used 8 -threads 2 -g 60 video-proof-a.webm
ffmpeg -f lavfi -i 'testsrc=size=1280x720:rate=30' -vf hflip,format=yuv420p -t 15 -an -c:v libvpx-vp9 -b:v 350k -maxrate 500k -bufsize 700k -deadline realtime -cpu-used 8 -threads 2 -g 60 video-proof-b.webm
ffprobe -v error -show_entries stream=codec_name,codec_type,width,height,r_frame_rate:format=duration -of json video-proof-a.webm
```

## Additional mandatory matrix (beta.6)

`video-matrix-{vp9,av1}-{1080p,2160p}.webm` are **deliberately low-complexity original** moving geometric fixtures, 182,297 bytes total. They contain only one 8-bit 4:2:0 video stream each, 450 actual frames, 30 fps, 15 seconds, no audio. `video-matrix-manifest.json` records actual FFmpeg 7.1.6 `ffprobe -count_frames` metadata, file bytes/SHA-256 and three distinct MD5s of decoded frames 0, 30, and 300 (frame identity, not security hashes). The runtime verifies exact SHA-256 pins; no CI download/transcode or external media.

Reproduce using the installed official FFmpeg build (versions and encoder scheduling can change bytes, **never replace pins without new verification**):

```sh
for dim in 1920x1080 3840x2160; do
  tag=1080p; [ "$dim" != 3840x2160 ] || tag=2160p
  for codec in vp9 av1; do
    if [ "$codec" = vp9 ]; then
      set -- libvpx-vp9 -deadline realtime -cpu-used 8 -row-mt 1
    else
      set -- libaom-av1 -usage realtime -cpu-used 8 -row-mt 1
    fi
    ffmpeg -f lavfi -i "color=c=0x143044:s=$dim:r=30:d=15[bg];color=c=0xFFD640:s=256x144:r=30:d=15[tile];[bg][tile]overlay=x='mod(t*60,main_w-overlay_w)':y='main_h/2-overlay_h/2':eval=frame:shortest=1" \
      -t 15 -an -pix_fmt yuv420p -c:v "$@" -threads 4 -tile-columns 2 \
      -g 150 -crf 38 -b:v 35k -lag-in-frames 0 "video-matrix-$codec-$tag.webm"
  done
done
ffprobe -v error -count_frames -show_entries stream=codec_name,codec_type,width,height,pix_fmt,r_frame_rate,nb_read_frames:format=duration -of json video-matrix-vp9-1080p.webm
ffmpeg -v error -i video-matrix-vp9-1080p.webm -vf 'select=eq(n\,0)+eq(n\,30)+eq(n\,300)' -fps_mode vfr -frames:v 3 -an -f framemd5 -
```

This matrix loops only its own synthetic video to keep testing later genuine tab returns. No injection into normal websites, permission/codec/GPU changes or autoplay overrides. Intrinsic 2160p decode/frame callbacks do **not** establish physical 4K monitor output, complex streaming video throughput, hardware decode, or YouTube performance. H.264 is not asserted absent direct proof of support and licensing for the pinned official CEF runtime; no codec injection.
