<h1 align="center">QUANT</h1>
<p align="center">Record game clips, translate chat and connect your phone.<br><b>106 tools in one app — original Windows app, ported to Linux.</b></p>

> **Linux port:** builds and runs natively on Linux (developed on Arch/Hyprland).
> See [docs/build-linux.md](docs/build-linux.md) for dependencies, limitations and
> `./install-linux.sh`. The interface is unchanged; the backend uses `wf-recorder`,
> `grim`/`slurp`, PipeWire/PulseAudio (`pw-cat`, `pactl`), Tesseract OCR and
> `ffmpeg`. Global shortcuts default to `Ctrl+Alt+Shift+F8/F9/F10` on Linux because
> `Ctrl+Alt+F1..F12` are kernel virtual-terminal switches.

<p align="center">
  <a href="https://github.com/noqter/QUANT/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/noqter/QUANT?style=flat-square&amp;label=Release&amp;labelColor=19191d&amp;color=60e5a0"></a>
  <img alt="Arch Linux x64" src="https://img.shields.io/badge/Arch_Linux-x64-79b8ff?style=flat-square&amp;labelColor=19191d">
  <a href="https://github.com/noqter/QUANT/releases"><img alt="Total release downloads" src="https://img.shields.io/github/downloads/noqter/QUANT/total?style=flat-square&amp;label=Downloads&amp;labelColor=19191d&amp;color=79b8ff"></a>
  <img alt="README visits since the counter was added" src="https://hits.sh/github.com/noqter/QUANT.svg?style=flat-square&amp;label=Visits&amp;color=60e5a0&amp;labelColor=19191d">
</p>

<p align="center">
  <a href="https://github.com/noqter/QUANT/releases/latest/download/QUANT-Setup.exe"><img alt="Download QUANT for Windows" src="https://img.shields.io/badge/Download_QUANT-60e5a0?style=for-the-badge&amp;logo=github&amp;logoColor=101014"></a><br>
  <a href="https://github.com/noqter/QUANT/releases/latest/download/QUANT-Setup.msi">Offline installer</a> · <a href="https://github.com/noqter/QUANT/releases/latest">Release notes</a><br>
  <a href="https://github.com/noqter/QUANT/archive/refs/heads/main.zip">Source ZIP</a> · <a href="docs/build.md">Build from source</a> · <a href="LICENSE">MIT license</a>
</p>

## Linux: what does not work yet

Some tools are **greyed out** on Linux — they stay in the catalogue but cannot be
opened (hover shows why):

- **Limiter** — requires the Windows WinDivert driver.
- **Uninstaller** — reads installed programs from the Windows registry.
- **Restore** — wraps Windows File Recovery (`winfr.exe`).
- **Display colour** — greyed out on Wayland sessions because Wayland does not
  expose monitor gamma ramps (it remains available on X11).

- **Stream Dock** is a Linux extra: it edits OpenDeck profiles and assigns
  both the 3×3 buttons and the 3 rotary knobs (encoders) to Run Command, Open
  URL, or QUANT presets (clip, record, replay, screenshot). Knobs also get a
  rotate command (with `%d` ticks) or clockwise/anticlockwise URLs. Every
  control can also use a custom button image, cropped to a square 288×288 and
  stored in OpenDeck's images folder. Saving restarts OpenDeck in the
  background so the device picks up changes. It needs OpenDeck
  (`~/.config/opendeck/profiles`).

- **Window Layouts** is a Hyprland extra: it saves every normal window with its
  workspace, position and size, previews the arrangement, and restores it via
  `hyprctl` (stored in `~/.config/quant/layouts.json`). Exact mode floats
  windows at their saved positions; tiled mode keeps tiled windows tiled and
  only moves them to their workspaces. A layout workspace only admits as many
  windows as the layout saved there — extra windows are pushed to the next free
  workspace. If applying a layout takes quickshell down, QUANT relaunches it.
  The tool is greyed out when Hyprland is not available.

