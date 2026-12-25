# LFEM — Local-first File Encryption & Key Management

[简体中文](README.md) | **English**

**Full-stack Rust · Native desktop · Offline by default** — file encryption, OpenPGP interoperability, a hardware-key-protected vault, and tamper-evident auditing, all inside one Windows native app that stays offline unless you explicitly click "Get updates" in About to query GitHub Releases.

LFEM drives both the `lfem` command-line tool and the GPUI desktop app `lfem-desktop` from a single Rust core: files are encrypted and decrypted on the local machine only, with no accounts, cloud services, or browser engine. It is built for individuals and teams protecting sensitive files, and it ships auditable format specifications, a threat model, and test evidence that stand up to scrutiny.

> Security boundaries, attacker model, residual risk: [`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md)
> Format specification, test matrix, fuzzing and audit guide: [`docs/AUDIT.md`](docs/AUDIT.md)
> Desktop design system: [`docs/DESIGN_SYSTEM.md`](docs/DESIGN_SYSTEM.md) · Internationalization: [`docs/I18N.md`](docs/I18N.md) · Desktop build guide: [`apps/desktop/README.md`](apps/desktop/README.md)
>
> _Project documentation under `docs/` is currently written in Simplified Chinese._

---

## Why LFEM

### 1. Local-first, with a single user-initiated network egress

- Offline by default: no accounts, no cloud sync, no telemetry, no automatic update checks. Startup, encryption, decryption, the Vault, and auditing make no network requests at all, and the status bar permanently reads "local offline computation · files never uploaded".
- The only network egress is the **Get updates** button in About: only after you click it, the app calls `https://api.github.com/repos/wwwergf/lfem/releases/latest` through system WinHTTP to read Release version metadata (new version / up to date / failure reason). **No files, passphrases, or keys are ever uploaded.** The repository is public, so anonymous checks work; for rate limits or a private fork, set a read-only token in the `LFEM_GITHUB_TOKEN` environment variable (sent only in that request's header, never written to disk or logs); `LFEM_UPDATE_REPO` can point the check at another repository for testing or fork builds.
- Files, passphrases, and key material only ever move between local memory and local disk. The config directory defaults to `%APPDATA%\LFEM` (override with `LFEM_HOME`).

### 2. Full-stack Rust, native instead of a web shell

- Everything from cryptography and file formats to the UI is written in Rust. The desktop app is built on **GPUI 0.3 + DirectX 11** with **no WebView, Electron, Tauri, or JavaScript runtime** — there is no browser sandbox to escape, and no browser to bundle.
- Lean footprint: the release binaries are roughly 15 MB for `lfem-desktop.exe`, 2 MB for `lfem.exe`, and 1.7 MB for `lfem-fuzz.exe`.
- CLI and desktop share a single core library, so behavior, format, and security policy can never drift apart.

### 3. A modern streaming encryption container (LFEM v3)

- **Argon2id + chunked AES-256-GCM**: Argon2id defaults to 64 MiB / t=3 / p=1, with fast (16 MiB), paranoid (256 MiB), and PBKDF2-SHA256 600k compatibility profiles. Symmetric options include AES-256/192/128-GCM.
- **No size limit, O(1) memory**: encryption and decryption stream chunk by chunk; chunk size is configurable from 4 KiB to 16 MiB (desktop presets: 64 KB / 256 KB / 1 MB / 4 MB). Cancellation and failure cleanup are supported and never leave a half-written plaintext or temp file behind.
- **Rearrangement, truncation, and cross-container chunk transplants are rejected**: every chunk nonce is bound to its sequence number and the final-chunk flag, and the AAD commits to the whole header hash. The trailing footer carries the chunk count, plaintext byte count, and whole-file content hash; decryption verifies everything at the end and rejects any trailing bytes.
- **Defensive against untrusted input**: headers are treated as hostile until validated — field ranges and KDF parameter bounds are checked first (preventing memory bombs). "Unsupported by this generation" and "corrupted/tampered file" use distinct error codes (`E_UNSUPPORTED` vs `E_FORMAT`), so callers can suggest an upgrade instead of falsely reporting corruption.
- **Compression happens before encryption** (DEFLATE), with an optional compress-then-encrypt flow (length side-channel bounds are covered in the threat model).

### 4. One file, three ways to open it

| Encryption mode | Who can open it | Notes |
| --- | --- | --- |
| Passphrase | Anyone holding the passphrase | Argon2id derives the content encryption key (CEK) |
| Public key (multiple recipients) | Anyone holding a matching private key | Auto-detects RSA-OAEP-SHA256 (OpenPGP RSA `.asc` or PEM) and ECDH-P256 + HKDF-SHA256 (PEM) |
| Hybrid | Passphrase holder **or** any recipient | The same random CEK is wrapped both by the passphrase and by each recipient's public key |

The desktop app detects `.lfem` containers and OpenPGP messages by magic bytes; containers try the passphrase and private-key paths according to `key_mode`, falling back to the private-key path when the passphrase is wrong.

### 5. Interoperable with GnuPG

Built-in **OpenPGP subset**: ASCII Armor (CRC-24, streaming encode/decode), old and new packet formats with partial lengths, S2K, v4 keys and subpackets, RSA 2048/3072/4096 key generation, PKESK, SKESK, SEIPD v1 (AES-128/192/256 + CFB-128 + MDC), ZIP literal data, and detached signatures v4 (RSA + SHA-256/384/512).

- All 4 bidirectional interoperability tests with **GnuPG 2.4.9** pass: GPG key → LFEM parse/encrypt; LFEM-generated key → GPG import/encrypt → LFEM decrypt; symmetric passphrase both ways; detached signatures both ways.
- Security policy is strict by default: SHA-1 self-signatures/bindings are rejected, RSA keys under 2048 bits are rejected, and expiration checks are mandatory. For legacy material, opt in explicitly (`--allow-legacy-sha1` / `--allow-weak-rsa` / `--allow-expired`); a security notice is printed to stderr.

### 6. The envelope-encrypted Vault

The Vault never simply stores "a private key encrypted with a passphrase". Instead, a **32-byte random master key (MK)** that exists only in memory while unlocked encrypts every entry, and multiple KEK envelopes protect the MK:

```
Envelope A: master passphrase ── Argon2id ────────────► KEK_pw ─┐
Envelope B: Windows Credential Manager random 32B KEK ──────────┼─► AES-256-GCM wraps MK
Envelope C: DPAPI-protected KEK ────────────────────────────────┤
Envelope D: WebAuthn PRF output ── HKDF-SHA256 ──► KEK_w ───────┘
```

- **Several keys open the same lock**: passphrase, OS credential manager, DPAPI, and hardware-key envelopes back each other up — any single one unlocks the Vault.
- **Metadata is authenticated too**: the AAD of envelopes and entry ciphertexts binds `vault_id`, entry id, name, category, timestamps, and rotation/revocation status; changing any field breaks unsealing or retrieval.
- **Operable key lifecycle**: add, rename, rotate (old entries are kept as read-only `rotated` for traceability), and revoke (immediately unreadable, returns `E_REVOKED`). The `generation` counter increases monotonically for freshness checks.
- **Idle auto-lock**: 900 seconds by default; the desktop app checks on a 120 ms heartbeat and shows a countdown. On lock, the in-memory master key is discarded.
- **Concurrency safety**: disk writes take a cross-process cooperative lock and verify the generation counter, refusing to overwrite when another instance wrote concurrently. Temporary files use exclusive random names and atomic replacement.

### 7. Hardware key as root of trust (WebAuthn PRF)

- Registration and assertion go through the native Windows `webauthn.dll`, degrading gracefully across API versions for older systems.
- The authenticator's **PRF output is run through HKDF-SHA256 to derive a KEK** that unseals the Vault master key — **the private key inside the hardware never leaves the authenticator**.
- Verification covers `rpIdHash`, UP/UV, `challenge`, `origin`, the ES256 signature, credential ID match, and monotonic signature counter, resisting cloning and replay. Only public data is stored locally (credential ID, COSE public key, AAGUID, sign_count, etc.), and the entire record is encrypted at rest with DPAPI.
- A full loop has been verified on real hardware: register → restart → unlock with the hardware key (`sign_count` increments, audit records `via:"webauthn-prf"`), with a salt-swap control confirming the raw PRF salt is in effect.

### 8. Tamper-evident audit log

- `audit.jsonl` is a SHA-256 hash chain: each record commits to the previous hash and to every canonicalized field (length-prefixed encoding, eliminating field-concatenation ambiguity). Editing any field, deleting a middle line, or reordering is caught by `lfem audit verify`.
- **Vault anchoring**: `vault anchor` writes the current `{entries, head_hash}` into the Vault, and anchors only ever accumulate. Even if the log is truncated or rolled back, any anchor you hold exposes it.
- Covers vault lifecycle, WebAuthn register/unlock/remove, passphrase and envelope changes, key export, and other critical operations. Streaming JSONL verification runs in O(1) memory with hard caps on record count, line length, and file size.
- Honest boundary: a local anchor cannot stop whole-machine rollback; high-assurance deployments should send anchors off-box (USB stick, ticket, another machine).

### 9. Large-file and integrity tools

- Streaming SHA-256, plus a **chunked Merkle tree** (1 MiB leaves by default, configurable 1 B–64 MiB; domain-separated hashing, odd nodes promoted, fixed root for empty input).
- O(log N) memory incremental folding and **inclusion proof** generation / independent verification (proof depth capped at 64, out-of-range parameters rejected).

### 10. A native desktop experience

`lfem-desktop` is a GPUI shell designed from scratch, not a CLI wrapped in a window:

- **Two-pane layout**: a 32 px merged top bar (image logo, five text menus, glossary, window buttons) + a 232 px left sidebar (Encrypt / Decrypt / Vault / Audit / Log, collapsible to a 56 px icon rail with persisted state) + main workspace + status bar.
- **Progressive disclosure**: the options card shows only "Method / Format" by default and tucks the rest under "Advanced options…", filtered by the selected format (LFEM-only parameters are hidden under OpenPGP).
- **File queue**: add files by drag-and-drop or the system file dialog (recursive folders, 3000-file cap, automatic dedupe). Each row shows type, size, status, progress, speed, and ETA; cancel, retry, reveal-in-folder, and status filters are supported. Existing outputs are never overwritten — a numeric suffix is appended automatically.
- **Result drawer**: batch results, errors, and verification details appear in a bottom drawer of the main pane, ready to copy or archive; Esc closes layer by layer.
- **One-screen onboarding**: the first launch presents a single screen of core promises; revisit it any time via "Help → Quick start…".
- **Complete modal family**: encrypt options, key generation/inspection, tools, about, glossary, and more share one centered narrow-card pattern. Vault, Audit, and Log are persistent main-pane views rather than modals.
- **"Get updates" in About**: one click queries the latest GitHub Release and shows the result inline (checking / up to date / new version with a View release button / failure reason). This is the app's only network operation.
- Light/dark themes, disable-able motion (`reduce_motion` skips frames entirely), instant zh-CN / en-US switching (857×2 entries), custom-drawn inputs with selection and IME support, file-row context menus and `Shift+F10`, tiered destructive actions with undoable deletion, and inline errors next to the field that caused them.
- Windows integration: native file dialogs, Credential Manager, DPAPI, and HKCU context-menu entries (no admin rights required, clean uninstall). The GUI subsystem starts with **no black console window**.
- Both the in-app logo and the exe / taskbar icon are embedded (theme-aware transparent-background logos for light/dark, and a multi-size `.ico` resource compiled into the exe).

### 11. Engineering discipline turned into executable guardrails

- **39 source guards** encode design constraints: colors, type, radii, and shadows may only come from theme tokens; motion may only use declarative slots; strings may only come from the bilingual dictionary; overlays must return focus; drop listeners must be attached to the correct element; logo assets and the exe icon must be the specified files. Conventions fail the test suite the moment they are broken.
- **207 automated tests pass**, and `cargo check --workspace --all-targets` is warning-free: core algorithms 94, GnuPG interop 4, platform 15 (including 5 for update parsing / validation / version comparison), CLI 11, i18n 7, desktop 73 (including 39 guards), fuzzer self-test 3.
- **Deterministic fuzzer**: 10 parser targets, a public corpus builder, and replayable crash samples. A self-audit fixed one multi-byte Armor panic; three re-run rounds totaled **124,600 executions with zero crashes**.
- **Closed-loop security audit**: a systematic audit on 2026-12-24 found 17 issues (4 High/Medium + 13 Low), all fixed with 29 new regression tests covering path traversal, temp-file races, audit length limits, credential-record integrity, file-lock concurrency, and CLI hardening.
- **Docs kept in sync with the implementation**: format spec, threat model, security audit, design system, i18n plan, and test matrix can all be verified independently.

---

## Feature overview

| Capability | What you can do |
| --- | --- |
| File encryption | Passphrase / public key (multi-recipient) / hybrid; streaming chunked AES-256/192/128-GCM; compress-then-encrypt or encrypt directly; format auto-detection; tamper and truncation resistance |
| OpenPGP | Generate RSA keys; public-key/passphrase encrypt & decrypt; detached sign & verify; interoperable with GnuPG 2.x |
| Vault | Master passphrase / Windows Credential Manager / DPAPI / WebAuthn PRF envelopes; add, rotate, revoke, export entries; auto-lock |
| Hardware key | Register / unlock / remove a WebAuthn platform credential; PRF-derived KEK never written to disk or logs |
| Audit | Append-only JSONL hash chain + Vault anchoring; full-chain and streaming verification |
| Integrity | Streaming SHA-256; chunked Merkle root and inclusion proof generation/verification |
| Automation | Full-feature CLI, stable exit codes, `--json` output, cancellable tasks with failure cleanup |
| Desktop | GPUI + D3D11 native UI, 4-state drag feedback, queue progress/ETA, result drawer, bilingual UI, light/dark themes, context menus |
| Security testing | 207 tests, 39 source guards, 10-target fuzzer, zero `unsafe` in the core library, pure-Rust parsers |
| Get updates | On-demand GitHub latest-Release query from About; shows the new version and opens the Release page; never downloads or auto-installs |

---

## Project layout

| Path | Artifact | Responsibility |
| --- | --- | --- |
| `crates/lfem-core` | library | Pure algorithms: LFEM v3 container, streaming AEAD & KDF, Merkle tree & proofs, OpenPGP subset, Vault, audit chain, WebAuthn verification & PRF derivation, file locks |
| `crates/lfem-platform` | library | Windows platform calls: Credential Manager, DPAPI, HKCU context menu, config paths, native `webauthn.dll` wrapper, `winhttp.dll` update check (the only network egress) |
| `crates/lfem-i18n` | library | Zero-dependency string catalog (std only): 857 zh-CN and 857 en-US entries, compiled in, with detection/interpolation/fallback |
| `crates/lfem-cli` | `lfem.exe` | All subcommands: container / integrity / OpenPGP / Vault / audit / context menu |
| `crates/lfem-fuzz` | `lfem-fuzz.exe` | Deterministic mutation fuzzer (10 parser targets; corpus/crash/digest written to disk) |
| `apps/desktop` | `lfem-desktop.exe` | GPUI 0.3 + D3D11 native desktop shell, theme/motion/component kit, guard tests and design system |
| `tools/shader-precompile` | small tool | Precompiles GPUI shaders via `d3dcompiler_47.dll` when no Windows SDK is installed |

Dependency direction is clean: `lfem-core` makes no OS calls; platform differences are confined to `lfem-platform` and `apps/desktop`; the CLI, desktop app, and fuzzer all depend only on the core library.

---

## Getting started

Requirements: **Windows 10/11 x64** and a stable Rust toolchain. The repo's `.cargo/config.toml` routes build artifacts to `E:/lfem-build` (a convention from the original author's machine); edit or remove that section to use the default `target/`.

