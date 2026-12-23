# Build QUANT on Linux

This fork keeps the original Rust + egui interface and replaces the Windows
capture, audio and shell integrations with Linux tools. It is developed and
tested on Arch Linux / Hyprland (Wayland).

## Dependencies

Arch / CachyOS:

```bash
sudo pacman -S --needed base-devel rust ffmpeg nodejs yt-dlp \
  wf-recorder grim slurp hyprpicker wl-clipboard \
  tesseract tesseract-data-eng tesseract-data-ces \
  onnxruntime-cpu gtk3 libayatana-appindicator \
  xdg-desktop-portal xdg-desktop-portal-hyprland \
  xorg-xrandr libx11 libxrandr
```

Optional:

- `tesseract-data-<lang>` for other OCR languages (for example
  `tesseract-data-deu`, `tesseract-data-pol`).
- `ydotool` (with `ydotoold` running) for the auto-clicker and phone touchpad.
  X11 sessions can use `xdotool` instead.
- `playerctl` for the media title in the Island/Pulse previews.

Global shortcuts (recording, replay, clip, screenshot) are read directly from
`/dev/input/event*`. Add yourself to the `input` group and log in again:

```bash
sudo gpasswd -a "$USER" input
```

The default shortcuts are `Ctrl+Alt+Shift+F8` (replay), `Ctrl+Alt+Shift+F9`
(record) and `Ctrl+Alt+Shift+F10` (save clip). They deliberately include Shift:
`Ctrl+Alt+F1..F12` are kernel virtual-terminal switches and must not be used as
application shortcuts. Older profiles that used the Windows defaults are
migrated automatically.

## Build

```bash
cargo check --locked --all-targets
cargo test --lib
cargo test --bin QUANT
cargo build --release
```

The release binary is `target/release/QUANT`. The optional background-removal
model `u2netp.onnx` is not stored in git (see `.gitignore`); the install script
downloads and verifies it (SHA-256 from `tools.sha256`).

## Install

```bash
./install-linux.sh
```

This copies `QUANT` and `tools/u2netp.onnx` to `~/.local/lib/quant`, links
`~/.local/bin/QUANT`, and adds a desktop entry and icon. Runtime helpers
(`ffmpeg`, `ffprobe`, `node`, `yt-dlp`, `onnxruntime`) are taken from `PATH` and
system libraries.

Without installing, run the built binary from the repository root so it finds
`tools/`:

```bash
cargo run --release
```

## Linux backend notes

| Area | Linux implementation |
| --- | --- |
| Screen clipping & recording | `wf-recorder` (MPEG-TS H.264 on stdout, demuxed in Rust, muxed with ffmpeg). Works on Hyprland and other wlroots compositors. |
| Screenshots | `grim` for capture, `slurp` for area selection, `hyprpicker` for colour picking. X11 fallback uses `ffmpeg -f x11grab`. |
| Audio playback / recording | PipeWire/PulseAudio through `pw-cat` and `pactl` (`@DEFAULT_MONITOR@`, `@DEFAULT_SOURCE@`, `@DEFAULT_SINK@`). |
| App mixer | Per-application volumes from `pactl list sink-inputs`; microphone boost is applied in software to recordings/listening. |
| OCR | Tesseract CLI (`--psm 6`); languages are mapped from the UI codes to Tesseract codes. |
| Clipboard files | `wl-copy --type text/uri-list` on Wayland, `xclip` on X11. |
| File and folder pickers | XDG Desktop Portal (`rfd` xdg-portal backend); the portal chooser opens through the session's desktop portal (Hyprland/KDE/GTK). |
| Open folder / reveal file | `org.freedesktop.FileManager1.ShowItems` via the session file manager, falling back to `xdg-open`. |
| Trash | Freedesktop trash in `~/.local/share/Trash`, including files on other mounts. |
| Tray / autostart | XDG autostart entry in `~/.config/autostart/QUANT.desktop`; tray via StatusNotifier (`ksni`), shown in the quickshell bar. |
| Updates | Version check works, but the published installers are Windows packages; installing an update on Linux fails gracefully. |
| Stream Dock | Extra Linux tool that edits OpenDeck profiles (`~/.config/opendeck/profiles`) and restarts OpenDeck hidden. It binds both the 3×3 buttons and the 3 rotary knobs (encoders) to Run Command, Open URL, or QUANT presets via `~/.config/quant/quant.sock` (`QUANT --clip/--record/--replay/--screenshot/--show`). Encoders support a rotate command (`%d` ticks) and clockwise/anticlockwise URLs. Every control also has a button image picker: the chosen file is center-cropped to 288×288 and saved to OpenDeck's `images/` tree as `0-user.png`, with `image_override` written to the profile. |
| Window Layouts | Hyprland-only tool that captures normal windows (class, title, PID, workspace, position, size, floating/fullscreen state) into `~/.config/quant/layouts.json`. Apply uses `hyprctl` Lua dispatches: exact mode floats all matched windows at their saved geometry; tiled mode keeps tiled windows tiled and only moves them to their saved workspaces. Each layout workspace has a capacity equal to the saved window count there; extra windows on that workspace are pushed to the next workspace not used by the layout. The tool is greyed out when `HYPRLAND_INSTANCE_SIGNATURE` is unavailable. If applying a layout takes a running quickshell instance down, QUANT relaunches it with the same command line and reports it in the status line. |

### Known limitations on Linux

- **Greyed-out tools:** tools that cannot work on Linux are dimmed and not
  clickable in the catalogue (hover shows why):
  - **Limiter** — requires the Windows WinDivert driver.
  - **Uninstaller** — reads the Windows registry.
  - **Restore** — wraps Windows File Recovery (winfr.exe).
  - **Display colour** — on Wayland sessions; Wayland does not expose monitor
    gamma ramps (it remains available on X11 sessions).
- **Floating badges / Island / Pocket / Portal surfaces:** the Wayland layer
  overlay is not implemented; the island previews are placeholders and the
  recording/clip status is shown in the main window and sidebar.
- **Screenshot colour key (`C`) / window click selection:** area and whole
  screen capture work; the single-pixel shortcut from the Windows overlay is
  not wired.
- **Phone camera / virtual camera and microphone:** these rely on Windows
  virtual devices (VB-CABLE, OBS virtual camera, etc.) and are experimental on
  Linux.
- **Hide QUANT while recording:** on Hyprland QUANT moves to the private
  `special:quant-minimized` workspace; restore via the QUANT tray icon or
  `QUANT --show`.
- **Window manager on Hyprland:** compact/expanded sizes and positions,
  maximize/restore, and minimize buttons are applied through `hyprctl` because
  Wayland does not let a client resize a stateful toplevel and Hyprland has no
  native minimized state. Minus/minimize sends QUANT to `special:quant-minimized`;
  click the QUANT tray icon in the bar (or run `QUANT --show`) to restore. The
  close button quits the app directly on Linux.