Other Linux limitations to know about:

- **OS requirement:** recording and clipping use `wf-recorder` and work on
  Hyprland/wlroots compositors; screenshots use `grim`/`slurp`/`hyprpicker`.
- **Required system packages:** `ffmpeg`, `node`, `yt-dlp`, `wf-recorder`,
  `grim`, `slurp`, `hyprpicker`, `wl-clipboard`, PipeWire/PulseAudio
  (`pw-cat`/`pactl`), `onnxruntime-cpu` and an XDG desktop portal for file
  pickers. See [docs/build-linux.md](docs/build-linux.md).
- **Global shortcuts** are read from `/dev/input`; add your user to the
  `input` group (`sudo gpasswd -a "$USER" input`, then log in again). Defaults
  are `Ctrl+Alt+Shift+F8/F9/F10`; do not use `Ctrl+Alt+F1..F12` — those are
  kernel virtual-terminal switches.
- **OCR** needs a Tesseract language pack for each language you use
  (`tesseract-data-ces` and `tesseract-data-eng` are installed by the build
  guide; add `tesseract-data-<lang>` for others).
- **Updates:** version check works, but the published installers are Windows
  packages and cannot be installed by the Linux build.
- **Phone / virtual devices:** Phone transfer, Wi-Fi Speaker, Virtual
  Microphone/Camera/Display and Remote Touchpad depend on Node.js helpers and
  phone browser permissions; camera/microphone output may need virtual audio
  or camera devices (PipeWire virtual sink, OBS virtual camera, etc.).
- **Screenshot:** area and whole-screen capture work; the Windows overlay's
  single-pixel `C` shortcut and click-a-window selection are not wired.
- **Floating overlays:** QUANT Island / Portal / Deck / Pulse / Pocket and the
  floating recording badge are previews/placeholders on Linux; recording status
  is shown in the main window and sidebar.
- **Window manager:** on Hyprland window sizes and positions are applied via
  `hyprctl`, maximize/restore uses the compositor toggle, and minimize moves
  QUANT to a private special workspace — click the QUANT tray icon in the bar
  (or run `QUANT --show`) to restore it. The close button quits the app directly.

## One app, two layouts

Press <kbd>Ctrl</kbd> + <kbd>M</kbd> to switch at any time. Both layouts include all 106 tools.

<table>
  <tr>
    <th width="36%">Compact</th>
    <th width="64%">Expanded</th>
  </tr>
  <tr>
    <td valign="top">Keep a short list beside your game. Select <b>Expand</b> for more room.</td>
    <td valign="top">Browse tools in two columns with descriptions. Select <b>Compact</b> to shrink the window.</td>
  </tr>
  <tr>
    <td align="center" valign="top"><a href="docs/menu-compact.png"><img src="docs/menu-compact.png" alt="Compact QUANT menu with a single list and the Expand button" width="100%"></a></td>
    <td align="center" valign="top"><a href="docs/menu.png"><img src="docs/menu.png" alt="Expanded QUANT menu with two columns and the Compact button" width="100%"></a></td>
  </tr>
</table>

## Inside QUANT

Select a screenshot for a closer look. These previews use demo data.

