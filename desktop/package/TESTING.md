# Testing IMD TV on your computer

It takes about fifteen minutes.

## Open it
- **Windows:** open `IMD-TV-Setup.exe`; IMD TV is then in the Start menu, and under Installed apps to take it off again. Or, to install nothing, unzip `IMD-TV-windows.zip` and open `imd-tv.exe`. If Windows says "unknown publisher", choose **More info**, then **Run anyway**.
- **Mac (Apple silicon, macOS 15 or newer):** unzip it and try to open the app once. If macOS blocks it, go to System Settings > Privacy & Security and choose **Open Anyway**.
- **Linux (Ubuntu 24.04, Mint 22, Debian 13, Fedora 40, or anything newer):** open the package for your system: `.deb` for Ubuntu, Mint, Debian, Pop!_OS; `.rpm` for Fedora, openSUSE; `.pkg.tar.zst` for Arch, CachyOS, Manjaro (`sudo pacman -U` and its name). Or, to install nothing, make the `.AppImage` file executable and open it.

## 1. The automatic test
It uses its own made-up playlist and no internet. In a terminal in that folder:

- Windows: `.\imd-tv.exe --selftest`
- Mac: `"IMD TV.app/Contents/MacOS/imd-tv" --selftest`
- Linux: `imd-tv --selftest`, or `./IMD-TV-x86_64.AppImage --selftest`

Leave the window alone for about a minute. A message then says PASSED or FAILED and where the full result is. Please send that file back either way.

## 2. With a playlist
Open it normally and add a playlist. Answer yes or no:

1. Does a channel play, in the small picture and in full screen (**Enter** or a double click)? Natural colours, no black, and no desktop showing through?
2. Is it smooth while you scroll the guide with the mouse wheel?
3. Is the picture free of black or torn parts while you resize the window, go in and out of full screen (**F**), minimise and restore?
4. If you have a second screen: the same after dragging the window to it?
5. Do sound and picture stay in step?
6. Films and series: do they play, and carry on from where you left them?
7. Close it and open it again: is the playlist still there without asking for the password?
8. Does your computer sleep or show its screen saver while a channel plays? It shouldn't.

Useful keys: arrows, Enter, Esc; **G** guide over the picture, **C** sound and subtitles, **M** mute, **Ctrl+F** search, **Ctrl+,** settings, numbers for channels. Right-click a channel or category for more.

Also say which computer and graphics card you have. A photo of anything odd helps.
