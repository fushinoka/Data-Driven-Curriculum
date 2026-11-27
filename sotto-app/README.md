# Sotto: local, private voice dictation

> *Speak softly. Keep everything.*

Press a shortcut anywhere, speak, press it again. Sotto transcribes on your
machine with whisper.cpp, cleans up punctuation and filler words without
changing what you said, and puts the text on your clipboard. Every recording
is written to a crash-safe journal as you speak and kept in a searchable
history, with the **original transcription and the polished text stored
separately**.

This is milestone 1 of the [master prompt](docs/adr/0001-milestone-1-scope.md):
the core dictation loop, durable history and the dashboard.

## What works in this milestone

| Area | Status |
|---|---|
| Global shortcut (Smart tap/hold, Toggle, Push-to-talk), rebindable, `Esc` cancels | ✅ |
| Microphone capture (any device / sample rate → 16 kHz mono) | ✅ |
| Local speech-to-text (whisper.cpp; CPU, or Metal/CUDA/Vulkan builds) | ✅ |
| Cleanup that preserves meaning (fillers, stutters, punctuation, capitalization) + validator | ✅ (rule-based; LLM grammar pass is M3) |
| Auto-copy to clipboard, "Copy original", tray "Copy last dictation" | ✅ |
| Crash-safe journal, recovery on relaunch, resumable processing, retries | ✅ chaos-tested |
| History: raw + polished + edits (append-only), search, star, trash, audio playback | ✅ |
| Floating recording indicator, tray menu, settings | ✅ |
| Encryption at rest, backups, retention controls | ⏳ M5 (see [ADR 0001](docs/adr/0001-milestone-1-scope.md)) |

Screenshots from the real desktop app (Linux), driven by the global shortcut:

| Recording (floating indicator) | Copied: polished vs. original kept | Recovered after a forced kill |
|---|---|---|
| ![Recording](docs/screenshots/recording-hud.png) | ![Copied](docs/screenshots/dictation-copied.png) | ![Recovered](docs/screenshots/crash-recovered.png) |

## How it fits together

```
apps/web (React SPA) ──@sotto/client──▶ Tauri IPC ──▶ apps/desktop/src-tauri (Rust shell)
                                                         │  shortcut · tray · clipboard · HUD
                                                         ▼
                                       crates/sotto-core  lifecycle, recovery, worker
                         ┌──────────────┬───────────────┼───────────────┬──────────────┐
                    sotto-audio     sotto-store      sotto-stt       sotto-polish    sotto-api
                    mic, journal,   SQLite history,  whisper.cpp     rules +         shared types →
                    WAV, VAD        revisions, FTS                   validator       TypeScript
```

* `crates/` - platform-independent Rust (reusable by future iOS/Android shells).
* `apps/desktop/src-tauri` - the desktop shell (Tauri 2).
* `apps/web` - the dashboard and floating indicator UI.
* `packages/client` - typed client with a Tauri transport and an in-browser demo transport.
* `crates/sotto-cli` - a command-line tool for the same engine (handy for testing).

---

## 1. Install prerequisites (one time)

You need **Rust**, **Node.js 20+** with **pnpm**, **CMake** and a **C/C++ compiler**
(whisper.cpp is compiled from source on the first build).

<details open>
<summary><strong>macOS</strong></summary>

```bash
xcode-select --install                       # compilers
brew install cmake node                      # or install Node from nodejs.org
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
corepack enable                              # provides pnpm
```
</details>

<details>
<summary><strong>Windows 10/11</strong></summary>

1. Install **Visual Studio 2022 Build Tools** with the *Desktop development with C++* workload.
2. In PowerShell:
   ```powershell
   winget install Rustlang.Rustup Kitware.CMake LLVM.LLVM OpenJS.NodeJS.LTS
   corepack enable
   ```
3. WebView2 ships with Windows 11. On Windows 10, install the *Evergreen* runtime if Tauri asks for it.
</details>

<details>
<summary><strong>Linux (Ubuntu/Debian)</strong></summary>

```bash
sudo apt update
sudo apt install -y build-essential cmake clang pkg-config curl \
  libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
  librsvg2-dev libasound2-dev libssl-dev libxdo-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
# Node 20+ from nodejs.org or your package manager, then:
corepack enable
```
Fedora: `sudo dnf install webkit2gtk4.1-devel gtk3-devel libappindicator-gtk3-devel librsvg2-devel alsa-lib-devel openssl-devel cmake clang`.
</details>

Check: `rustc --version` (1.85+), `node --version` (20+), `pnpm --version`, `cmake --version`.

## 2. Get the code and set up

```bash
git clone https://github.com/fushinoka/data-driven-curriculum.git
cd data-driven-curriculum
git checkout claude/voice-dictation-master-prompt-q2v5i8
cd sotto-app

pnpm install                    # JavaScript dependencies
pnpm model:download base.en     # speech model, ~142 MB, checksum-verified
```

`pnpm model:download --list` shows the other models. `small.en` is more
accurate, and `large-v3-turbo-q5_0` is best on Apple Silicon or with a GPU.
Models go into the app's data folder (see [Where data lives](#where-data-lives)).

## 3. Run it

