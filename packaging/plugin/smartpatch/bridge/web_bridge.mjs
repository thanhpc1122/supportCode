import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import { chromium } from "playwright-core";

const WIN_CHROME_EXE = "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe";
const EXISTING_CHROME_PROFILE = "C:\\ChromeDevData";

const TAG_PATCH = "@@WW" + "_FILE_PATCH:";
const TAG_START = "@@WW" + "_FILE_START:";
const TAG_END = "@@WW" + "_FILE_END:";
const MARKER_SEARCH = "<<<<" + " SEARCH";
const MARKER_REPLACE = ">>>>" + " REPLACE";

const GEMINI_PROMPT_SELECTOR = 'div[contenteditable="true"]';
const GEMINI_SEND_SELECTOR = 'button[aria-label*="Gửi" i], button[aria-label*="Send" i]';
const GEMINI_STOP_SELECTORS = [
  'button[aria-label*="Stop" i]',
  'button[aria-label*="Dừng" i]',
  'button[mattooltip*="Stop" i]',
  'button[mattooltip*="Dừng" i]',
  'mat-icon[data-mat-icon-name="stop"]',
  'mat-icon[fonticon="stop"]',
  'button.stop',
  ".stop-icon",
];

function logStderr(msg) {
  process.stderr.write(`[smartpatch-bridge] ${msg}\n`);
}

function emitJson(obj) {
  process.stdout.write(`${JSON.stringify(obj)}\n`);
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function parseCliArgs(argv) {
  const opts = { inputPath: null, profileDir: null };
  for (let i = 2; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--input" && i + 1 < argv.length) {
      opts.inputPath = argv[i + 1];
      i += 1;
    } else if (arg === "--profile-dir" && i + 1 < argv.length) {
      opts.profileDir = argv[i + 1];
      i += 1;
    }
  }
  return opts;
}

async function readRequestJson(inputPath) {
  if (inputPath) {
    const raw = fs.readFileSync(inputPath, "utf8");
    return JSON.parse(raw);
  }
  const chunks = [];
  for await (const chunk of process.stdin) {
    chunks.push(chunk);
  }
  const raw = Buffer.concat(chunks).toString("utf8").trim();
  if (!raw) {
    throw new Error("Empty JSON request on stdin.");
  }
  return JSON.parse(raw);
}

function resolveProfileDir(cliProfileDir, reqProfileDir) {
  let chosen =
    (cliProfileDir && String(cliProfileDir).trim()) ||
    (reqProfileDir && String(reqProfileDir).trim()) ||
    (process.env.SMARTPATCH_CHROME_PROFILE && process.env.SMARTPATCH_CHROME_PROFILE.trim()) ||
    "";

  if (!chosen) {
    if (fs.existsSync(EXISTING_CHROME_PROFILE)) {
      chosen = EXISTING_CHROME_PROFILE;
    } else {
      chosen = path.join(os.homedir(), ".smartpatch", "chrome-profile");
    }
  }

  fs.mkdirSync(chosen, { recursive: true });
  return chosen;
}

function buildChromeLaunchOptions() {
  const opts = {
    headless: false,
    viewport: null,
    ignoreDefaultArgs: ["--enable-automation"],
    args: ["--start-maximized", "--disable-blink-features=AutomationControlled"],
  };

  if (fs.existsSync(WIN_CHROME_EXE)) {
    opts.executablePath = WIN_CHROME_EXE;
  } else {
    opts.channel = "chrome";
  }
  return opts;
}

async function findVisibleLocator(page, selectors, timeoutMs = 1500) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    for (const sel of selectors) {
      const loc = page.locator(sel).first();
      try {
        if (await loc.isVisible()) {
          return loc;
        }
      } catch {
        // Ignore transient DOM detachment while polling
      }
    }
    await sleep(200);
  }
  return null;
}

async function waitForGeminiComposer(page, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const url = page.url().toLowerCase();
    if (!url.includes("accounts.google.com")) {
      const composer = page.locator(GEMINI_PROMPT_SELECTOR).first();
      try {
        if (await composer.isVisible()) {
          return composer;
        }
      } catch {
        // Ignore transient errors while page hydrates
      }
    }
    await sleep(400);
  }
  return null;
}

