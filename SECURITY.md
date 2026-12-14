# PulseBridge Security & Zero-Trust Governance Policy

PulseBridge provides local and tunneled monitoring and bidirectional control for AI engineering workstations. Because PulseBridge handles remote telemetry, input simulation, and optional allowlisted command execution, authentication, sandboxing, and origin validation are enforced by default.

This document outlines the security architecture, vulnerability disclosure policy, threat model, and implemented controls in v2.1.0.

---

## Table of Contents
1. [Supported Versions](#supported-versions)
2. [Reporting a Vulnerability](#reporting-a-vulnerability)
3. [Zero-Trust Security Architecture](#zero-trust-security-architecture)
4. [Security Controls & Remediations](#security-controls--remediations)
5. [Automated Verification & Test Matrix](#automated-verification--test-matrix)
6. [Operational Hardening Best Practices](#operational-hardening-best-practices)

---

## Supported Versions

Only the latest release on the `main` branch receives active security updates and vulnerability patches.

| Version / Branch | Supported | Security Status |
| :--- | :---: | :--- |
| `main` (v2.1.0) | Yes | Hardened (v2.1.0 Audit Complete) |
| `< 2.1.0` | No | Superseded |

---

## Reporting a Vulnerability

If you discover a security issue in PulseBridge:

1. **Do NOT open a public GitHub issue.**
2. Send a confidential report to `security@infinitytechstack.uk` or open a private GitHub Security Advisory via [Repository Security Advisories](https://github.com/ModernOps888/pulsebridge/security/advisories/new).
3. Include:
   - Affected component (`pulsebridge-server`, `pulsebridge-web`, `pulsebridge-mcp`, or `pulsebridge-extension`).
   - Reproduction steps or Proof of Concept (PoC).
   - Impact assessment and suggested remediation.
4. **Response Timeline**:
   - Initial acknowledgement: within 24 hours.
   - Triage and severity assessment: within 48 hours.
   - Patch release target: within 7 business days for critical issues.

---

## Zero-Trust Security Architecture

```text
                         PULSEBRIDGE SECURITY PERIMETER
+------------------------------------------------------------------------+
| UNTRUSTED CALLERS (LAN / TUNNEL / WEB / EXTENSION)                     |
+-----------------------------------+------------------------------------+
                                    |
                        [Physical Socket Peer IP]
                                    v
+------------------------------------------------------------------------+
| 1. KERNEL-LEVEL RATE LIMITER (Axum ConnectInfo<SocketAddr>)            |
|    - Tracks physical TCP peer IP (anti-spoofing).                      |
|    - 5 invalid PIN or WS auth attempts -> 300-second IP lockout.       |
+-----------------------------------+------------------------------------+
                                    |
                                    v
+------------------------------------------------------------------------+
| 2. CONSTANT-TIME PIN AUTH & SINGLE-SESSION TOKEN LIFECYCLE             |
|    - constant_time_compare XOR slice evaluation.                       |
|    - Issues random UUIDv4 tokens with 24h TTL; stale tokens purged on  |
|      startup and cleaned up on graceful shutdown (owner-only ACLs).    |
+-----------------------------------+------------------------------------+
                                    |
                                    v
+------------------------------------------------------------------------+
| 3. MANDATORY ROUTE GATING (verify_auth)                                |
|    - All API routes (/api/auth/qr, /api/status, /api/telemetry,        |
|      /api/chat, /api/projects, /api/project/structure, /api/inbox,     |
|      /api/ingest/*, /api/action/*, /api/preview/frame) require auth.   |
|    - Prefers Authorization: Bearer header; WS uses auth frame/header.  |
|    - Strict CORS: exact URL scheme + host match only.                  |
+-----------------------------------+------------------------------------+
                                    |
                                    v
+------------------------------------------------------------------------+
| 4. SANDBOXED EXECUTION & FILESYSTEM BOUNDARIES                         |
|    - Shell execution (ExecuteCommand) is DISABLED by default.          |
|    - Direct binary spawning (no powershell -Command or cmd /C).        |
|    - /api/project/structure & cwd_hint locked to canonicalized         |
|      approved workspace roots; conv_id validated as ^[a-zA-Z0-9_-]{1,128}$ |
+------------------------------------------------------------------------+
```

---

## Security Controls & Remediations

### Summary Matrix

| Control / Finding | CWE Reference | Threat Mitigated | Implemented Control |
| :--- | :--- | :--- | :--- |
| **Route & QR Auth Gating** | [CWE-306](https://cwe.mitre.org/data/definitions/306.html) | Unauthenticated callers invoking actions, reading telemetry, or fetching pairing QR | `verify_auth` enforced on all action, telemetry, project, ingest, inbox, preview, and `/api/auth/qr` endpoints (`401 Unauthorized` when missing/invalid). |
| **Direct Binary Execution & Allowlist** | [CWE-78](https://cwe.mitre.org/data/definitions/78.html) | OS command injection via shell interpreters or dangerous CLI flags | Disabled by default; 1-click `.bat` launchers do not pass `-EnableShellCommands`. When opted in, invokes allowlisted binaries directly (no `powershell -Command` or `cmd /C`), blocks metacharacters and dangerous flags (`--upload-pack`, `--config`, `--script-shell`, `-c`, `-C`, etc.), and enforces `cwd_hint` inside canonicalized approved workspace roots. |
| **Native Clipboard & Direct IDE Spawn** | [CWE-78](https://cwe.mitre.org/data/definitions/78.html) | PowerShell here-string and `cmd /C` injection | Clipboard copy uses Win32 `CF_UNICODETEXT` directly; IDE launcher validates project path against approved roots and spawns IDE binaries directly without `cmd.exe`. |
| **Peer IP Rate-Limiting (HTTP & WS)** | [CWE-290](https://cwe.mitre.org/data/definitions/290.html) | Brute-force PIN guessing or WebSocket token guessing via spoofed headers | Keyed on `ConnectInfo<SocketAddr>`. `CF-Connecting-IP` / `X-Forwarded-For` honored only when peer is loopback. 5 invalid attempts trigger a 300-second lockout (`401 Unauthorized` on `/api/auth/login`, `AuthResponse` rejection + socket close on `/ws`). |
| **Strict CORS URL Validation** | [CWE-942](https://cwe.mitre.org/data/definitions/942.html) | Cross-origin pivoting from spoofed prefixes or arbitrary tunnel subdomains | Parses `Origin` strictly as a URL (`http`/`https`, no `@` userinfo, no path/query). Permits only `localhost`, `127.0.0.1`, `[::1]`, the workstation LAN IP, and the exact configured active tunnel host. |
| **Workspace & Path Sandboxing** | [CWE-22](https://cwe.mitre.org/data/definitions/22.html) | Arbitrary filesystem enumeration or transcript path traversal | `GET /api/project/structure` canonicalizes paths, skips symlinks, and rejects paths outside approved workspace roots (`403 Forbidden`). `conversation_id` is validated against `^[a-zA-Z0-9_-]{1,128}$` (`400 Bad Request` on invalid IDs). |
| **Token Lifecycle & Transport** | [CWE-598](https://cwe.mitre.org/data/definitions/598.html), [CWE-319](https://cwe.mitre.org/data/definitions/319.html) | Stale token reuse, multi-user local file exposure, and URL token leakage | Frontend prefers `Authorization: Bearer` headers and WS `auth` frames, scrubs `?pin=`/`?token=` from browser URL via `history.replaceState`, expires tokens after 24h, purges stale session tokens at startup/shutdown, and restricts `pulsebridge_tokens.json` to owner-only permissions (`0600` / Windows owner DACL). Local LAN uses HTTP/WS; WAN access uses end-to-end TLS via Cloudflare Quick Tunnels. |

---

### Implementation Notes

- **Authentication (`pulsebridge-server/src/api.rs`, `auth.rs`)**:
  - `verify_auth` checks `Authorization: Bearer <token>` first and accepts `?token=<token>` as a legacy fallback for CLI/test clients.
  - `GET /api/auth/qr` requires `verify_auth`; initial pairing QR codes are printed locally in the server terminal stdout.
- **Shell Execution (`pulsebridge-server/src/remote_action.rs`)**:
  - Disabled unless `--enable-shell-commands`, `--allow-shell`, or `PULSEBRIDGE_ENABLE_SHELL=1` is explicitly supplied.
  - When disabled or when a command fails allowlist/flag/workspace validation, `/api/action/remote_prompt` returns HTTP `200` with JSON `{ "success": false, "message": "Security Policy: ..." }` or `{ "success": false, "message": "Security Violation: ..." }`.
- **WebSocket (`pulsebridge-server/src/ws.rs`)**:
  - Supports `Authorization: Bearer` on upgrade or `{ "type": "auth", "payload": { "token": "..." } }` after connect.
  - Telemetry and broadcast streams are gated by `auth_flag`. Unauthenticated connections are closed after 15 seconds. Failed auth attempts are rate-limited (5 failures -> 300s IP lockout + close).
- **Approved Workspace Roots (`pulsebridge-server/src/workspace.rs`)**:
  - Configured dynamically from `PULSEBRIDGE_DIR` / `current_dir()`, `PULSEBRIDGE_WORKSPACE_ROOTS`, and locally discovered IDE project paths. Drive roots (`C:\`, `/`) are never approved as browseable roots.

---

## Automated Verification & Test Matrix

Security and functional behavior are validated via Rust unit tests and Python integration suites:

```powershell
# Rust unit tests & dependency audit
cd pulsebridge-server
cargo test
cargo audit --no-fetch

# Frontend build, lint & audit
cd ..\pulsebridge-web
npm run lint
npm run build
npm audit

# MCP & Extension audits
cd ..\pulsebridge-mcp
node --check index.mjs
npm audit
cd ..\pulsebridge-extension
npm run build
npm audit
```

Against a running `pulsebridge-server` instance:

```powershell
python tests\verify_all.py <PIN>
python tests\adversarial_sec_test.py <PIN>
python tests\test_optin_sandbox.py <PIN>
python tests\stress_test.py 8080 <PIN>
python tests\test_live_system.py <PIN>
python tests\test_multi_project_chats.py <PIN>
python tests\test_surgical_overhaul.py <PIN>
```

---

## Operational Hardening Best Practices

1. **Keep Shell Commands Disabled Unless Needed**: Leave `-EnableShellCommands` off for day-to-day prompt monitoring and hotkey control.
2. **Restrict `PULSEBRIDGE_WORKSPACE_ROOTS`**: Explicitly set `PULSEBRIDGE_WORKSPACE_ROOTS` if you want to limit which workspace directories are browseable or targetable.
3. **Use Encrypted Tunnels for WAN Access**: Route external access through `cloudflared` (HTTPS/WSS) or Tailscale/WireGuard rather than exposing port `8080` directly to the internet.
4. **Rotate Sessions**: Restarting `pulsebridge-server` invalidates all prior session tokens and generates a fresh PIN and cryptographic token.