```bash
pnpm dev
```

The first run compiles the Rust workspace, including whisper.cpp. That takes
**3–8 minutes**; later runs start in seconds. The Sotto window opens and an
icon appears in the menu bar or tray.

**Dictate:** put the cursor in any app and press **Ctrl+Shift+Space** (macOS:
**⌃⌥Space**). Speak, then press it again, or hold it down and release (push-to-talk).
The floating indicator shows *Listening → Transcribing → Copied ✓*. Paste with
⌘V or Ctrl+V. **Esc** cancels; the recording goes to Trash, audio kept.

Permissions:

* **macOS:** allow the microphone prompt the first time. If you denied it, go to System Settings → Privacy & Security → Microphone.
* **Windows:** Settings → Privacy & security → Microphone → allow desktop apps.
* **Linux/Wayland:** global shortcuts only work on X11 sessions. On Wayland, bind a desktop keyboard shortcut to the command `sotto toggle`. A second launch forwards the command to the running app (also `start`, `stop`, `cancel`, `copy-last`).

### GPU acceleration (optional)

```bash
cd apps/desktop
pnpm tauri dev --features metal     # Apple Silicon
pnpm tauri dev --features cuda      # NVIDIA (CUDA toolkit installed)
pnpm tauri dev --features vulkan    # AMD/Intel/NVIDIA with the Vulkan SDK
```

### Production build

```bash
pnpm build      # → target/release/bundle/ (.dmg/.app, .msi/.exe, .deb/.AppImage)
```

The bundle is unsigned. Code signing and notarization come in milestone 6.

---

## 4. Test it

| Command | What it checks |
|---|---|
| `pnpm test` | Everything below except the long chaos run |
| `pnpm test:rust` | ~90 Rust tests: journal, crash recovery, store, cleanup, validator, lifecycle, retries, plus a 6-iteration chaos run |
| `pnpm test:web` | Client + dashboard UI tests (Vitest, Testing Library) |
| `pnpm test:chaos` | 50 SIGKILL iterations while recording and while transcribing; asserts no acknowledged audio is lost and work resumes exactly once |
| `pnpm typecheck` | TypeScript strict checks |
| `pnpm bindings` | Regenerates TypeScript types from the Rust API types |

### Try the engine without the UI (CLI)

```bash
pnpm cli paths                                   # where data, audio and models live
pnpm cli devices                                 # list microphones
pnpm cli record --seconds 5                      # dictate from your mic → history
pnpm cli dictate path/to/speech.wav              # full pipeline from a WAV file
pnpm cli list                                    # history (shared with the app)
pnpm cli show <id>                               # original vs polished, revisions, events
```

### Try the UI in a browser (no Rust needed)

```bash
pnpm dev:web      # http://localhost:1420 - demo data, simulated dictation
```

### Manual crash-safety check

1. `pnpm dev`, start a dictation and talk for ~5 seconds.
2. Kill the app hard while still recording: `pkill -9 sotto` (macOS/Linux) or
   Task Manager → End task (Windows).
3. Run `pnpm dev` again. A *Recovered 1 dictation* notice appears. The
   recording is under **Needs attention**, transcribed, and was **not**
   copied automatically.

### End-to-end test without a microphone

```bash
SOTTO_FAKE_MIC=path/to/speech.wav pnpm dev    # replays the file as the mic input
```

---

## Where data lives

| | Location |
|---|---|
| macOS | `~/Library/Application Support/dev.sotto.desktop/` |
| Windows | `%APPDATA%\dev.sotto.desktop\` |
| Linux | `~/.local/share/dev.sotto.desktop/` |

```
sotto.db          history: dictations, raw + polished + edited revisions, events, settings
journals/         in-progress recordings (crash-safe; empty when idle)
audio/<id>.wav    finalized recordings
models/           whisper.cpp models
```

Set `SOTTO_DATA_DIR=/some/folder` to use a separate folder, for example for
testing. To start fresh, quit Sotto and delete the folder.

> **Privacy:** nothing leaves your machine. The app makes no network requests;
> only `pnpm model:download` contacts huggingface.co. In this milestone, data
> is protected by your OS account. Encryption at rest arrives in milestone 5.

## Settings

Open **Settings** in the sidebar to change the shortcut (click the field and
press the keys), activation mode, cleanup mode (Verbatim / Clean / Polished),
microphone, language, automatic copying, the floating indicator, maximum
length, the model file and a vocabulary list. The vocabulary list improves
recognition of names and jargon and protects those words from cleanup edits.

## Troubleshooting

| Symptom | Fix |
|---|---|
| "No speech model yet" banner | `pnpm model:download base.en`, then **Reload** in the banner |
| Shortcut doesn't fire | Another app may own it: pick another in Settings. Wayland: use `sotto toggle` |
| "No microphone found" | Check OS microphone permission and the device under Settings → Microphone |
| Build fails in `whisper-rs-sys` | Install CMake and Clang/LLVM (Windows: `winget install LLVM.LLVM`, then reopen the terminal) |
| Linux build: `webkit2gtk-4.1` not found | Install the apt packages listed above |
| Logs | Run with `SOTTO_LOG=debug pnpm dev`. Logs never contain your text |