async function isGeminiAuthRequired(page) {
  const url = page.url().toLowerCase();
  if (
    url.includes("accounts.google.com") ||
    url.includes("signin") ||
    url.includes("servicelogin")
  ) {
    return true;
  }

  const composer = await waitForGeminiComposer(page, 2500);
  if (composer) {
    return false;
  }

  const signInBtn = await findVisibleLocator(
    page,
    [
      'a[href*="accounts.google.com"]',
      'button:has-text("Sign in")',
      'a:has-text("Sign in")',
      'button:has-text("Đăng nhập")',
      'a:has-text("Đăng nhập")',
    ],
    2000
  );
  return Boolean(signInBtn);
}

async function ensureGeminiNewChat(page) {
  const url = page.url();
  const hasExistingChatId = /\/app\/[a-zA-Z0-9_-]{6,}/.test(url);
  if (!hasExistingChatId) {
    return;
  }

  logStderr("Starting a fresh Gemini conversation...");
  const newChatBtn = await findVisibleLocator(
    page,
    [
      'button[aria-label*="New chat" i]',
      'a[aria-label*="New chat" i]',
      'button[aria-label*="Cuộc trò chuyện mới" i]',
      'a[aria-label*="Cuộc trò chuyện mới" i]',
      'button[data-test-id="new-chat-button"]',
    ],
    2000
  );
  if (newChatBtn) {
    try {
      await newChatBtn.click();
      await sleep(800);
      return;
    } catch {
      // Fallback to direct URL navigation
    }
  }
  await page.goto("https://gemini.google.com/app", { waitUntil: "domcontentloaded" });
  await waitForGeminiComposer(page, 20000);
}

async function selectGeminiModel(page, targetModel) {
  if (!targetModel || !String(targetModel).trim()) {
    return;
  }
  const needle = String(targetModel).trim().toLowerCase();
  logStderr(`Attempting to switch Gemini model to "${targetModel}"...`);

  const dropdown = await findVisibleLocator(
    page,
    [
      'button[aria-label*="chọn chế độ" i]',
      'button[aria-label*="mode" i]',
      'button[data-test-id="bard-mode-menu-button"]',
      "bard-mode-switcher button",
      'button:has-text("Tự động")',
      'div[role="button"]:has-text("Tự động")',
      'button:has-text("Auto")',
      'div[role="button"]:has-text("Auto")',
      'div[role="button"]:has-text("Neon")',
      'button:has-text("Neon")',
      'div[role="button"]:has-text("Pro")',
      'button:has-text("Pro")',
      'div[role="button"]:has-text("Flash")',
      'button:has-text("Flash")',
      'div[role="button"]:has-text("Gemini")',
      'button:has-text("Gemini")',
    ],
    3500
  );

  if (!dropdown) {
    logStderr("Model switcher dropdown not found; keeping current model.");
    return;
  }

  try {
    const currentLabel = (
      (await dropdown.getAttribute("aria-label").catch(() => "")) +
      " " +
      (await dropdown.innerText().catch(() => ""))
    ).toLowerCase();
    if (currentLabel.includes(needle)) {
      logStderr(`Gemini model already matches "${targetModel}".`);
      return;
    }

    await dropdown.click();
    await sleep(600);

    const exactOpt = page.getByText(String(targetModel).trim(), { exact: true }).first();
    if (await exactOpt.isVisible().catch(() => false)) {
      await exactOpt.click();
      await sleep(600);
      logStderr(`Switched Gemini model (exact): ${targetModel}`);
      return;
    }

    const candidates = page.locator(
      '[role="menuitem"], [role="option"], mat-option, button.bard-mode-list-button, div[role="menuitem"]'
    );
    const count = await candidates.count();
    for (let i = 0; i < count; i += 1) {
      const item = candidates.nth(i);
      const txt = ((await item.innerText().catch(() => "")) || "").toLowerCase();
      if (txt.includes(needle)) {
        await item.click();
        await sleep(600);
        logStderr(`Switched Gemini model: ${txt.replace(/\s+/g, " ").trim()}`);
        return;
      }
    }

    await page.keyboard.press("Escape");
    logStderr(`Model option "${targetModel}" not found; keeping current model.`);
  } catch (err) {
    logStderr(`Model switch skipped: ${err.message}`);
  }
}