```bash
# Build core + CLI + fuzzer + shader tool (the default set excludes the GPUI desktop app)
cargo build --release

# CLI artifacts
E:/lfem-build/target/release/lfem.exe --help

# Desktop app (precompile GPUI shaders first — see apps/desktop/README.md)
cargo build --release -p lfem-desktop
E:/lfem-build/target/release/lfem-desktop.exe
```

> The desktop exe/taskbar icon is compiled from `icon.rc` by `apps/desktop/build.rs` (the GNU toolchain needs `windres` on PATH; the MSVC toolchain needs `rc.exe`).

### CLI quick tour

```bash
# 1) Passphrase encrypt / inspect / decrypt (streaming, no size limit)
lfem encrypt report.docx --passphrase-file pw.txt          # → report.docx.lfem
lfem inspect report.docx.lfem --json
lfem decrypt report.docx.lfem --passphrase-file pw.txt

# 2) Integrity: streaming SHA-256, chunked Merkle root and inclusion proof
lfem merkle big.iso --leaf-size 1048576 --witness 3 --json > proof.json
lfem proof-verify --root <hex> --leaf <3rd-leaf file> --proof proof.json

# 3) OpenPGP (interoperates both ways with GnuPG 2.x)
lfem pgp keygen --uid "Wang <wang@example.com>" --passphrase s3cret \
     --out-public wang.pub.asc --out-secret wang.sec.asc
lfem pgp encrypt note.txt --to wang.pub.asc -o note.txt.asc
lfem pgp decrypt note.txt.asc --key wang.sec.asc --passphrase s3cret
lfem pgp sign note.txt --key wang.sec.asc --passphrase s3cret --sig note.txt.sig
lfem pgp verify note.txt --sig note.txt.sig --key wang.pub.asc

# 4) Vault: multi-envelope key store + audit anchoring
lfem vault create --passphrase-file pw.txt
lfem vault add-kek --os --label "Windows Credential Manager" --passphrase-file pw.txt
lfem vault add-key "deployment signing key" --material wang.sec.asc --passphrase-file pw.txt
lfem vault list
lfem vault anchor --passphrase-file pw.txt
lfem audit verify

# 5) Windows context menu (HKCU, no admin required, clean uninstall)
lfem menu install
lfem menu status
lfem menu uninstall
```

