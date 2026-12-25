# Original silent VP9 test fixtures

Both WebM files are original synthetic moving test patterns generated locally with the already-installed FFmpeg 7.1.6 and libvpx-vp9; no internet content, soundtrack, or user's media. Each is a single 1280×720 / 30 fps VP9 video stream, 15 seconds, no audio. `video-manifest.json` records actual ffprobe verification, lengths and SHA-256. `video_fixture.py` requires these exact bytes, so native Windows playback QA does not need FFmpeg and cannot silently skip video because a tool is absent.

Reproduction recipe (A and horizontal-flipped B; encoder versions may affect bitwise output; **do not** replace pins without verifying the new streams):

```sh
ffmpeg -f lavfi -i 'testsrc=size=1280x720:rate=30' -vf format=yuv420p -t 15 -an -c:v libvpx-vp9 -b:v 350k -maxrate 500k -bufsize 700k -deadline realtime -cpu-used 8 -threads 2 -g 60 video-proof-a.webm
ffmpeg -f lavfi -i 'testsrc=size=1280x720:rate=30' -vf hflip,format=yuv420p -t 15 -an -c:v libvpx-vp9 -b:v 350k -maxrate 500k -bufsize 700k -deadline realtime -cpu-used 8 -threads 2 -g 60 video-proof-b.webm
ffprobe -v error -show_entries stream=codec_name,codec_type,width,height,r_frame_rate:format=duration -of json video-proof-a.webm
```