async function attachGeminiFiles(page, files) {
  const existingFiles = (files || [])
    .map((f) => String(f || "").trim())
    .filter((f) => f && fs.existsSync(f));

  if (existingFiles.length === 0) {
    return;
  }

  logStderr(`Attaching ${existingFiles.length} file(s)...`);

  const uploadBtnSelectors = [
    'button[aria-label*="Nội dung tải lên" i]',
    'button[aria-label*="Upload" i]',
    'button[aria-label*="Tải" i]',
    'button[aria-label*="Add files" i]',
    'button[aria-label*="Thêm tệp" i]',
    'button[mattooltip*="Nội dung tải lên" i]',
    'button[mattooltip*="Upload" i]',
    'button[mattooltip*="Tải" i]',
    "uploader button",
    "button.upload-card-button",
  ];

  const uploadMenuSelectors = [
    'button:has-text("Tải tệp lên")',
    'button:has-text("Tải lên từ máy tính")',
    'button:has-text("Upload files")',
    'button:has-text("Upload from computer")',
    '[role="menuitem"]:has-text("Tải tệp")',
    '[role="menuitem"]:has-text("Upload")',
    'input[type="file"]',
  ];

  let uploaded = false;
  const plusBtn = await findVisibleLocator(page, uploadBtnSelectors, 5000);

  if (plusBtn) {
    try {
      const directChooserPromise = page
        .waitForEvent("filechooser", { timeout: 2500 })
        .catch(() => null);
      await plusBtn.click();
      const directChooser = await directChooserPromise;

      if (directChooser) {
        await directChooser.setFiles(existingFiles);
        uploaded = true;
      } else {
        await sleep(400);
        const menuItem = await findVisibleLocator(page, uploadMenuSelectors, 3500);
        if (menuItem) {
          const tagName = await menuItem
            .evaluate((el) => el.tagName.toLowerCase())
            .catch(() => "");
          if (tagName === "input") {
            await menuItem.setInputFiles(existingFiles);
            uploaded = true;
          } else {
            const chooserPromise = page.waitForEvent("filechooser", { timeout: 5000 });
            await menuItem.click();
            const chooser = await chooserPromise;
            await chooser.setFiles(existingFiles);
            uploaded = true;
          }
        }
      }
    } catch (err) {
      logStderr(`Upload menu attempt failed (${err.message}), trying direct file input...`);
    }
  }

  if (!uploaded) {
    const fileInput = page.locator('input[type="file"]').first();
    if ((await fileInput.count()) > 0) {
      await fileInput.setInputFiles(existingFiles);
      uploaded = true;
    }
  }

  if (!uploaded) {
    throw new Error("Unable to locate Gemini file upload control.");
  }

  const spinnerSelectors = [
    "mat-progress-spinner",
    '[role="progressbar"]',
    '[aria-label*="Uploading" i]',
    '[aria-label*="Đang tải lên" i]',
  ];

  logStderr("Waiting for file upload spinners to settle...");
  await sleep(1200);
  const uploadDeadline = Date.now() + 45000;
  let clearChecks = 0;
  while (Date.now() < uploadDeadline) {
    const spinner = await findVisibleLocator(page, spinnerSelectors, 250);
    if (!spinner) {
      clearChecks += 1;
      if (clearChecks >= 2) {
        break;
      }
    } else {
      clearChecks = 0;
    }
    await sleep(500);
  }
  await sleep(500);
  logStderr("File attachment settled.");
}

async function fillAndSubmitGeminiPrompt(page, composer, prompt) {
  const text = String(prompt || "");
  if (!text.trim()) {
    throw new Error("Prompt text is empty.");
  }

  await composer.click();
  await sleep(250);

  try {
    await composer.fill(text);
  } catch {
    await page.keyboard.insertText(text);
  }

  const filledLen = await composer
    .evaluate((el) => (el.innerText || el.value || "").trim().length)
    .catch(() => 0);

  if (filledLen === 0) {
    await composer.click();
    await page.keyboard.insertText(text);
  }

  const sendDeadline = Date.now() + 15000;
  let clickedSend = false;
  while (Date.now() < sendDeadline) {
    const sendBtn = page.locator(GEMINI_SEND_SELECTOR).first();
    const ready =
      (await sendBtn.isVisible().catch(() => false)) &&
      (await sendBtn.isEnabled().catch(() => false));
    if (ready) {
      await sendBtn.click();
      clickedSend = true;
      break;
    }
    await sleep(350);
  }
  if (!clickedSend) {
    await page.keyboard.press("Enter");
  }
}

