---
name: smartpatch
description: >-
  Use this skill whenever bundling project context, applying patches from Web AI, checking milestones, or rolling back changes via SmartPatch MCP tools.
---

# SmartPatch MCP Workflow

Use the `smartpatch` MCP tools for zero-token-waste context packaging and deterministic SHA-256 transactional code patching.

## Standard Web AI Handoff Loop

1. **Understand Request & Select Two-Slot Context (`smartpatch_detect` + `smartpatch_suggest_outlines`)**
   - Understand the user's goal and inspect relevant project files (using `smartpatch_detect(project_root)` and targeted searches/reads) so you understand exact relative paths, symbols, and data flow.
   - **Slot 1 (`full_files` — Primary & Required Context)**: Include all files the Web AI will edit **plus** any tightly coupled files the Web AI *must* read verbatim to write accurate code and exact `<<<< SEARCH` anchors (prefer slightly thorough over missing critical context).
   - **Slot 2 (`outline_files` — Broad Context, Token Saver)**: Push wider surrounding/related files (imported modules, IPC/API layers, types, sibling components) into `outline_files` (or call `smartpatch_suggest_outlines` / set `auto_suggest_outlines: true`) so the Web AI sees only function/class/struct/type signatures and understands the broader architecture without wasting tokens.

2. **Bundle Compact `.txt` + Optional Visual PDF (`smartpatch_bundle`)**
   - Call `smartpatch_bundle` with:
     - `project_root`: absolute path to the workspace
     - `full_files`: Slot 1 files (verbatim)
     - `outline_files`: Slot 2 files (symbol outlines only; or set `auto_suggest_outlines: true`)
     - `include_tree`: `true` (default — writes `WWtxt/BundleTree.txt` and builds `prompt_text` as `Tree + Prompt V4.0`)
     - `images`: optional list of plot/screenshot paths, globs (e.g. `outputs/plots/*.png`), or `{ "path": "...", "note": "..." }` objects to compile into `WWtxt/VisualBundle.pdf`
     - `max_bundle_kb`: optional split threshold per output file in KB (default `2048` KB for single-file Web AI upload; pass e.g. `200` when the user asks to split into smaller parts)
     - `output_mode`: `"wwtxt"` (default)
   - If `status == "secrets_blocked"`, inspect `secrets_found` and re-call with `secret_action: "redact"` (never leak raw credentials).
   - The response returns `absolute_file_path` (e.g., `<project>/WWtxt/CodeBundle_Merged.txt`), `tree_file_path` (`<project>/WWtxt/BundleTree.txt`), optional `visual_pdf_path` (e.g., `<project>/WWtxt/VisualBundle.pdf`), `token_estimate`, `file_counts`, `tree_text`, and `prompt_text`.

3. **Craft Context-Rich Handoff Prompt & Execute (`smartpatch_web_execute` — Preferred)**
   - **Replaces manual `/web-ai-handoff`**: Never pass a vague one-liner as `prompt`. Synthesize a clear, self-contained Work Request prompt for the Web AI:
     - Cite the exact **relative paths** of relevant Slot 1 (to modify/anchor) and Slot 2 (outline reference) files.
     - Explain the relevant architecture/data flow, design/UX goals, concrete implementation requirements, constraints, and edge cases.
     - For code containing URLs or fences, remind Web AI not to emit nested triple backticks or Markdown `[url](url)` links inside the single `plaintext` block.
   - Call `smartpatch_web_execute(project_root, provider="gemini", prompt="<context-rich work request>")`. By default (`include_tree: true`, `include_elite_prompt: true`), SmartPatch automatically prepends `WWtxt/BundleTree.txt` + verbatim Elite V4.0 single-block protocol before your `prompt` (no need to paste `tree_text` manually), switches Gemini to **`Neon`** by default (overridable via `model` or `SMARTPATCH_GEMINI_MODEL`), attaches `WWtxt/CodeBundle_Merged.txt` (+ `WWtxt/VisualBundle.pdf` if present), waits dynamically for streaming completion in Chrome, and writes the patch to the OS clipboard + `WWtxt/LastWebPatch.txt`.
   - The bridge automatically reuses `C:\ChromeDevData` if present (or `%USERPROFILE%\.smartpatch\chrome-profile` otherwise, overridable via `SMARTPATCH_CHROME_PROFILE` or `profile_dir`).
   - On first use, if `smartpatch_web_execute` returns `status == "auth_required"`, call `smartpatch_web_execute(project_root, login_only=true)` so the user can sign in once in Chrome, then retry.
   - Only fall back to Browser Subagent manual upload/copy if `smartpatch_web_execute` is unavailable or fails with `bridge_not_found`.

4. **Apply Deterministically (`smartpatch_apply`)**
   - Sanity-check `patch_bytes` and `summary` from `smartpatch_web_execute`. If `patch_bytes` looks unusually small or `summary` is empty, run `smartpatch_apply(project_root, from_clipboard=true, dry_run=true)` and inspect `WWtxt/LastWebPatch.txt` before applying.
   - Call `smartpatch_apply(project_root, from_clipboard=true, note="<short milestone note>")` so the full code payload bypasses the Agent context window and saves tokens.
   - Use the `payload` string parameter only as a fallback when clipboard copy is unavailable.
   - If `failed_hunks_count > 0`, send ONLY the compact surgical `failures` JSON from the response back to Web AI to regenerate the failed hunk(s), then copy and re-run `smartpatch_apply`.

5. **Verify or Roll Back (`smartpatch_status` / `smartpatch_rollback`)**
   - Always run real project checks/tests after applying (`cargo test`, `pnpm check`, etc.) and verify test assertions are genuine (not placeholder checks).
   - Call `smartpatch_status(project_root)` to inspect recent `#N` milestones and check external disk drift.
   - If a patch breaks the build or needs to be undone, call `smartpatch_rollback(project_root, to="#N", before=true)` (automatic backup is created under `WWtxt/Backups/SafetySnapshots/`).

## Operational Lessons & Guardrails

- **Profile Lock (`C:\ChromeDevData`)**: Never run external Chrome/Playwright scripts on `C:\ChromeDevData` at the same time as `smartpatch_web_execute`, or Chromium will abort with `ProcessSingleton` lock error.
- **Bridge DOM Completion**: `web_bridge.mjs` checks visible Stop/thinking indicators + visible footer actions (`isElVisible`) + `Summary:` line before closing Chrome; if Gemini ever changes UI selectors and truncates a response, inspect `WWtxt/LastWebPatch.txt` and tune `web_bridge.mjs` (both `packaging/plugin/smartpatch/bridge/web_bridge.mjs` and `%USERPROFILE%\.gemini\config\plugins\smartpatch\bridge\web_bridge.mjs`).
- **Plugin Updates on Windows**: Changes to `SKILL.md` or `web_bridge.mjs` apply immediately once synced to `%USERPROFILE%\.gemini\config\plugins\smartpatch\`. Rebuilding `smartpatch-mcp.exe` via `packaging/plugin/install-plugin.ps1` requires closing Antigravity (or disabling the `smartpatch` plugin) so Windows releases the `.exe` lock.
