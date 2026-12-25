# QUANT on Linux (beta)

The Linux build shares the tool catalog (`ui/*.json`), icons, conversion
engine, library and duplicate finder with the Windows application. It has its
own native egui front-end in `src/linux_app.rs` and is a separate binary,
`quant-linux`, so the Windows sources stay as they are.

All tools except Anti screen share have a Linux implementation, plus two extra
tools from the Linux fork (Stream Dock and Window Layouts). Some depend on what
the desktop allows; see [Limits](#limits).

## Build

Requirements:

- stable Rust (edition 2024, Rust 1.85 or newer) with `cargo`
- a working X11 or Wayland session with OpenGL/EGL and `libxkbcommon`
  (standard `winit`/`glow` requirements; on Debian/Ubuntu:
  `libxkbcommon-dev libgl1-mesa-dev libegl1-mesa-dev libwayland-dev libx11-dev`)
- ALSA development headers for microphone recording:
  `libasound2-dev pkg-config` (the audio device is opened through ALSA; on
  PipeWire or PulseAudio systems the default ALSA `pulse`/`pipewire` device
  forwards to the running sound server)
- runtime tools, see below

```sh
cargo build --release --bin quant-linux
./target/release/quant-linux
```

Always name the binary: a plain `cargo build` also tries to build the Windows
application.

### AppImage

Ready-made: [QUANT-Linux-x86_64.AppImage](https://github.com/noqter/QUANT/releases/latest/download/QUANT-Linux-x86_64.AppImage).
Make it executable with `chmod +x` and run it.

[`packaging/linux/build-appimage.sh`](../packaging/linux/build-appimage.sh)
writes `dist/QUANT-<version>-x86_64.AppImage`. It needs
[linuxdeploy](https://github.com/linuxdeploy/linuxdeploy) on `PATH` or in
`$LINUXDEPLOY`. The Linux workflow builds it on Ubuntu 22.04 (glibc 2.35) and
uploads it as an artifact. The AppImage holds only the app; the runtime tools
below come from the system.

### Tests


`cargo test` runs the library tests and the Linux UI tests:

```sh
cargo test --lib
cargo test --bin quant-linux
```

`tests::pictures` needs ONNX Runtime and `u2netp.onnx`. Tests that touch real
devices or the desktop are marked `ignored`.

## Input access

Auto clicker, Remote Touchpad and the global shortcuts use `uinput` and
`evdev`, which need the `input` group and one udev rule:

```sh
sudo usermod -aG input "$USER"
echo 'KERNEL=="uinput", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"' | sudo tee /etc/udev/rules.d/70-quant-uinput.rules
sudo modprobe uinput
sudo udevadm control --reload
sudo udevadm trigger /dev/uinput
```

Log out and back in afterwards. Members of the `input` group can read every
keyboard on the machine, so skip this if you do not need those tools.

## Runtime tools

The engine looks for tools in the `tools` folder next to the executable (or in
the repository `tools` folder when running from `target/`), then in
`~/.local/share/QUANT/tools`, which is the place to use with the AppImage, and
falls back to programs on `PATH`. The Windows `.exe` names from the catalog map to Linux
names automatically.

| Tool | Used for | How to provide it |
| --- | --- | --- |
| `ffmpeg`, `ffprobe` | video/audio conversion, thumbnails | distro package (e.g. `ffmpeg`) or copy into `tools/`; version 4.4 or newer, AVIF output needs 5.1 |
| `yt-dlp` | online media downloads | distro package or `tools/yt-dlp` |
| `node` | JS runtime for yt-dlp, File link relay uploads, Virtual Camera/Universal Clipboard and helper scripts | distro package or `tools/node` |
| `photorec` | Restore (deleted file recovery) | distro package `testdisk` (provides `photorec`), or copy it into `tools/photorec`; raw device access is requested through `pkexec` |
| `tesseract` | Live OCR and Live Translator OCR | distro package `tesseract` plus language data (e.g. `tesseract-data-eng`, `tesseract-data-ces` on Arch; `tesseract-ocr`, `tesseract-ocr-eng`, `tesseract-ocr-ces` on Debian/Ubuntu), or `tools/tesseract` |
| `pactl`, `parec`, `pacat` | App mixer, Microphone, AI Voice Changer, Virtual Microphone, Wi-Fi Speaker | `pulseaudio-utils` (Debian/Ubuntu, Fedora) or `libpulse` (Arch); works with PipeWire and PulseAudio |
| `gpu-screen-recorder` | Recording and Clipping, Virtual Display on Wayland | distro package, AUR or its upstream build. X11 sessions fall back to `ffmpeg` |
| `grim` | Screenshot fallback without a working portal | distro package (wlroots compositors) |
| `curl` | Internet speed, Voice Split model download | `curl` |
| `nft`, `pkexec` | Limiter | `nftables` and `polkit` |
| `libonnxruntime.so` | Remove background, Voice Split | official [ONNX Runtime](https://github.com/microsoft/onnxruntime/releases) Linux x64 build (1.20.1 tested), copy to `tools/libonnxruntime.so` |
| `u2netp.onnx` | Remove background | from the QUANT release archive or the [rembg](https://github.com/danielgatis/rembg/releases) `u2netp.onnx`, copy to `tools/u2netp.onnx` |

`tools/*` binaries and models are ignored by git (only the license texts are
tracked), matching the Windows layout. Voice Split downloads its Spleeter
models on first use into `~/.cache/QUANT/Models` and verifies their SHA-256.

Check the setup without opening a window:

```sh
./target/release/quant-linux --check-package
```

## Command line

| Flag | Description |
| --- | --- |
| `--list-tools` | List all catalog entries with their Linux support status |
| `--run <tool> <source> [option]` | Run a tool from the shell and print result paths |
| `--trigger <action>` | Control the running app: `record`, `replay`, `clip` or `screenshot` |
| `--check-package` | Verify catalogs and runtime tools (exit code 2 when incomplete) |
| `--version`, `--help` | Version / usage |

Examples:

```sh
quant-linux --run resize photo.png 160
quant-linux --run ytvideo "https://youtu.be/…" 720
quant-linux --run case "hello" ABC
quant-linux --run duplicate ~/Pictures
```

Global shortcuts need the input access described below. Without it, bind
`quant-linux --trigger clip` in the desktop's own shortcut settings.

Results are saved to the output folder (`~/QUANT` by default), sorted into the
same `Videos`, `Images`, `Audio`, … subfolders as on Windows.

## Available tools (100)

| Kind | Count | Tools |
| --- | --- | --- |
| File conversions and media tools | 36 | Mega Converter, Video frame, Audio volume, Rotate image, Video to GIF, Mute video, Remove background, Convert image, Compress video, Extract audio, Resize image, Video speed, Frame rate, Video size, Rotate video, Video crop, Loop video, Convert to MP4, Normalize audio, Reduce noise, Mono audio, Audio speed, Bass boost, Fade in, Shorten pauses, Crop image, Photo filters, Blur image, JPEG compression, Pixelate, Sharpen, Round avatar, White border, Fit, Voice Split, Reframe |
| Online media | 16 | YouTube, TikTok, Twitch, Kick, Instagram, Streamable, Dailymotion and X (Twitter) → MP4 / MP3 |
| Text and developer tools | 17 | Word count, Letter case, Clean lines, JSON formatter, Base64, URL encoding, Password maker, UUID generator, Color picker, Unix time, Data size, Percentages, Stopwatch, Countdown, Random picker, Live OCR, Live Translator |
| Photos and colour | 7 | Color Finder, Photo palette, Image info, Color contrast, Color shades, Gradient maker, Create QR code |
| Files | 4 | Duplicate (identical files and similar photos), Auto Sorter, Disk map, Restore |
| Phone & sharing | 8 | Phone transfer, File link, Virtual Camera, Universal Clipboard, Virtual Microphone, Remote Touchpad, Virtual Display, Wi-Fi Speaker |
| Audio | 4 | Record Voice, App mixer, Microphone, AI Voice Changer |
| Screen | 4 | Recording, Clipping, Screenshot, Display colour |
| System | 4 | Uninstaller, Limiter, Internet speed, Auto clicker |

The library page lists results from the output folder and can open or move
them to the freedesktop trash.

### Notes on the Linux implementations

- **Phone transfer** runs the same LAN HTTP server and QR page (`ui/phone.html`)
  as Windows on a fixed TCP port **27843**, with local IP detection through
  `if-addrs`, upload/download, notes and expiry. **TCP port 27843 must be open
  in the host firewall** (for example `sudo ufw allow 27843/tcp`); if another
  process already occupies the port, sharing cannot start.
- **File link** uploads to the same Node relay as Windows (`ui/send.cjs`) and
  needs `node` on `PATH` or in `tools/`.
- **Virtual Camera** and **Universal Clipboard** run the same local HTTPS
  bridge as Windows (`ui/bridge.cjs`) through `node`, with QR pairing and a
  desktop approval. Virtual Camera receives the phone camera as JPEG frames and
  exposes a local OBS Browser Source URL; Universal Clipboard syncs clipboard
  text both ways with the desktop clipboard. The bridge listens on a private
  LAN address on an ephemeral HTTPS port (or port **47658** when "Reuse link"
  is enabled), so allow that port in your firewall if one is active. A custom
  TLS pair can be placed in `$XDG_CONFIG_HOME/QUANT/mobile-cert.pem` and
  `mobile-key.pem`; otherwise a temporary certificate is generated per session.
- **Restore** lists block devices from `/sys/class/block` and `/proc/mounts`,
  refuses a destination on the same mounted filesystem as the source, and
  launches `photorec` through `pkexec` (or directly when already root).
  Results are written to `recup_dir.*` in the selected destination folder.
- **Live OCR** and **Live Translator** share Screen/Image region capture and
  OCR. Screen capture uses the freedesktop
  `org.freedesktop.portal.Screenshot` portal (non-interactive full-screen
  capture; requires a running `xdg-desktop-portal`) and OCR uses `tesseract`
  with an OCR language selector (Auto uses installed Czech/English packs).
  Live OCR copies extracted text/changes to the clipboard and can save the
  selected crop as PNG. Live Translator adds Reply and Screen modes with the
  same language pairs, optional response pairing, and Google consent flow as
  Windows; translation uses the bundled Node helper `ui/translate.cjs`.
  Images stay on the PC; only recognized text is sent to Google after consent.
  Live mode refreshes the selected region roughly every 650 ms and shows the
  translated text in QUANT (there is no floating overlay above other windows
  yet).
- **Record Voice** captures through ALSA/`cpal` with the same DSP chain as
  Windows (gain, low-cut, RNNoise noise suppression, leveler, limiter, 5-second
  auto-tune) and writes 48 kHz WAV files. No external recorder or `ffmpeg`
  invocation is used.
- **Auto Sorter** stores rules and per-profile settings in the shared
  preferences file and keeps its undo history in
  `$XDG_CONFIG_HOME/QUANT/sorter-history.json`. It reads the XDG user folders
  (`Desktop`, `Downloads`, …) and compares files by device/inode/mtime.
- **Disk map** scans without following symlinks and moves to the freedesktop
  trash while protecting system directories and the home/config/executable
  ancestors. The root chooser shows mounted filesystems with free-space bars
  from `statvfs`.

- **Recording** and **Clipping** run `gpu-screen-recorder`, which encodes on the
  GPU and keeps the replay in memory. The default shortcuts are
  Ctrl+Alt+Shift+F9 (record), Ctrl+Alt+Shift+F8 (replay) and
  Ctrl+Alt+Shift+F10 (clip); the extra Shift avoids the kernel's
  Ctrl+Alt+F1..F12 virtual-terminal switches. Bare Ctrl+Alt+F shortcuts from
  older preferences are migrated automatically.
- **Screenshot** uses the Screenshot portal, or `grim` if that fails, with crop
  and a pixel colour reader.
- **App mixer**, **Microphone** and **AI Voice Changer** use the sound server.
  The virtual microphones are a null sink with a remapped source and are
  removed when the tool stops.
- **Virtual Microphone**, **Remote Touchpad**, **Virtual Display** and **Wi-Fi
  Speaker** use the same HTTPS bridge as Virtual Camera.
- **Auto clicker** picks its points on a screenshot. Esc or F6 stops it, and it
  does not start when it cannot read a keyboard to see those keys.
- **Display colour** sets gamma ramps through RandR on X11 and
  `wlr-gamma-control` on wlroots-style compositors and Hyprland.
- **Uninstaller** removes desktop apps through pacman, apt, dnf, zypper or
  Flatpak. It shows what the package manager would remove and asks before
  doing it; leftover user files go to the trash.
- **Stream Dock** (extra from the Linux fork) edits OpenDeck profiles in
  `~/.config/opendeck/profiles` and restarts OpenDeck hidden. It assigns the
  3×3 keys and 3 rotary encoders to Run Command, Open URL, or QUANT presets
  (`--trigger clip/record/replay/screenshot`), with rotate commands (`%d`
  ticks), clockwise/anticlockwise URLs, and custom 288×288 button images. It
  needs OpenDeck installed and a Stream Dock device configured in it.
- **Window Layouts** (extra from the Linux fork, Hyprland only) saves normal
  windows with workspace, position, size, floating and fullscreen state to
  `$XDG_CONFIG_HOME/QUANT/layouts.json`, previews the arrangement, and restores
  it through `hyprctl`. Exact mode floats matched windows at saved geometry;
  tiled mode keeps tiled windows tiled. Each layout workspace admits only the
  number of windows saved there; extra windows are pushed to the next free
  workspace. If an apply takes quickshell down, QUANT relaunches it with the
  same command line. The tool is greyed out when Hyprland is unavailable.
- **Limiter** caps the download speed of one app. A helper started through
  `pkexec` finds the app's local ports and adds an nftables table for them. The
  table is removed when the limit is switched off or QUANT exits.

## Limits

- Display colour does not work on GNOME and KDE Wayland sessions, which do not
  let apps set a gamma ramp. Digital vibrance is not available.
- Virtual Display mirrors an existing monitor; it does not add a new one.
- Limiter covers downloads only.
- There is no tray icon and no floating translator overlay.

## Linux integration

- Preferences: `$XDG_CONFIG_HOME/QUANT/preferences.json` (default
  `~/.config/QUANT`), compatible JSON layout with per-tool options and
  favourites.
- Cache: `$XDG_CACHE_HOME/QUANT` (default `~/.cache/QUANT`) for thumbnails and
  ONNX models.
- Output folder: `~/QUANT` by default, editable in Settings.
- Trash uses the freedesktop.org home trash specification
  (`~/.local/share/Trash/files` + `info/*.trashinfo`), including a copy
  fallback when the source is on another filesystem.
- Opening files/folders uses `xdg-open`; copying a file path puts a `file://`
  URI on the clipboard.
- Auto Sorter history: `$XDG_CONFIG_HOME/QUANT/sorter-history.json`.
- Microphone capture uses ALSA via `cpal`; audio devices are listed from the
  ALSA/PipeWire/PulseAudio plugins and the selected device id is stored in
  preferences.
- Phone transfer listens on fixed TCP port `27843` (open it in the firewall);
  File link, Virtual Camera and Universal Clipboard invoke `node` from `tools/`
  or `PATH`.
- Virtual Camera/Universal Clipboard certificates: `$XDG_CONFIG_HOME/QUANT/mobile-cert.pem`
  and `mobile-key.pem` (optional; temporary certificate generated otherwise).
- Restore uses `photorec` from `testdisk` and `pkexec`; recovered files are
  written to the chosen destination folder's `recup_dir.*`.
- Live OCR and Live Translator use the desktop Screenshot portal
  (`xdg-desktop-portal`), `tesseract` with installed language packs, and `node`
  for translation.

## Source layout changes

| Path | Role |
| --- | --- |
| `src/main.rs` and its modules | Windows application, unchanged |
| `src/linux_main.rs` | Entry point of `quant-linux`; an empty stub on Windows |
| `src/linux_app.rs` | Linux egui front-end, CLI helpers and UI tests |
| `src/linux/*.rs` | Linux tool modules included by `linux_app.rs` |
| `src/linux/streamdock.rs`, `src/linux/window_layouts.rs` | Extra Linux-fork tools (OpenDeck profiles and saved Hyprland window layouts) |
| `src/linux/extra_ui.rs` | Small shared UI helpers for those tools |
| `packaging/linux` | Desktop entry and AppImage script |
| `src/lib.rs` and its modules | Shared engine (`engine.rs`, `extras.rs`, `mega.rs`, `pictures.rs`, `split.rs`, `workshop.rs`, `system.rs`) |
| `src/system.rs` | Platform modules: Windows Registry/Shell APIs, Linux freedesktop implementations |
| `build.rs` | C++/WinRT capture and Windows libraries are compiled only on Windows |
| `Cargo.toml` | Windows-only dependencies moved to `target.'cfg(windows)'`; Linux windowing/portal features enabled; non-Windows `cpal`/`libc` for audio capture and filesystem stats, `zbus` for the desktop screenshot portal; shared `rcgen` for the mobile bridge |

The Windows application keeps its original module tree, commands and behavior:
`cargo check --all-targets`, `sestavit.ps1` and the existing Windows tests
still apply on Windows.
