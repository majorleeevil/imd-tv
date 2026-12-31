# Testing the video proof

This is a trial, not the app: a made-up channel guide with moving test pictures. It checks that video works on your computer. It takes about ten minutes and installs nothing.

## Before you start
- **If you were given an address** like `http://192.168.1.20:8099`, use that one. (It comes from running `python3 streams.py --host 0.0.0.0` on another computer in the same home.)
- **If not:** install Python 3 and ffmpeg, open a terminal in this folder and run `python3 streams.py` (`python streams.py` on Windows). Leave it running. Your address is `http://127.0.0.1:8099`.

## Open it
- **Windows:** unzip, then open a terminal in that folder. If Windows says "unknown publisher", choose **More info**, then **Run anyway**.
- **Mac (Apple silicon only):** unzip, then try to open the app once. If macOS blocks it, go to System Settings > Privacy & Security and choose **Open Anyway**.
- **Linux:** make the `.AppImage` file executable.

## 1. The automatic test
Use your address in place of `ADDRESS`. Leave the window alone for about a minute.

- Windows: `.\imd-tv-proof.exe --streams ADDRESS --selftest`
- Mac: `"IMD TV Proof.app/Contents/MacOS/imd-tv-proof" --streams ADDRESS --selftest`
- Linux: `./imd-tv-proof-x86_64.AppImage --streams ADDRESS --selftest`

Copy all the text it prints and send it back, whether it says PASSED or not.

## 2. By eye
Run the same command without `--selftest`. Click a channel to play it. **G** shows the guide over the video, **F** is full screen, **Esc** goes back. Answer yes or no:

1. Do you see a moving test picture, the right way up and in natural colours, first in the small preview, then behind the guide (**G**), then full screen (**F**)? It must not be black, and the desktop must not show through.
2. Is the video smooth while you scroll the guide over it with the mouse wheel?
3. Is the picture free of black or torn parts while you resize the window?
4. The same going in and out of full screen?
5. The same after minimising and restoring?
6. If you have a second screen: the same after dragging the window to it?
7. Do sound and picture stay in step?

Also say which computer and graphics card you have. A photo of anything odd helps.
