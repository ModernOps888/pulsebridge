# PulseBridge v2.1.1

> **Status: Archived.** This repository is kept read-only for reference. It is no longer being updated, and issues and pull requests are not being monitored. You are welcome to fork it.

### Remote AI IDE Companion & Telemetry Bridge

> Local-first mobile bridge for AI coding environments (Google Antigravity, Cursor AI, VS Code, and Visual Studio).

[![Version](https://img.shields.io/badge/Version-v2.1.1-eab308?style=for-the-badge)](https://github.com/ModernOps888/pulsebridge/releases/tag/v2.1.1)
[![Rust](https://img.shields.io/badge/Rust-2021%20Edition-black?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Axum](https://img.shields.io/badge/Axum-0.7-black?style=for-the-badge&logo=rust)](https://github.com/tokio-rs/axum)
[![React](https://img.shields.io/badge/React-19-black?style=for-the-badge&logo=react)](https://react.dev/)
[![TypeScript](https://img.shields.io/badge/TypeScript-6.0-black?style=for-the-badge&logo=typescript)](https://www.typescriptlang.org/)
[![TailwindCSS](https://img.shields.io/badge/TailwindCSS-v4-black?style=for-the-badge&logo=tailwindcss)](https://tailwindcss.com/)
[![Windows GDI](https://img.shields.io/badge/Win32-HALFTONE%20GDI-black?style=for-the-badge&logo=windows)](https://learn.microsoft.com/en-us/windows/win32/gdi/windows-gdi)
[![Security](https://img.shields.io/badge/Security-Hardened%20v2.1.1-10b981?style=for-the-badge&logo=security)](SECURITY.md)
[![License: MIT](https://img.shields.io/badge/License-MIT-eab308?style=for-the-badge)](LICENSE)

---

## Overview

**PulseBridge v2.1.1** lets developers monitor and interact with their AI coding sessions from a phone over Wi-Fi or a Cloudflare Quick Tunnel.

The Rust host daemon watches local IDE transcripts and window state, captures desktop or single-window frames with Win32 GDI, and serves a mobile React PWA over HTTP and WebSockets. From your phone, you can inspect agent reasoning and tool calls, tap decision options, browse sandboxed workspace trees, forward mouse clicks/scrolls/hotkeys, and run opt-in allowlisted build or git commands.

---

## What Changed in v2.1.1

1. **Security & Sandboxing Hardening**:
   - **Authenticated QR Endpoint (`GET /api/auth/qr`)**: Requires Bearer token authentication; pairing QR codes for initial setup are printed directly in the server terminal.
   - **Safe-by-Default Launchers**: `launch-pulsebridge.bat` and `launch-dev-mode.bat` no longer pass `-EnableShellCommands` automatically. Opt-in shell execution requires explicitly passing `-EnableShellCommands` (or `--enable-shell-commands`).
   - **Direct Binary Execution (`remote_action.rs`)**: Replaced `powershell -Command` shell-outs and `cmd /C` IDE launches with direct process spawning, argument-level rejection of dangerous flags (`--upload-pack`, `--config`, `--script-shell`, `-c`, `-C`, `;`, `|`, `&`, `$(`, backticks), and canonicalized `cwd_hint` checks against approved workspace roots.
   - **Strict CORS & Path Validation**: `Origin` headers are parsed as URLs with exact scheme and host matching (`localhost`, `127.0.0.1`, `[::1]`, configured LAN IP, or the active configured tunnel hostname only). `GET /api/project/structure` is sandboxed to canonicalized approved workspace roots (`PULSEBRIDGE_WORKSPACE_ROOTS`, `current_dir()`, and discovered IDE workspaces), and `conversation_id` is validated against `^[a-zA-Z0-9_-]{1,128}$`.
   - **WebSocket Rate Limiting & Token Lifecycle**: Added per-IP lockout after 5 failed WebSocket auth attempts, preferred `Authorization: Bearer` headers and WebSocket `auth` frames over URL query tokens, added 24-hour token expiry with single-session startup/shutdown cleanup, and restricted `pulsebridge_tokens.json` permissions to the current user.

2. **Dependency & Build Upgrades**:
   - Upgraded `vite` to `>=8.3.7` (resolving CVE-2026-140097) and bound the Vite dev server to `127.0.0.1` with dynamic `VITE_API_PORT` proxying.
   - Updated `@modelcontextprotocol/sdk` and `hono` transitive dependencies in `pulsebridge-mcp` to clear `npm audit` findings, and added `AbortSignal.timeout` on MCP HTTP calls.
   - Deduplicated `image` (`0.25.10`) and updated Cargo dependencies in `pulsebridge-server`.
   - Added `tsconfig.json` and build scripts to `pulsebridge-extension` so TypeScript compiles cleanly.

3. **Mobile UI & Preview Fixes (`pulsebridge-web`)**:
   - Fixed `"null%"` battery display by omitting unset `Option` fields in `models.rs` and guarding `!= null` in `Header.tsx` and `SystemTelemetry.tsx`.
   - Fixed vertical scrollbar thumb positioning in `IdePreview.tsx` (`top` percentage inside a relative track), added Bearer-authenticated frame fetching with automatic WebSocket `latestFrame` fallback, and cleaned up window pointer listeners including `pointercancel`.
   - Added HTTP-safe clipboard fallbacks (`copyToClipboard`), stored `SpeechRecognition` instances in a ref with `.stop()` cleanup, fixed invalid Tailwind `py-0.2` classes to `py-0.5`, removed `user-scalable=no` from `index.html`, and fixed toast timer races in `App.tsx`.

---

## Architecture

PulseBridge consists of four components inside a single repository:

```text
+------------------------------------------------------------------------+
|                        HOST WORKSTATION (WINDOWS)                      |
|                                                                        |
|   +--------------------------------------------------------------+     |
|   |              PULSEBRIDGE SERVER v2.1.1 (RUST)                |     |
|   |                                                              |     |
|   |   [Win32 HALFTONE GDI]          [Axum 0.7 REST & WebSocket]  |     |
|   |   - OpenDesktopA("default")     - Authenticated Event Bus    |     |
|   |   - SetProcessDPIAware()        - Constant-Time PIN Auth     |     |
|   |   - 150ms Frame Cache           - Peer IP Rate Limiting      |     |
|   |   - Extended-Key Scancodes      - /api/inbox Feedback Queue  |     |
|   |   - IsIconic-Safe Focus         - RAM / Battery / IDE Status |     |
|   +---------------+------------------------------+---------------+     |
|                   |                              |                     |
|         +---------+---------+          +---------+---------+           |
|         |   IDE WATCHERS    |          |  MCP SERVER v2.1  |           |
|         | - Antigravity     |          | - ask_phone       |           |
|         | - Cursor AI       |          | - notify_phone    |           |
|         | - VS Code         |          | - update_task     |           |
|         +-------------------+          | - check_inbox     |           |
|                                        +-------------------+           |
+-----------------------------------^------------------------------------+
                                    | WebSockets & HTTP (LAN)
                                    | TLS via Cloudflare Quick Tunnel (WAN)
+-----------------------------------v------------------------------------+
|                  MOBILE COMPANION v2.1.1 (REACT 19 PWA)                |
|                                                                        |
|  [IDE Live Viewport]              [Agent Thought & Chat Stream]        |
|  - 2-Finger Pinch Zoom (100-300%) - Thought & Tool Call Accordion      |
|  - Aspect-True Tap & Scroll       - Interactive [OPTIONS] Action Chips |
|  - Virtual IDE Hotkey Deck        - 7d / 30d / All Project Filter      |
|  - Opt-In Allowlisted Runbooks    - Haptic & Push Notifications        |
+------------------------------------------------------------------------+
```

---

## Core Capabilities

### 1. IDE Viewport, Pinch-to-Zoom & Remote Input
- **HALFTONE Screen Streaming**: Captures desktop or single-window views using Windows GDI (`SetProcessDPIAware()`, `PrintWindow`, `HALFTONE` `StretchBlt`) with a 150ms in-memory frame cache.
- **2-Finger Pinch-to-Zoom**: Zoom from `100%` to `300%` with focal preservation, docked zoom presets (`Fit`, `125%`, `150%`, `175%`, `200%`, `250%`, `300%`), horizontal/vertical scroll tracks, and a draggable spatial radar minimap.
- **1:1 Coordinate Mapping & Scroll**: Taps map proportionally to target window coordinates; touch swipes emit Win32 `MOUSEEVENTF_WHEEL` events at the pointer position.
- **Virtual Hotkey Deck**: Dispatches named shortcuts (including `KEYEVENTF_EXTENDEDKEY` scancodes for arrow and navigation keys) plus custom key chords.

### 2. Multi-Project Discovery & Sandboxed File Trees
- **Dynamic Workspace Discovery**: Resolves active workspaces from `PULSEBRIDGE_WORKSPACE_ROOTS`, `PULSEBRIDGE_DIR` / `current_dir()`, **Google Antigravity** (`%USERPROFILE%\.gemini\antigravity\brain`), **Cursor AI** (`%APPDATA%\Cursor\User\workspaceStorage`), and **VS Code** (`%APPDATA%\Code\User\workspaceStorage`).
- **Recency Filtering**: Switch between `7d`, `30d`, and `All` history ranges with per-conversation isolation.
- **Sandboxed Directory Tree**: Browse project trees up to depth 3 inside approved workspace roots, skipping symlinks and build output folders (`node_modules`, `target`, `dist`, `.git`).

### 3. Bidirectional Feedback & Opt-In Runbooks
- **Interactive Decision Chips (`[OPTIONS: ...]`)**: Renders `[OPTIONS: A | B | C]` tags from agent messages as tap-to-reply buttons alongside quick feedback chips.
- **Bidirectional `/api/inbox` Queue**: Queues mobile responses for retrieval by `pulsebridge-mcp` or `pulsebridge-extension` while optionally injecting prompts into the active IDE window.
- **Opt-In Allowlisted Runbooks**: When launched with `-EnableShellCommands` / `--enable-shell-commands`, supports direct execution of allowlisted `git`, `cargo`, `rustc`, `npm`, `node`, `pnpm`, `yarn`, `pytest`, and `python` commands inside validated workspace directories.

---

## UI Color Palette

| Name | Hex Code | Purpose |
| :--- | :--- | :--- |
| **Void Obsidian** | `#060907` | Primary dark background |
| **Deep Forest** | `#0d140f` | Elevated card surfaces and controls |
| **Radiant Gold** | `#eab308` | Primary accents, decision chips, zoom and hotkey controls |
| **Emerald Green** | `#10b981` | Live connection indicators and active status badges |
| **Cyber Mint** | `#34d399` | Telemetry values and milestone progress |

---

## Quickstart Guide

### Prerequisites
- **Operating System**: Windows 10 / Windows 11 (64-bit)
- **Rust**: 1.75+ (`cargo`)
- **Node.js**: 20+ (`npm`)

### 1. Build and Launch
Run the setup script once to compile the Rust server and web bundle:
```powershell
.\scripts\setup.ps1
```

Then start PulseBridge with the default hardened posture (shell commands disabled):
```powershell
.\launch-pulsebridge.bat
```
Or launch via PowerShell (pass `-EnableShellCommands` only if you want opt-in DevOps runbooks enabled):
```powershell
.\scripts\start-bridge.ps1
# Optional with allowlisted shell runbooks:
.\scripts\start-bridge.ps1 -EnableShellCommands
```

> [!TIP]
> **Smart Port Fallback**: If port `8080` is occupied by a non-PulseBridge process, `scripts/start-bridge.ps1` switches to port `8765` and sets `VITE_API_PORT` automatically so Vite dev proxying and QR pairing stay aligned.

### 2. Connect Your Phone
- **Local Wi-Fi**: Scan the QR code printed in your terminal or open `http://<YOUR_LAN_IP>:8080` in Safari or Chrome and enter the terminal PIN.
- **PWA Mode**: Tap **"Add to Home Screen"** on iOS or Android for standalone full-screen mode.

### 3. Optional Environment Variables
- `PULSEBRIDGE_WORKSPACE_ROOTS`: Semicolon-separated list of approved workspace parent/project directories for discovery, file tree browsing, and `cwd` validation.
- `PULSEBRIDGE_DIR`: Explicit root directory for PulseBridge inbox and workspace resolution.
- `PULSEBRIDGE_PIN`: Fixed 6-digit PIN (if omitted, a random 6-digit PIN is generated at startup).
- `PULSEBRIDGE_TUNNEL_URL`: Active external tunnel URL allowed by the strict CORS policy.

---

## External Access (4G / 5G WAN)

- **Cloudflare Quick Tunnel (Recommended, End-to-End TLS)**:
  `scripts\start-bridge.ps1` starts `scripts\cloudflared.exe` automatically when present (skip with `-NoTunnel`), or run manually:
  ```powershell
  cloudflared tunnel --url http://127.0.0.1:8080
  ```
- **Tailscale / WireGuard**: Connect directly over your private mesh IP without exposing public endpoints.

---

## Model Context Protocol (MCP) Integration (`v2.1.1`)

`pulsebridge-mcp/index.mjs` reads the active session token from `PULSEBRIDGE_TOKEN` or `%TEMP%\pulsebridge_tokens.json` and authenticates with `Authorization: Bearer` headers.

Add this entry to your `mcp.json` or `claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "pulsebridge": {
      "command": "node",
      "args": ["<path-to-repo>/pulsebridge-mcp/index.mjs"],
      "env": {
        "PULSEBRIDGE_HOST": "127.0.0.1",
        "PULSEBRIDGE_PORT": "8080"
      }
    }
  }
}
```

### MCP Tools Provided
- `ask_phone(question, options?, level?)`: Sends a question with clickable decision chips to the mobile dashboard and triggers an alert.
- `notify_phone(title, message, level?)`: Sends an alert notification to the phone dashboard.
- `update_task_status(task_title, current_step?, percent_complete?, status?)`: Updates the task title, active step, status, and completion percentage.
- `check_phone_inbox()`: Reads and acknowledges unread messages from `/api/inbox?unread_only=true&ack=true`, falling back to local file inbox queues if needed.

---

## Verification & Audits

Run unit tests, builds, and dependency audits locally:

```powershell
# Rust tests & audit
cd pulsebridge-server
cargo test
cargo audit --no-fetch

# React Web lint, build & audit
cd ..\pulsebridge-web
npm run lint
npm run build
npm audit

# MCP syntax & audit
cd ..\pulsebridge-mcp
node --check index.mjs
npm audit

# IDE Extension compile & audit
cd ..\pulsebridge-extension
npm run build
npm audit
```

End-to-end Python suites in [`tests/`](tests/) can be run against a live server instance:
- [`tests/verify_all.py`](tests/verify_all.py): PWA assets, auth gating (including `/api/auth/qr` returning 401 unauthenticated), CORS, clipboard sync, scrolling, hotkeys, screen capture, and window listing.
- [`tests/adversarial_sec_test.py`](tests/adversarial_sec_test.py): CWE-306 route gating, CWE-78 command injection and dangerous flag blocking, strict CORS origin checks, workspace traversal blocking, and `conv_id` validation.
- [`tests/test_optin_sandbox.py`](tests/test_optin_sandbox.py): Opt-in `--enable-shell-commands` allowlist and flag rejection tests.
- [`tests/stress_test.py`](tests/stress_test.py): Security headers, PIN brute-force lockout, remote actions, and 30-worker concurrent frame capture load test.
- [`tests/test_live_system.py`](tests/test_live_system.py): Live project discovery, sandboxed project structure check, transcript retrieval, and cross-IDE prompt dispatch.
- [`tests/test_multi_project_chats.py`](tests/test_multi_project_chats.py): Multi-project chat ingestion and conversation isolation.
- [`tests/test_surgical_overhaul.py`](tests/test_surgical_overhaul.py): Token persistence, IDE detection, `/api/inbox` ack flow, `ASK_QUESTION` + `tool_calls`, workspace resolution, hotkeys, and `cwd` execution.

---

## Repository Structure

```text
pulsebridge/
├── .github/workflows/ci.yml   # GitHub Actions CI (Rust, Web, MCP, Extension, Docs)
├── pulsebridge-server/        # Rust backend (Axum 0.7, v2.1.1)
│   ├── Cargo.toml
│   └── src/
│       ├── main.rs            # Server startup, CLI flags, strict CORS, static serving
│       ├── api.rs             # REST handlers, QR auth gating, sandboxed structure tree
│       ├── auth.rs            # Constant-time PIN, 24h TTL tokens, HTTP/WS rate limiters
│       ├── capture.rs         # Win32 HALFTONE GDI screen grabber & 150ms frame cache
│       ├── ingest.rs          # Event ingestion & remote action REST handlers
│       ├── models.rs          # Wire payloads & telemetry structs
│       ├── remote_action.rs   # Win32 input/clipboard, direct IDE & allowlist execution
│       ├── state.rs           # Shared state, /api/inbox queue & WebSocket event bus
│       ├── system_telemetry.rs# Host RAM, battery, network & IDE window detector
│       ├── workspace.rs       # Canonicalized workspace roots & conv_id validation
│       ├── watchers/          # Transcript & workspace watchers (Antigravity, Cursor, VS Code)
│       └── ws.rs              # Authenticated WebSocket streaming & per-IP auth lockout
├── pulsebridge-web/           # React 19 + TypeScript + Tailwind v4 PWA (v2.1.1)
├── pulsebridge-mcp/           # Model Context Protocol stdio server (v2.1.1)
├── pulsebridge-extension/     # VS Code / Cursor companion extension (v2.1.1)
├── scripts/                   # start-bridge.bat, start-bridge.ps1, setup.ps1
├── tests/                     # Python SecOps, stress, and E2E verification suites
├── ARCHITECTURE.md            # System architecture specification
├── SECURITY.md                # Security policy and audit control details
└── README.md                  # Documentation and quickstart
```

---

## License

PulseBridge is open-source software licensed under the [MIT License](LICENSE).

---

## Links

- **PulseBridge Showcase & Mobile Simulator:** [https://infinitytechstack.uk/pulsebridge](https://infinitytechstack.uk/pulsebridge)
- **Cursor IDE & MCP Academies:** [Cursor Academy](https://infinitytechstack.uk/cursor-academy) · [MCP Academy](https://infinitytechstack.uk/mcp)
- **Systems Portfolio:** [https://infinitytechstack.uk/consulting](https://infinitytechstack.uk/consulting)
