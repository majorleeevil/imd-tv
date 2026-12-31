# Stage 1 proof: results

| | Limit | Linux, Wayland | Linux, X11 | Windows | macOS |
|---|---|---|---|---|---|
| Window on screen | 1000 ms | 147 ms | 155 ms | not tested | not tested |
| Memory, guide only (own) | 150 MB | 65 MB | 65 MB | | |
| Memory, guide only (with shared files) | recorded | 165 MB | 142 MB | | |
| Frames drawn in 5 s idle | 2 | 0 | 0 | | |
| Memory, playing (own) | recorded | 240 MB | 251 MB | | |
| Decoder | graphics card | nvdec | nvdec | | |
| Scrolling over video, 95% of frames | 20 ms | 9.2 ms | 8.3 ms | | |
| Worst frame | recorded | 15.7 ms | 10.9 ms | | |
| Pictures shown while scrolling, of 500 | 450 | 498 | 498 | | |
| Dropped pictures | recorded | 0 | 1 | | |
| Memory after 10, 50 channel changes | +20 MB | 271, 275 MB | 309, 314 MB | | |
| Channel change, 95% | recorded | 402 ms | 383 ms | | |
| Most connections at once | 1 | 1 | 1 | | |
| Connections over 15 view changes | 1 | 1 | 1 | | |
| Closes while playing (earlier build) | 2 s | 0.3 s | 0.3 s | | |
| Self-test | | passed | passed | | |

Nobody has looked at the picture by eye yet, on any system. The self-test compares pixels in every view, so it knows a moving picture is there, not that it looks right.

Linux: 31 Dec 2026, CachyOS, KDE, NVIDIA RTX 5070 (driver 620.85.02), mpv 0.42. Local 1080p50 H.264 streams. Another program was working on the same computer.

"Own" memory is what task managers show. The other figure adds files, mostly the graphics driver's, that every program shares; by that one the guide is over 150 MB on Wayland.

Package (built before the review fixes; build it again before giving it to anyone): the AppImage is 100 MB and uses its own mpv. Its self-test passed too (Wayland: window 179 ms, guide 92 MB own, 3 dropped pictures). It runs on systems as new as the one it was built on, or newer.

Not tested: Intel and AMD graphics, more than one screen, screens of different scaling, HDR, real provider streams.

## Found on the way
- mpv drops the video of anything opened before the window has drawn. The app holds the first address until then.
- mpv's drawing loads NVIDIA's CUDA (about 100 MB). It now starts with the first channel: the window appears in 137 ms, not 622.
- On Wayland a program can't restore its own minimised window; restoring was checked on X11.
- Memory grew with every channel change on Linux (365 to 477 MB over 94) because glibc keeps a separate store for each of mpv's threads. With two stores it stays flat, and playing takes about 200 MB less over a long session. The real app needs the same call.
- The proof talks to mpv on the drawing thread, so a stuck stream can hold up the window. The real player must use its own thread for that.