Exit codes: `0` success; `2` usage error; `3` authentication/passphrase error; `4` locked; `5` revoked/trust failure; `130` cancelled; `1` other.

### Tests and fuzzing

```bash
cargo test --workspace              # 207 tests (core, interop, platform, CLI, i18n, desktop, fuzz self-test)
cargo test -p lfem-desktop guards   # 39 design & i18n source guards
cargo check --workspace --all-targets

lfem-fuzz --list                    # list the 10 parser targets
lfem-fuzz --iters 1500              # quick regression across all targets
lfem-fuzz --target armor --iters 4000
lfem-fuzz --target armor --replay <sample.bin>
```

---

## Security design at a glance

| Topic | Approach |
| --- | --- |
| File encryption | Argon2id derives the CEK; HKDF separates the encryption key from the nonce prefix; each chunk's nonce and AAD bind its sequence number, the final-chunk flag, and the header hash; the footer carries the whole-file content hash |
| Public-key wrapping | RSA-OAEP-SHA256 / ECDH-P256 + HKDF-SHA256; per-recipient envelopes; hybrid mode shares one CEK |
| Vault | Random master key MK encrypts entries; multiple KEK envelopes (passphrase / Credential Manager / DPAPI / WebAuthn PRF); AAD binds all metadata |
| Hardware key | Private key never leaves the authenticator; PRF → HKDF-SHA256 → KEK; monotonic signature counter; only public records stored, encrypted with DPAPI |
| Audit | SHA-256 hash chain + Vault anchors; `schema` versioning; streaming verification in O(1) memory |
| Memory & temp files | Sensitive intermediates are zeroized early via `Zeroizing`; temp files use exclusive random names, atomic replace, and failure cleanup; decrypted output never escapes the input directory by default |
| Parser surface | No WebView or JS runtime; pure-Rust parsers plus fuzzing; hard caps on KDF parameters and header lengths |
| Downgrade & policy | Weak algorithms, short keys, and expired certificates are rejected by default; compatibility switches must be explicit and are logged; unknown enum values are rejected rather than guessed (`E_UNSUPPORTED`) |
| Network & updates | Only the user-clicked Get updates action in About contacts `api.github.com` via WinHTTP; TLS is verified by the OS; responses are capped at 512 KiB and validated as untrusted JSON; Release links must use the `https://github.com/` prefix; tokens come from the environment only |