async function countMessageContents(page) {
  return page.locator("message-content").count();
}

async function readLatestMessageSnapshot(page) {
  return page.evaluate(
    ({ tagPatch, tagStart, tagEnd, markerSearch, markerReplace }) => {
      const isElVisible = (el) => {
        if (!el) return false;
        const style = window.getComputedStyle(el);
        if (
          style.display === "none" ||
          style.visibility === "hidden" ||
          style.opacity === "0"
        ) {
          return false;
        }
        const rect = el.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      };

      const msgs = Array.from(document.querySelectorAll("message-content"));
      const latestMsg = msgs.length > 0 ? msgs[msgs.length - 1] : null;
      if (!latestMsg) {
        return {
          fullText: "",
          codeBlocks: [],
          patchBlocks: [],
          hasCopyBtn: false,
          hasFooterActions: false,
          isThinking: false,
          hasSummary: false,
        };
      }

      const fullText = (latestMsg.innerText || "").trim();
      const responseRoot =
        latestMsg.closest("model-response, .response-container") || latestMsg;

      const rawCodeEls = Array.from(
        latestMsg.querySelectorAll("code-block pre code, pre code, code-block code")
      );
      const fallbackPreEls =
        rawCodeEls.length > 0
          ? rawCodeEls
          : Array.from(latestMsg.querySelectorAll("pre"));
      const seen = new Set();
      const codeBlocks = [];
      for (const el of fallbackPreEls) {
        const txt = (el.textContent || "").trim();
        if (!txt || seen.has(txt)) continue;
        seen.add(txt);
        codeBlocks.push(txt);
      }

      const patchBlocks = codeBlocks.filter(
        (b) =>
          b.includes(tagPatch) ||
          b.includes(tagStart) ||
          b.includes(tagEnd) ||
          (b.includes(markerSearch) && b.includes(markerReplace))
      );

      const hasFooterActions = Array.from(
        responseRoot.querySelectorAll(
          'message-actions button, button[aria-label*="Sao chép phản hồi" i], button[aria-label*="Copy response" i], button[aria-label*="Good response" i], button[aria-label*="Phản hồi tốt" i], mat-icon[data-mat-icon-name="thumb_up"]'
        )
      ).some(isElVisible);

      const hasCopyBtn = Array.from(
        responseRoot.querySelectorAll(
          'button[aria-label*="Copy" i], button[aria-label*="Sao chép" i], button[mattooltip*="Copy" i], button[mattooltip*="Sao chép" i]'
        )
      ).some(isElVisible);

      const isThinking = Array.from(
        responseRoot.querySelectorAll(
          'mat-progress-spinner, [role="progressbar"], .loading-indicator'
        )
      ).some(isElVisible);

      const hasSummary = /^Summary:[^\r\n]*/m.test(fullText);

      return {
        fullText,
        codeBlocks,
        patchBlocks,
        hasCopyBtn,
        hasFooterActions,
        isThinking,
        hasSummary,
      };
    },
    {
      tagPatch: TAG_PATCH,
      tagStart: TAG_START,
      tagEnd: TAG_END,
      markerSearch: MARKER_SEARCH,
      markerReplace: MARKER_REPLACE,
    }
  );
}

