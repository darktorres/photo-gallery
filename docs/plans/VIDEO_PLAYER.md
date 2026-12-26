# The video player

> Record: content as of commit `26a39a84`, 2026-12-25.

Videos will be played by the app's own player on its own FFmpeg. RM42 of the [roadmap](../ROADMAP.md) decides that and the order: first a test with decoding in a helper process, then the player after stage 5. This plan has what the player must do, its design, and what is known from the trials.

## Status

| Step | What | When | State |
|---|---|---|---|
| Test | Decoding in a helper process, with the pictures crossing to the app without stutter | After stage 1's helpers, before stage 5's design is finished | Not begun |
| 1 | Picture without sound: one graphics device, choosing the decoder, falling back | After stage 5 | Tried in a program of its own |
| 2 | Sound and the clock, seek, step, loop | After stage 5 | Tried in part |
| 3 | Animations on the same item, Qt Multimedia removed | After stage 5 | Not begun |
| 4 | Dolby Vision without a usable base layer | Last | Not begun |

**Today** Qt Multimedia plays videos. On this computer's graphics card, which has no AV1, it would show no picture for AV1 and no error, so the app turns hardware decoding off for all codecs there (`crates/desktop-media/cpp/gpu_device.cpp`). Animations have a player of their own (`crates/desktop-media/src/animation.rs`), since FFmpeg can't loop an animated WebP.

## What it must do

- Play the local files of RM25's list. Choose for each file between the graphics card and the processor, and change to the processor when the card fails.
- Start by itself with sound, loop without a gap, pause, seek exactly, step by frames in both directions, mute, volume (J, L, K, + and −; comma and full stop are kept for frames).
- Turn the picture as the file says and as the user turned it. Fit, 1:1, zoom and loupe.
- Draw inside the window's scene, so that controls lie on top.
- Right colours: BT.601, 709 and 2020, limited and full range, 8 and 10 bits. HDR is shown as SDR. HDR output isn't planned, since it would change the whole window.
- Open quickly while stepping through a folder. The neighbours are opened up to their first picture.

## The test (RM42)

The helper decodes, on the processor and, if its rights allow it, on the graphics card. The pictures reach the app by shared memory or a shared texture. It holds if 1080p at 60 and 2160p at 30 pictures a second keep the pace that the trial had in one process: half of the changes of picture at 16.7 ms, 99% within 18 ms. If the card can't be used with the helper's rights, the processor decodes there.

What crosses the border, who keeps the clock and who opens the file is written in stage 5's design.

## Design

**One graphics device** for Qt and the decoder, made at the start with video support, and given to Qt before the window shows. That half is built.

- It gets protection for several threads (`SetMultithreadProtected`), which neither Qt nor FFmpeg turns on for a device they are given. FFmpeg's lock is the same one.
- Only Qt's drawing thread sets drawing state. `av_hwframe_transfer_data` is never called on it: it can return without letting go of the lock, which would stop Qt.
- After a lost device a new one is made in `sceneGraphInvalidated`, and the decoders are built anew. A device that stays set would be tried by Qt for ever.

**Drawing** is a `QQuickRhiItem` in C++. Own D3D11 calls go between `beginExternal` and `endExternal`. Without a real window it draws nothing.