Cryptographic primitives come from RustCrypto (`aes-gcm`, `argon2`, `pbkdf2`, `rsa`, `p256`, `sha2`, `hmac`, `hkdf`, `zeroize`, and friends).

---

## Known boundaries (stated honestly)

- **Metadata**: the container header may carry the original filename, modification time, and size (optional); ciphertext length and timing are visible to observers. Compress-then-encrypt does not hide plaintext length, so a CRIME-like length side channel exists — low risk when encrypting whole files.
- **OpenPGP is a subset**: RSA only (PKCS#1 v1.5 encryption + v4 signatures), AES-CFB/MDC, ZIP. No ECC/EdDSA, AEAD packets, v5/v6 keys, or X.509/SMIME. Generated keys are single master keys, and the secret-key packet S2K is weaker than Argon2id — for long-term use, prefer importing keys generated by GnuPG.
- **Locks and anchors are advisory**: the Vault and audit cross-process locks can reject concurrent writes from another LFEM instance, but they are not kernel-enforced mandatory locks. A local Vault anchor cannot prevent whole-machine rollback; send anchors off-box for high-assurance scenarios.
- **Memory boundary**: unlocked master/private keys live in process memory. `zeroize` can only scrub discarded buffers; it cannot defend against a same-user debugger or hibernation dumps. Passphrases passed on the clipboard or command line may be observed by same-machine observers (the CLI warns on plaintext passphrase arguments).
- **WebAuthn environment dependency**: PRF requires Windows API ≥ v8, and some Windows Hello assertions may not return PRF output (clear error, suggesting passphrase or OS KEK instead). System security prompts cannot be automated, so related checks need manual verification. The cause of the desktop process exiting after a successful WebAuthn unlock has not been pinned down yet and is still under investigation.
- **Delivery form**: no installer, code signing, or auto-update yet (Get updates only queries and displays the latest GitHub Release version and offers a link to the Release page — it never downloads or installs anything); no `cargo audit` / SBOM archive; fuzzing is not coverage-guided yet (no libFuzzer / Sanitizer Coverage target).
- **GUI framework**: GPUI 0.3's upstream API is still evolving quickly; the shell's custom-drawn inputs (caret, selection, UTF-16 indexing, IME) deserve focused attention during audits.

See [`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md) §7 and [`docs/AUDIT.md`](docs/AUDIT.md) §8 for the full lists.

---

## Documentation

| Document | Contents |
| --- | --- |
| [`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md) | Assets and security goals, trust boundaries, key hierarchy, attacker model, threat/mitigation mapping, residual risks |
| [`docs/AUDIT.md`](docs/AUDIT.md) | Format and cryptography spec, platform layer notes, test matrix, fuzzing results, external audit guide, version compatibility matrix |
| [`docs/SECURITY_AUDIT_2026-12-24.md`](docs/SECURITY_AUDIT_2026-12-24.md) | Audit findings, remediation records, and regression test list |
| [`docs/DESIGN_SYSTEM.md`](docs/DESIGN_SYSTEM.md) | Desktop design system: color/typography/spacing/radius/shadow/motion tokens, component specs, accessibility & acceptance checklist, 39 guard cross-reference |
| [`docs/I18N.md`](docs/I18N.md) | Localization approach, string conventions, detection & fallback chain, string guards |
| [`docs/UI_REFRESH_PLAN.md`](docs/UI_REFRESH_PLAN.md) | UI remediation and iteration history |
| [`apps/desktop/README.md`](apps/desktop/README.md) | Desktop architecture, build steps (GPUI shader precompilation), UI regions and interactions |

## Project status

- Version `0.3.0`, targeting Windows 10/11 x64. Core capabilities, CLI, desktop app, and the test suite are all implemented and verified.
- `cargo test --workspace`: **207 passed**; `cargo test -p lfem-desktop`: **73 passed** (including 39 guards); `cargo check --workspace --all-targets`: zero warnings.
- License: MIT (full text in [`LICENSE`](LICENSE); the `license` field in `Cargo.toml` also reads MIT).
