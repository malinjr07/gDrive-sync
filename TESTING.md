# Installing the tools and running the tests

Order of work agreed for this project: **tests first → app → you install and run → I read the reports.**
Everything below happens on your machines. Nothing here needs a Google account; the tests use a fake
Drive and a local mock server.

## 1. Install the tools (once per computer)

### Ubuntu (24.04 / 26.04)

```bash
# System libraries for Tauri (webview, tray icon) and the keychain
sudo apt update
sudo apt install -y build-essential curl wget file pkg-config libssl-dev \
  libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libdbus-1-dev

# Rust (1.85 or newer)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
rustup component add rustfmt clippy llvm-tools-preview

# Node.js 22 LTS (via nvm)
curl -o- https://raw.githubusercontent.com/nvm-sh/nvm/v0.40.3/install.sh | bash
source ~/.bashrc && nvm install 22

# Test and audit tools
cargo install --locked cargo-nextest cargo-audit cargo-deny cargo-llvm-cov
```

### Windows 10 / 11

1. **Visual Studio 2022 Build Tools** with the "Desktop development with C++" workload
   (`winget install Microsoft.VisualStudio.2022.BuildTools`, then tick the workload in the installer).
2. **WebView2** is already on Windows 11. On Windows 10: `winget install Microsoft.EdgeWebView2Runtime`.
3. **Rust**: `winget install Rustlang.Rustup`, then in a new terminal:
   `rustup default stable-msvc` and `rustup component add rustfmt clippy llvm-tools-preview`.
4. **Node.js 22 LTS**: `winget install OpenJS.NodeJS.LTS`.
5. **Test and audit tools**: `cargo install --locked cargo-nextest cargo-audit cargo-deny cargo-llvm-cov`.
6. If a crypto crate fails to build with a CMake or NASM error: `winget install Kitware.CMake NASM.NASM`
   and open a new terminal.

Optional on both: [gitleaks](https://github.com/gitleaks/gitleaks) for the secret scan (SEC-023).

## 2. First-time setup in the project folder

```bash
npm install                 # JavaScript libraries (creates package-lock.json)
cargo generate-lockfile     # Rust libraries (creates Cargo.lock)
npm run build               # builds the UI into ./dist (the Rust app embeds it)
```

Keep `package-lock.json` and `Cargo.lock`: the test scripts use them (`--locked`), so every machine
tests exactly the same library versions (SEC-018).

## 3. Run every check

Ubuntu:

```bash
scripts/run-all-tests.sh
```

Windows (PowerShell):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\run-all-tests.ps1
```

The first run compiles everything and can take 10–20 minutes. Add `--quick` / `-Quick` to skip
coverage and the advisory pedantic lint.

### What you get

A `test-reports` folder:

| File | Contents |
|---|---|
| `summary.md` | PASS / FAIL per check |
| `00-ui-build.txt` | UI build |
| `01-fmt.txt`, `02-clippy.txt` | Formatting and lint (QA-001, QA-002) |
| `03-rust-tests.txt`, `rust-junit.xml` | All Rust tests, one line per test ID |
| `04-rust-ignored.txt` | Keychain test against your real OS keychain (SEC-001) |
| `05-cargo-audit.txt`, `06-cargo-deny.txt` | Dependency vulnerabilities, licences, sources (SEC-016, SEC-017) |
| `07-coverage.txt` | Line coverage of the core crates (QA-004) |
| `08-js-tests.txt`, `ui-junit.xml` | UI tests (UI-*, SEC-007) |
| `09-eslint.txt`, `10-npm-audit.txt` | JavaScript lint and audit |
| `11-clippy-pedantic.txt` | Extra style advice (not a gate) |

## 4. Send me the reports

- **Windows:** nothing to send. The project folder `E:\Work\Maruf-work\Drive-Sync` is connected to our
  chat, so I can read `test-reports` directly. Just tell me it finished.
- **Ubuntu:** copy the `test-reports` folder into the Windows project folder as
  `test-reports-ubuntu` (or attach `summary.md` and the failing logs in the chat).

Expect some failures on the first run: the code was written without being compiled against the real
libraries (they could not be downloaded in my workspace). I will fix every failure from the reports.

## 5. Manual checks

After the automated checks pass, work through [`docs/manual-test-checklist.md`](docs/manual-test-checklist.md)
with a spare Google account. That covers what automation cannot: the real Google sign-in, two real
computers, the tray, autostart, sleep/resume and installers.

## 6. Running the app

```bash
npm run tauri dev      # development build with hot reload
npm run tauri build    # installers: .deb/.rpm/.AppImage on Linux, .msi/.exe on Windows
```

Installers are written to `target/release/bundle/`.