- Each decoded picture is copied once into a ring of 3 textures, since the decoder uses its own again. A place in the ring is written only when it is neither shown nor waiting, and Qt has swapped since it was last drawn. A screenshot draws without a swap.
- Shaders are baked at build time (`qsb --hlsl 50 -c`, from Qt's Shader Tools of the same version). Without `fxc` the tool still ends with 0 and stores the source, so the result is checked with `qsb -d`.

**Choosing the decoder:** by name, never by codec number. A table of codec, profile, bits and chroma is checked once against the device, and the size for each file. VP8 is always on the processor. After 3 errors in a row, or no picture for a while, the file is opened again on the processor at the key frame before the place reached.

**Threads:** reading, picture, sound, with limited queues: 4 seconds or 32 MB of packets, 3 pictures, 9 pieces of sound. Every packet carries the number of its session, so that old ones are dropped after a seek. Decoding at full speed, as during a seek or for a neighbour, slows the window to 20 to 40 pictures a second, so it is held back.

**The clock** is the sound's where there is sound, else a steady one, which is the common case: 1,080 of 1,712 videos tried have none.

- What is heard now is the time of the sample that `IAudioClock::GetPosition` names, carried on by its own timestamp. The system's delay is in it already and is not subtracted again.
- A picture is chosen for the time at which it will be on the screen, not for now. Late ones are dropped.
- Accepted on wired outputs: sound at most 15 ms early and 45 ms late on average.

**Sound** by WASAPI, shared, in the device's own format (`AUTOCONVERTPCM`, `SRC_DEFAULT_QUALITY`), on a thread of the class "Audio". Mute is a volume of 0, so the clock goes on. When the device changes or goes, everything for sound is built anew after about 250 ms, and the picture goes on meanwhile.

**Orientation:** the file's matrix (`codecpar->coded_side_data`) and the user's turn become one of the 8 orientations, applied in the shader (`matrix_orientation` in `crates/video/src/lib.rs`).

**Colour,** each step with a test of its own (output SDR BT.709, 1.0 is 203 nits):

1. Matrix and range from the file's tags. Without tags: BT.709 if the width is at least 1280 or the height above 576, else BT.601; limited range. The import uses 720 lines today and takes the same rule.
2. Straight light, by the tag for the curve and not by the number of bits: three of the videos tried are HLG in 8 bits. HLG gets its curve for 1,000 nits.
3. For PQ and HLG above 203 nits: the curve of BT.2408 annex 5 on the largest of the three colours, without lifting black. The peak comes from the mastering data, then MaxCLL, then 1,000, held between 100 and 10,000.
4. BT.2020 to BT.709, also for videos that aren't HDR. Colours outside are drawn towards grey, then divided by the largest.
5. Back to the curve of the screen (1/2.4), in 10 bits or with noise to 8.

Dolby Vision profiles 8 and 10 with a base layer play as that layer. Profile 5 and AV1's 10.0 need the reshaping data that FFmpeg gives with each picture, about 300 to 500 lines, written from FFmpeg's header and not from libplacebo.

**Size,** estimated: 6,000 to 9,000 lines of Rust, 600 to 1,000 of C++, 250 to 400 of shaders. FFmpeg is bound by the code in `crates/video/src/ffi`.

## What the trials showed

Programs outside the repository (`D:\PhotoGallery\dev\spikes\player-spikes`), Qt 6.12, RTX 2060, 2026-11-26. All decoded in the player's own process.

- H.264, HEVC in 8 and 10 bits and VP9 decoded on the card, AV1 on the processor, in one session on one device, without a message of the debug layer.
- 1080p at 60 and 2160p at 30: 16.67 ms between pictures, 99% within 17 to 18 ms, as on the processor.
- Falling back after three forced errors took 117 ms, without a lost picture.
- Seek 6 to 627 ms with 4.2 s between key frames; a step 2 to 10 ms; the loop had no gap.
- The sound's offset stays constant in a run. The converter's own delay can't be seen.
- All 60 made-up files played but one without an index, which is refused cleanly. All 1,712 videos of a collection decoded: 837 H.264 and 748 VP9 on the card, 127 VP8 on the processor.
- Colours within 3 levels of FFmpeg's own conversion. HDR wasn't converted.
- Qt's kit has an `avcodec` file of the same name, without AV1. If it comes first in the search, it is loaded unnoticed. Ours must lie beside the program.

**Not tried:** a reset of the graphics driver (`dxcap -forcetdr`), the offset of sound as filmed from the screen, a change of the system's sound device, HDR.

## The yardstick

mpv plays the same files, and picture, colours and the timing of sound are compared. In the trial libmpv with its new renderer showed HDR10 and Dolby Vision profile 5 as mpv itself does. It was the other candidate for the player. It would bring 23 libraries of its own, a second FFmpeg or a build of its own, and settings in place of control; its shaders stop the window for up to 270 ms the first time.

**Bugs in Qt's player** that ours must not copy: HDR10 far too dark, HLG without its curve, 10-bit pictures from the processor and BT.2020 without conversion, full-range BT.601 with wrong numbers.

## Test media

`tools/gen_player_media.sh OUT_DIR` makes 65 files (38 MB) with FFmpeg and checks them: codecs, HDR, colour tags, all 8 orientations, sound with up to 8 channels, containers, cut files, changing frame rates, a late start.

- `-color_primaries` and `-color_trc` do nothing in FFmpeg 9.0, so the script sets them with `setparams`. HDR data gets into the container only when the source has it, so one master is made first.
- Turning is an option of the input, with `-c copy`.
- Dolby Vision 8.1, 8.4 and 10 need `dovi_tool`. Profile 5 can't be made; Jellyfin has test videos of it (CC BY-SA 4.0).

## Licences

Facts for the legal review before a first release (RM41); no legal advice. Nothing checks them until then (`deny.toml`).

- The repository is public and has no licence.
- The pinned FFmpeg is a GPLv3 build. A package with it is GPLv3 as a whole; the app's own files may have any licence that fits. The source of FFmpeg and of about 80 libraries in it must be offered, with their texts. BtbN's `download.sh` fetches them.
- An LGPL build keeps all decoders and loses the GPL encoders. The app needs none; a test and `tools/make_test_video.py` use x264.
- Qt is under LGPLv3: its source or an offer, replaceable libraries, notices. Its kit lists its parts (`sbom`). The notices are written from what is really copied.
- Dolby holds patents on reshaping. mpv, FFmpeg and libplacebo ship it openly.
- The app will show the notices in an "About" window.
