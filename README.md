# 🎹 PianoX

> **Native Rust VirtualPiano keyboard macro player for Windows — Win32 ScanCode/PostMessage injection, top-key warmup intros, online sheets library, and a capture-excluded HUD.**

![Rust](https://img.shields.io/badge/Built%20With-Rust-000000?style=flat-square&logo=rust)
![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-18181B?style=flat-square)
![License](https://img.shields.io/badge/License-MIT-3F3F46?style=flat-square)

---

## 🚀 How to Use

1. **Launch `PianoX.exe`**
   - Run **`PianoX.exe`**. If your game/piano app runs as Administrator, click the **USER/ADMIN** badge in the top-left (or enable **Auto-Elevate** in **Settings**) so Windows lets macro keys reach it.
2. **Load, Import, or Browse a Sheet**
   - Pick a built-in song from the left sidebar, filter by **All / Presets / Sheets / Favs**, star favorites (`★`), click **Import** to add `.txt` sheets into `sheets/`, or switch to the **Online** tab to search and **Play** / **Load** / **Save** community sheets.
   - Switching between **Studio**, **Online**, and **Settings** never stops playback—you can pause/stop anytime from the sidebar **Now Playing** card.
3. **Adjust Playback Feel**
   - Set **Tempo (BPM)**, **Humanize (%)** for slight natural timing variation, **Hold (%)** for key-press duration, **Transpose**, and **Loop**.
   - By default, **PianoX** plays a brief **1–5s Warmup Intro** using the song's 3–5 most frequent notes before fading into beat `0` (toggleable in **Settings**).
4. **Pick Target Mode (`All Applications` vs `Application Choose`)**
   - **All Applications**: Sends keys (`0–9`, `a–z`, `A–Z`, mapped symbols) globally to whichever window you focus. Spaces and `-`/`|` act strictly as waits (`Esc` and `F1–F24` are blocked).
   - **Application Choose**: Select a specific window from the dropdown (click **Refresh** if you just opened it) so keys only go to that window (`SendInput` when focused, `PostMessageW` when unfocused).
5. **Play Using Global Hotkeys & Floating HUD**
   - Focus your piano and press **`CTRL+0`** to Play/Pause or **`CTRL+9`** to Stop (both can be rebound to keyboard keys or `MOUSE3`/`MOUSE4`/`MOUSE5` in **Settings**).
   - Drag the topmost **PianoX HUD** anywhere on screen; click the **STEALTH/VISIBLE** badge to hide or show PianoX in screen shares.

### CLI Options
```text
PianoX.exe [OPTIONS]
  --help, -h     Show CLI options
  --smoke        Run non-GUI self-check and exit
  --no-elevate   Skip UAC auto-elevation on launch
```

---

## 🛠️ Build From Source

```bash
cargo test
cargo build --release
```

---

## 📄 License

Open source under the [MIT License](LICENSE). Built by **wburoli**.
