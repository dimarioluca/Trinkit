<div align="center">

<img src="docs/images/logo.png" alt="Trinkit logo" width="144">

# Trinkit

**A Game Boy emulator, with a beautiful pixel-art launcher.**

![Rust 1.92+](https://img.shields.io/badge/Rust-1.92%2B-9a4f50)
![Platforms: Windows, Linux and macOS](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-5d6872)
[![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-3f6e4c)](LICENSE)

<img src="docs/images/launcher.gif" alt="The launcher: choosing a game, inserting the cartridge and zooming into the Game Boy screen" width="672">

</div>

Trinkit runs games made for the original Game Boy (DMG) on your computer. You pick a folder with your ROMs, choose a game from the launcher, and play with the keyboard or a gamepad.

> [!IMPORTANT]
> **No games are included.** This repository contains no ROMs, no boot ROMs, no game covers and no other copyrighted game material. The emulator is meant only for games you have obtained legally: copies you dumped yourself from cartridges you own, or homebrew ROMs shared by their authors.

### Download

Get the latest version from the [Releases page](https://github.com/dimarioluca/Trinkit/releases/latest).

| System | File |
|---|---|
| Windows (64-bit) | `trinkit-windows-x86_64.zip` |
| Linux (64-bit) | `trinkit-linux-x86_64.tar.gz` |
| macOS (Apple Silicon) | `trinkit-macos-arm64.tar.gz` |

Extract the archive and run `trinkit.exe` on Windows, or `./trinkit` from a terminal on Linux and macOS.

### Supported cartridges

| Cartridge |
|---|
| ROM only |
| MBC1 |
| MBC2 |
| MBC3 |
| MBC5 |

### Not available

- **Game audio.** Games are silent for now. I may add it in the future, if I have the time to implement it.
- **Game Boy Color.** Color games that also work on the original Game Boy run in shades of grey. Color-only games do not work.
- **Other cartridge chips,** such as MBC6, MBC7, HuC1, HuC3 and the Game Boy Camera.
- **Link cable.**
- **MBC3 clock saving.** The in-game clock restarts from zero every time you open the game.

## Using the app

The app is developed and tested on Windows and Linux. The macOS build is untested and unsigned: macOS blocks it the first time, and you can allow it in **System Settings → Privacy & Security**.

1. **Open Trinkit.**
2. **Choose your ROM folder** by pressing `Tab`. The launcher lists the `.gb` and `.gbc` files in that folder. It does not look inside subfolders or zip files.
3. **Decide about game covers.** The first time, the app asks whether it may download them. You can change your mind at any time with `C`.
4. **Pick a game** with `◄` and `►`, then press `Enter` to play. Press `Enter` again to skip the animation.
5. **Close the game window when you are done.** This is when your progress is written to the `.sav` file, so remember to save in the game first.

The launcher closes when a game starts. To play something else, open the app again.

<div align="center">
<img src="docs/images/emulator.png" alt="The dmg-acid2 test ROM running in the emulator" width="400">
<br>
<sub>The <a href="https://github.com/mattcurrie/dmg-acid2">dmg-acid2</a> test ROM by Matt Currie, running in the emulator.</sub>
</div>

### Game controls

| Game Boy | Keyboard | Gamepad (Xbox layout) |
|---|---|---|
| D-pad | Arrow keys or `W` `A` `S` `D` | D-pad or left stick |
| A | `Z` or `J` | A or Y |
| B | `X` or `K` | B or X |
| Start | `Enter` or `Space` | Menu |
| Select | `Shift` or `Backspace` | View |
| Fullscreen | `F11` | – |

### Game covers and your data

Covers and screenshots are never part of this repository. If you allow it, the app downloads them from the [libretro-thumbnails](https://github.com/libretro-thumbnails/libretro-thumbnails) project and keeps them only on your computer. To do this, it sends the names of the games you browse to GitHub. If you say no, the launcher shows a plain label with the title of the game.

On Windows, the app keeps its files here:

| What | Where |
|---|---|
| Settings | `%APPDATA%\Trinkit\config\settings.json` |
| Downloaded covers | `%LOCALAPPDATA%\Trinkit\cache` |
| Game saves | Next to each ROM |

On Linux, settings are in `~/.config/trinkit` and covers in `~/.cache/trinkit`. On macOS, they are in `~/Library/Application Support/Trinkit` and `~/Library/Caches/Trinkit`.

### Starting a game from the command line

You can skip the launcher and open a ROM directly. `--fullscreen` is optional.

```sh
trinkit.exe --emulator "C:\path\to\game.gb" --fullscreen
```

## Use of AI

I used AI tools to build this project, and I want to be clear about how.

- **The emulator** was written with Gemini Flash 3.8, but it was not simply "vibe coded". I used the model to help me understand how the Game Boy works and to write repetitive code faster.
- **The launcher** was made mostly by Claude Opus 5.6, which wrote most of the interface, the sounds and most of the logic behind them. The sprites and the logo are mine: I drew them myself (not the loading bar).
- **Review and fixes:** Opus 5.6 also reviewed the emulator code and helped me fix some minor bugs.

## Credits

- [Slint](https://slint.dev), [pixels](https://github.com/parasyte/pixels), [winit](https://github.com/rust-windowing/winit), [gilrs](https://gitlab.com/gilrs-project/gilrs) and [rodio](https://github.com/RustAudio/rodio), the main libraries behind the app.
- [Public Pixel](https://ggbot.net) by GGBotNet, the font of the launcher (CC0).
- The [Libretro](https://www.libretro.com) project, for the game database and the covers.
- Blargg, Matt Currie and the authors of the Mooneye Test Suite, for their test ROMs.

## License

Trinkit is released under the [GNU General Public License v3.0](LICENSE).

Game Boy and Nintendo are trademarks of Nintendo. This project is not affiliated with, sponsored by or endorsed by Nintendo.