async function waitForGeminiResponse(page, initialMsgCount, timeoutMs) {
  const deadline = Date.now() + timeoutMs;

  let appeared = false;
  while (Date.now() < deadline) {
    if ((await countMessageContents(page)) > initialMsgCount) {
      appeared = true;
      break;
    }
    await sleep(750);
  }

  if (!appeared) {
    throw new Error(
      `Timed out after ${Math.round(timeoutMs / 1000)}s waiting for a new Gemini message-content.`
    );
  }

  let lastText = "";
  let stableSince = null;
  let lastSnap = {
    fullText: "",
    codeBlocks: [],
    patchBlocks: [],
    hasCopyBtn: false,
    hasFooterActions: false,
    isThinking: false,
    hasSummary: false,
  };

  while (Date.now() < deadline) {
    const stopBtn = await findVisibleLocator(page, GEMINI_STOP_SELECTORS, 200);
    const snap = await readLatestMessageSnapshot(page);
    const isGenerating = Boolean(stopBtn) || Boolean(snap.isThinking);
    lastSnap = snap;

    if (!isGenerating && snap.fullText) {
      if (snap.fullText === lastText) {
        if (stableSince === null) {
          stableSince = Date.now();
        }
        const stableMs = Date.now() - stableSince;
        if (
          (snap.hasSummary && stableMs >= 2000) ||
          (snap.hasFooterActions && snap.patchBlocks.length > 0 && stableMs >= 3000) ||
          (snap.hasFooterActions && stableMs >= 5000) ||
          stableMs >= 10000
        ) {
          logStderr(
            `Gemini response settled (len=${snap.fullText.length}, codeBlocks=${snap.codeBlocks.length}, patchBlocks=${snap.patchBlocks.length}, hasSummary=${snap.hasSummary}, hasFooter=${snap.hasFooterActions}).`
          );
          return snap;
        }
      } else {
        lastText = snap.fullText;
        stableSince = null;
      }
    } else {
      lastText = snap.fullText;
      stableSince = null;
    }

    await sleep(750);
  }

  if (lastSnap.fullText) {
    logStderr("Timeout reached; returning last captured Gemini response.");
    return lastSnap;
  }
  throw new Error(`Timed out after ${Math.round(timeoutMs / 1000)}s waiting for Gemini response.`);
}

function extractSummaryLine(fullText) {
  const match = String(fullText || "").match(/^Summary:[^\r\n]*/m);
  return match ? match[0].trim() : "";
}

function selectPatchText(snapshot) {
  if (snapshot.patchBlocks && snapshot.patchBlocks.length > 0) {
    const unique = snapshot.patchBlocks.filter(
      (block, idx, arr) =>
        !arr.some((other, oIdx) => oIdx !== idx && other.length > block.length && other.includes(block))
    );
    return unique.join("\n\n");
  }

  const fullText = String(snapshot.fullText || "");
  if (
    fullText.includes(TAG_PATCH) ||
    fullText.includes(TAG_START) ||
    (fullText.includes(MARKER_SEARCH) && fullText.includes(MARKER_REPLACE))
  ) {
    const indices = [
      fullText.indexOf(TAG_PATCH),
      fullText.indexOf(TAG_START),
      fullText.indexOf(MARKER_SEARCH),
    ].filter((i) => i >= 0);
    const startIdx = indices.length > 0 ? Math.min(...indices) : 0;
    let sliced = fullText.slice(startIdx).trim();
    sliced = sliced.replace(/\nSummary:[^\r\n]*\s*$/m, "").trim();
    return sliced;
  }

  if (snapshot.codeBlocks && snapshot.codeBlocks.length > 0) {
    const unique = snapshot.codeBlocks.filter(
      (block, idx, arr) =>
        !arr.some((other, oIdx) => oIdx !== idx && other.length > block.length && other.includes(block))
    );
    return unique.join("\n\n");
  }
  return fullText;
}