<table>
  <tr>
    <td width="50%" valign="top"><a href="docs/tools/clipping.png"><img width="100%" src="docs/tools/clipping.png" alt="QUANT Clipping window"></a><br><b>Clipping</b><br>Save the last seconds of gameplay with a hotkey.</td>
    <td width="50%" valign="top"><a href="docs/tools/display.png"><img width="100%" src="docs/tools/display.png" alt="QUANT Display colour window"></a><br><b>Display colour</b><br>Bring out shadow detail and save a profile for each game.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><a href="docs/tools/mixer.png"><img width="100%" src="docs/tools/mixer.png" alt="QUANT App mixer window"></a><br><b>App mixer</b><br>Balance voice chat, music and game audio separately.</td>
    <td width="50%" valign="top"><a href="docs/tools/translate.png"><img width="100%" src="docs/tools/translate.png" alt="QUANT Live Translator window"></a><br><b>Live Translator</b><br>Translate chat on screen or write a reply in another language.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><a href="docs/tools/disk.png"><img width="100%" src="docs/tools/disk.png" alt="QUANT Disk map window"></a><br><b>Disk map</b><br>Find large folders and see what takes up space.</td>
    <td width="50%" valign="top"><a href="docs/tools/sorter.png"><img width="100%" src="docs/tools/sorter.png" alt="QUANT Auto Sorter window"></a><br><b>Auto Sorter</b><br>Preview where files will go before moving them.</td>
  </tr>
</table>

<details>
<summary><b>Explore all 106 tools & screenshots</b></summary>

Select any tool name to see its window.

| Category | Screenshot links |
| --- | --- |
| **Recording & video** (16) | Fit · Reframe · [Recording](docs/tools/capture.png) · [Clipping](docs/tools/clipping.png) · [Mega Converter](docs/tools/mega.png) · [Video frame](docs/tools/frame.png) · [Video to GIF](docs/tools/gif.png) · [Mute video](docs/tools/mute.png) · [Compress video](docs/tools/compress.png) · [Video speed](docs/tools/speed.png) · [Frame rate](docs/tools/fps.png) · [Video size](docs/tools/vsize.png) · [Rotate video](docs/tools/turn.png) · [Video crop](docs/tools/vcrop.png) · [Loop video](docs/tools/repeat.png) · [Convert to MP4](docs/tools/mp4.png) |
| **Audio & voice** (14) | Voice Split · Record Voice · [Microphone](docs/tools/microphone.png) · [App mixer](docs/tools/mixer.png) · [AI Voice Changer](docs/tools/voice.png) · [Audio volume](docs/tools/volume.png) · [Extract audio](docs/tools/extract.png) · [Normalize audio](docs/tools/normalize.png) · [Reduce noise](docs/tools/denoise.png) · [Mono audio](docs/tools/mono.png) · [Audio speed](docs/tools/tempo.png) · [Bass boost](docs/tools/bass.png) · [Fade in](docs/tools/fade.png) · [Shorten pauses](docs/tools/silence.png) |
| **Phone & sharing** (9) | [Phone transfer](docs/tools/phone.png) · [File link](docs/tools/filelink.png) · [Virtual Microphone](docs/tools/wifimic.png) · [Virtual Camera](docs/tools/wificam.png) · [Remote Touchpad](docs/tools/touchpad.png) · [Universal Clipboard](docs/tools/clipboard.png) · [Virtual Display](docs/tools/second.png) · [Wi-Fi Speaker](docs/tools/speaker.png) · [Create QR code](docs/tools/qr.png) |
| **Screen & colour** (10) | Screenshot · [Display colour](docs/tools/display.png) · [Live OCR](docs/tools/ocr.png) · [Live Translator](docs/tools/translate.png) · [Color Finder](docs/tools/finder.png) · [Photo palette](docs/tools/palette.png) · [Color contrast](docs/tools/contrast.png) · [Color shades](docs/tools/shades.png) · [Gradient maker](docs/tools/gradient.png) · [Color picker](docs/tools/color.png) |
| **Photos & images** (13) | [Image info](docs/tools/imageinfo.png) · [Rotate image](docs/tools/rotate.png) · [Remove background](docs/tools/cutout.png) · [Convert image](docs/tools/convert.png) · [Resize image](docs/tools/resize.png) · [Crop image](docs/tools/crop.png) · [Photo filters](docs/tools/effects.png) · [Blur image](docs/tools/blur.png) · [JPEG compression](docs/tools/jpeg.png) · [Pixelate](docs/tools/pixel.png) · [Sharpen](docs/tools/sharpen.png) · [Round avatar](docs/tools/avatar.png) · [White border](docs/tools/border.png) |
| **Online media** (16) | Streamable → MP4 / MP3 · Dailymotion → MP4 / MP3 · X (Twitter) → MP4 / MP3 · Instagram → MP4 · Instagram → MP3 · [YouTube → MP4](docs/tools/ytvideo.png) · [YouTube → MP3](docs/tools/ytaudio.png) · [TikTok → MP4](docs/tools/tiktokvideo.png) · [TikTok → MP3](docs/tools/tiktokaudio.png) · [Twitch → MP4](docs/tools/twitchvideo.png) · [Twitch → MP3](docs/tools/twitchaudio.png) · [Kick → MP4](docs/tools/kickvideo.png) · [Kick → MP3](docs/tools/kickaudio.png) |
| **Files & automation** (7) | Limiter · Duplicate · Restore · [Disk map](docs/tools/disk.png) · [Uninstaller](docs/tools/uninstall.png) · [Auto Sorter](docs/tools/sorter.png) · [Auto clicker](docs/tools/clicker.png) |
| **Text & developer tools** (9) | [Word count](docs/tools/count.png) · [Letter case](docs/tools/case.png) · [Clean lines](docs/tools/lines.png) · [JSON formatter](docs/tools/json.png) · [Base64](docs/tools/b64.png) · [URL encoding](docs/tools/urlencode.png) · [Password maker](docs/tools/password.png) · [UUID generator](docs/tools/uuid.png) · [Unix time](docs/tools/epoch.png) |
| **Everyday utilities** (5) | [Data size](docs/tools/units.png) · [Percentages](docs/tools/percent.png) · [Stopwatch](docs/tools/watch.png) · [Countdown](docs/tools/countdown.png) · [Random picker](docs/tools/draw.png) |

