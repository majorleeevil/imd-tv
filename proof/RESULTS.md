# Stage 1 proof: results

| | Limit | Linux, Wayland | Linux, X11 | Windows | macOS |
|---|---|---|---|---|---|
| Window on screen | 1000 ms | 137 ms | 178 ms | not tested | not tested |
| Memory, guide only (own) | 150 MB | 65 MB | 65 MB | | |
| Memory, guide only (with shared files) | recorded | 165 MB | 143 MB | | |
| Frames drawn in 5 s idle | 2 | 0 | 0 | | |
| Memory, playing (own) | recorded | 251 MB | 257 MB | | |
| Decoder | graphics card | nvdec | nvdec | | |
| Scrolling over video, 95% of frames | 20 ms | 12.9 ms | 8.4 ms | | |
| Worst frame | recorded | 23.9 ms | 16.0 ms | | |
| Dropped pictures | recorded | 0 | 0 | | |
| Memory after 10, 50 channel changes | +20 MB | 367, 379 MB | 435, 437 MB | | |
| Channel change, 95% | recorded | 171 ms | 151 ms | | |
| Most connections at once | 1 | 1 | 1 | | |
| Connections over 15 view changes | 1 | 1 | 1 | | |
| Closes while playing | 2 s | 0.3 s | 0.3 s | | |
| Self-test | | passed | passed | | |

Linux: 31 Dec 2026, CachyOS, KDE, NVIDIA RTX 5070 (driver 620.85.02), mpv 0.42. Local 1080p50 H.264 streams. Another program was working on the same computer.

"Own" memory is what task managers show. The other figure adds files, mostly the graphics driver's, that every program shares; by that one the guide is over 150 MB on Wayland.

Package: the AppImage is 100 MB and uses its own mpv. Its self-test passed too (Wayland: window 179 ms, guide 92 MB own, 3 dropped pictures). It runs on systems as new as the one it was built on, or newer.

Not tested: Intel and AMD graphics, more than one screen, screens of different scaling, HDR, real provider streams.

## Found on the way
- mpv drops the video of anything opened before the window has drawn. The app holds the first address until then.
- mpv's drawing loads NVIDIA's CUDA (about 100 MB). It now starts with the first channel: the window appears in 137 ms, not 622.
- On Wayland a program can't restore its own minimised window; restoring was checked on X11.