async function runGemini(page, req, profileDir, timeoutMs) {
  logStderr("Navigating to https://gemini.google.com/app ...");
  await page.goto("https://gemini.google.com/app", { waitUntil: "domcontentloaded" });
  await sleep(1500);

  if (req.login_only) {
    logStderr(
      "Interactive login_only mode: Chrome stays open so you can sign in or switch Google accounts. Close Chrome when done."
    );
    const deadline = Date.now() + timeoutMs;
    let lastUrl = page.url();
    while (Date.now() < deadline) {
      if (page.isClosed()) {
        break;
      }
      try {
        lastUrl = page.url();
      } catch {
        break;
      }
      await sleep(750);
    }
    return {
      status: "ok",
      provider: "gemini",
      logged_in: true,
      profile_dir: profileDir,
      provider_url: lastUrl,
      message:
        "Interactive login/account-switch window finished. Session is saved to persistent profile.",
    };
  }

  const authRequired = await isGeminiAuthRequired(page);
  if (authRequired) {
    return {
      status: "auth_required",
      error_code: "auth_required",
      provider: "gemini",
      profile_dir: profileDir,
      message:
        "Chrome opened for Google Sign-In. Please sign in once or run with login_only=true, then retry.",
    };
  }

  if (req.new_chat !== false) {
    await ensureGeminiNewChat(page);
  }

  const composer = await waitForGeminiComposer(page, 25000);
  if (!composer) {
    return {
      status: "auth_required",
      error_code: "auth_required",
      provider: "gemini",
      profile_dir: profileDir,
      message:
        "Gemini prompt box did not appear. Please sign in with login_only=true, then retry.",
    };
  }

  const targetModel =
    (req.model && String(req.model).trim()) ||
    (process.env.SMARTPATCH_GEMINI_MODEL && process.env.SMARTPATCH_GEMINI_MODEL.trim()) ||
    "Neon";
  await selectGeminiModel(page, targetModel);

  await attachGeminiFiles(page, req.files || []);
  const initialMsgCount = await countMessageContents(page);

  logStderr("Submitting prompt to Gemini...");
  await fillAndSubmitGeminiPrompt(page, composer, req.prompt);

  logStderr("Waiting for Gemini response to finish streaming...");
  const snapshot = await waitForGeminiResponse(page, initialMsgCount, timeoutMs);
  const patchText = selectPatchText(snapshot).trim();
  const summary = extractSummaryLine(snapshot.fullText);

  return {
    status: "ok",
    provider: "gemini",
    provider_url: page.url(),
    profile_dir: profileDir,
    summary,
    patch_text: patchText,
    char_count: patchText.length,
  };
}

function makeStubProvider(name, url) {
  return async (_page, _req, profileDir) => ({
    status: "error",
    error_code: "provider_not_implemented",
    provider: name,
    provider_url: url,
    profile_dir: profileDir,
    message: `Provider '${name}' is stubbed for future extension. Use provider='gemini' for now.`,
  });
}

const PROVIDER_HANDLERS = {
  gemini: runGemini,
  chatgpt: makeStubProvider("chatgpt", "https://chatgpt.com/"),
  claude: makeStubProvider("claude", "https://claude.ai/"),
};

async function main() {
  const cli = parseCliArgs(process.argv);
  let req;
  try {
    req = await readRequestJson(cli.inputPath);
  } catch (err) {
    emitJson({
      status: "error",
      error_code: "invalid_request",
      message: `Failed reading bridge request JSON: ${err.message}`,
    });
    process.exitCode = 1;
    return;
  }

  const provider = String(req.provider || "gemini").toLowerCase();
  const handler = PROVIDER_HANDLERS[provider];
  if (!handler) {
    emitJson({
      status: "error",
      error_code: "unknown_provider",
      message: `Unsupported Web AI provider: ${provider}`,
    });
    process.exitCode = 1;
    return;
  }

  const timeoutSec = Math.max(15, Number(req.timeout_sec) || 300);
  const timeoutMs = timeoutSec * 1000;
  const profileDir = resolveProfileDir(cli.profileDir, req.profile_dir);
  const launchOpts = buildChromeLaunchOptions();

  let context = null;
  try {
    logStderr(
      `Launching Chrome (${launchOpts.executablePath || launchOpts.channel}) with profile: ${profileDir}`
    );
    context = await chromium.launchPersistentContext(profileDir, launchOpts);

    const pages = context.pages();
    const page = pages.length > 0 ? pages[0] : await context.newPage();
    page.setDefaultTimeout(30000);

    const result = await handler(page, req, profileDir, timeoutMs);
    emitJson(result);
    if (result.status !== "ok") {
      process.exitCode = 1;
    }
  } catch (err) {
    logStderr(`Bridge error: ${err.stack || err.message}`);
    emitJson({
      status: "error",
      error_code: "bridge_execution_failed",
      provider,
      profile_dir: profileDir,
      message: err.message || String(err),
    });
    process.exitCode = 1;
  } finally {
    if (context) {
      try {
        await context.close();
      } catch {
        // Ignore close errors during shutdown
      }
    }
  }
}

main();