</details>

## First launch

Run **QUANT-Setup.exe**, then open **QUANT** from Start. Press <kbd>Ctrl</kbd> + <kbd>K</kbd> to find a tool. Select its star to pin it to **Favorites**.

> [!TIP]
> QUANT buffers clips in the background by default. To turn this off, go to **Settings → General → Auto-start clips**.

<details>
<summary><b>How do I update QUANT?</b></summary>

Save any clips you want to keep, then select **Update now** when prompted. QUANT verifies the download and closes for installation. Reopen it from Start. You can also use **Settings → General → Check now**.

</details>

## Source code

QUANT is open source under the [MIT license](LICENSE). Download the [source ZIP](https://github.com/noqter/QUANT/archive/refs/heads/main.zip) or clone the repository.

```sh
git clone https://github.com/noqter/QUANT.git
```

The [Windows build guide](docs/build.md) covers compilation, testing and packaging. The app is in [src](src), the Windows capture and networking code in [src/native](src/native), and the interface resources and Node.js helpers in [ui](ui). Third-party components retain their [own licenses](THIRD_PARTY.md).

[Czech guide](docs/guide-cs.md) · [MCP setup](docs/mcp.md) · [Report an issue](https://github.com/noqter/QUANT/issues)

Some tools depend on Windows media features, drivers or external services.

---

<p align="center"><a href="https://github.com/topics/windows-tools">#windows-tools</a> &nbsp; <a href="https://github.com/topics/screen-recorder">#screen-recorder</a> &nbsp; <a href="https://github.com/topics/game-clips">#game-clips</a> &nbsp; <a href="https://github.com/topics/ocr">#ocr</a> &nbsp; <a href="https://github.com/topics/screen-translator">#screen-translator</a> &nbsp; <a href="https://github.com/topics/audio-mixer">#audio-mixer</a> &nbsp; <a href="https://github.com/topics/video-converter">#video-converter</a> &nbsp; <a href="https://github.com/topics/disk-space-analyzer">#disk-space-analyzer</a></p>
