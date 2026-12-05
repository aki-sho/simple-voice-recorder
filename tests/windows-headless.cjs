const assert = require("node:assert/strict");
const { execFileSync, spawn } = require("node:child_process");
const { randomUUID } = require("node:crypto");
const { once } = require("node:events");
const { createServer } = require("node:http");
const { access, mkdir, mkdtemp, open, readFile, realpath, rm, writeFile } = require("node:fs/promises");
const { pipeline } = require("node:stream/promises");
const { tmpdir } = require("node:os");
const { extname, join, resolve, sep } = require("node:path");
const { setTimeout: sleep } = require("node:timers/promises");

const frontend = resolve(process.env.SVR_TEST_FRONTEND || join(__dirname, "../src"));
const report = resolve(process.env.SVR_TEST_OUTPUT || ".release-test/headless");
const captureSeconds = Number(process.env.SVR_TEST_CAPTURE_SECONDS || "3");
const screenshotsOnly = process.argv.includes("--screenshots-only");
const productName = require("../package.json").displayName;

async function browserPath() {
  for (const candidate of [
    process.env.SVR_TEST_BROWSER,
    join(process.env["ProgramFiles(x86)"] || "C:/Program Files (x86)", "Microsoft/Edge/Application/msedge.exe"),
    join(process.env.ProgramFiles || "C:/Program Files", "Google/Chrome/Application/chrome.exe"),
  ]) {
    if (candidate && await access(candidate).then(() => true, () => false)) return candidate;
  }
  throw new Error("Set SVR_TEST_BROWSER to a local Chromium or Edge executable.");
}

function sampleWav(path) {
  const count = 48000 * 2;
  const bytes = Buffer.alloc(44 + count * 2);
  bytes.write("RIFF");
  bytes.writeUInt32LE(bytes.length - 8, 4);
  bytes.write("WAVEfmt ", 8);
  bytes.writeUInt32LE(16, 16);
  bytes.writeUInt16LE(1, 20);
  bytes.writeUInt16LE(1, 22);
  bytes.writeUInt32LE(48000, 24);
  bytes.writeUInt32LE(96000, 28);
  bytes.writeUInt16LE(2, 32);
  bytes.writeUInt16LE(16, 34);
  bytes.write("data", 36);
  bytes.writeUInt32LE(count * 2, 40);
  for (let i = 0; i < count; i++) {
    bytes.writeInt16LE(Math.round(8000 * Math.sin(i * 2 * Math.PI * 440 / 48000)), 44 + 2 * i);
  }
  return writeFile(path, bytes);
}

function installFixture(encodeUrl, screenshotsOnly) {
  const files = screenshotsOnly ? [
    { name: "recording-01.webm", size: 245760, modifiedAt: 1796169600, owned: true },
    { name: "recording-02.mp3", size: 512000, modifiedAt: 1796256000, owned: true },
  ] : [];
  let current;
  let format = "webm";
  let playingUrl;
  window.fixture = { files };
  window.__TAURI__ = {
    event: { listen: async () => {} },
    core: {
      convertFileSrc: () => playingUrl,
      async invoke(command, args, options) {
        switch (command) {
          case "get_settings": return { saveFolder: "C:\\Recordings", defaultFormat: format };
          case "choose_save_folder": return "C:\\Recordings";
          case "set_default_format": format = args.format; return;
          case "recover_recording": return null;
          case "begin_recording": current = { parts: [], offset: 0, format: args.format }; return 1;
          case "append_recording":
            if (current.offset !== Number(options.headers["x-recording-offset"])) {
              throw new Error("Unexpected recording offset");
            }
            current.parts.push(args);
            current.offset += args.byteLength;
            return;
          case "seal_recording":
            if (current.parts.length === 0) throw new Error("No audio collected");
            return;
          case "save_recording": {
            const contentType = current.format === "mp3" ? "audio/mpeg" : "audio/webm";
            let blob = new Blob(current.parts, { type: contentType });
            if (current.format === "mp3") {
              const encoded = await fetch(encodeUrl, { method: "POST", body: blob });
              if (!encoded.ok) throw new Error(await encoded.text());
              blob = await encoded.blob();
            }
            files.push({ name: args.fileName, size: blob.size, modifiedAt: Math.floor(Date.now() / 1000), owned: true, blob });
            current = null;
            return { name: args.fileName };
          }
          case "list_recordings": window.fixture.ready = true; return files;
          case "open_recording": {
            const file = files.find((item) => item.name === args.fileName);
            playingUrl = URL.createObjectURL(file.blob);
            return 1;
          }
          case "close_recording": if (playingUrl) URL.revokeObjectURL(playingUrl); return;
          default: throw new Error(`Unexpected test IPC command: ${command}`);
        }
      },
    },
  };
}

async function openProtocol(url) {
  const socket = new WebSocket(url);
  await once(socket, "open", { signal: AbortSignal.timeout(10000) });
  const pending = new Map();
  const exceptions = [];
  let serial = 0;
  socket.addEventListener("message", ({ data }) => {
    const message = JSON.parse(data);
    if (message.method === "Runtime.exceptionThrown") exceptions.push(message.params.exceptionDetails.text);
    if (!pending.has(message.id)) return;
    const { resolve, reject, timer } = pending.get(message.id);
    pending.delete(message.id);
    clearTimeout(timer);
    if (message.error) reject(new Error(message.error.message));
    else resolve(message.result);
  });
  function send(method, params = {}) {
    const id = ++serial;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`CDP timed out: ${method}`));
      }, 15000);
      pending.set(id, { resolve, reject, timer });
      socket.send(JSON.stringify({ id, method, params }));
    });
  }
  async function evalPage(expression) {
    const { result, exceptionDetails } = await send("Runtime.evaluate", {
      expression, awaitPromise: true, returnByValue: true, userGesture: true,
    });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description || exceptionDetails.text);
    return result.value;
  }
  async function until(expression) {
    for (let i = 0; i < 100; i++) {
      if (await evalPage(expression)) return;
      await sleep(100);
    }
    const status = await evalPage('document.querySelector("#message")?.textContent');
    throw new Error(`Page condition timed out: ${expression}. ${status}`);
  }
  return { send, evalPage, until, exceptions, close: () => socket.close() };
}

async function measurements(browser) {
  if (!browser || process.platform !== "win32") return null;
  const { processInfo } = await browser.send("SystemInfo.getProcessInfo");
  const pids = [...new Set(processInfo.map(({ id }) => id).filter((id) => Number.isSafeInteger(id) && id > 0))];
  const memory = JSON.parse(execFileSync("pwsh.exe", ["-NoLogo", "-NoProfile", "-Command",
    `$p=@(Get-Process -Id ${pids.join(",")} -ErrorAction SilentlyContinue); @{workingSetBytes=($p | Measure-Object WorkingSet64 -Sum).Sum;privateBytes=($p | Measure-Object PrivateMemorySize64 -Sum).Sum} | ConvertTo-Json -Compress`,
  ], { windowsHide: true, encoding: "utf8" }));
  return { timestamp: Date.now(), processes: processInfo.length, ...memory,
    cpuSeconds: processInfo.reduce((sum, item) => sum + item.cpuTime, 0) };
}

async function saveListingScreenshot(page, language, design) {
  await page.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await page.evalPage("document.activeElement.blur(); window.scrollTo(0, 0)");
  const branding = await page.evalPage(`(() => {
    const heading = document.querySelector("h1");
    return { title: document.title, heading: heading.textContent.trim(), visible: heading.checkVisibility(),
      clipped: heading.scrollWidth > heading.clientWidth, language: document.documentElement.lang,
      design: document.documentElement.dataset.design };
  })()`);
  assert.deepEqual(branding, { title: productName, heading: productName, visible: true, clipped: false, language, design });
  const shot = await page.send("Page.captureScreenshot", { format: "png", fromSurface: true });
  const png = Buffer.from(shot.data, "base64");
  assert.equal(png.readUInt32BE(16), 1440);
  assert.equal(png.readUInt32BE(20), 900);
  await writeFile(join(report, `store-${language}-${design}.png`), png);
  return branding;
}

async function exercise(page, browser) {
  const { send, evalPage, until } = page;
  const $ = (id) => `document.getElementById(${JSON.stringify(id)})`;
  const click = (id) => evalPage(`${$(id)}.click()`);
  const change = (id, value) => evalPage(`${$(id)}.value=${JSON.stringify(value)}; ${$(id)}.dispatchEvent(new Event("change"));`);
  const viewport = (width, height, deviceScaleFactor) =>
    send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor, mobile: false });

  await until(`Boolean(window.fixture?.ready && ${$("start-button")} && !${$("start-button")}.disabled)`);
  if (screenshotsOnly) {
    const screenshots = [];
    for (const language of ["ja", "en"]) {
      await change("language", language);
      await until(`document.documentElement.lang === "${language}"`);
      for (const design of ["night", "blue"]) {
        await click(`design-${design}`);
        screenshots.push(await saveListingScreenshot(page, language, design));
      }
    }
    assert.deepEqual(page.exceptions, []);
    return { screenshots };
  }
  const results = [];
  for (const format of ["webm", "mp3"]) {
    await change("save-format", format);
    await until(`!${$("save-format")}.disabled`);
    await click("start-button");
    await until(`!${$("stop-button")}.disabled`);
    const initial = await measurements(browser);
    await sleep(captureSeconds * 1000);
    const active = await measurements(browser);
    await click("stop-button");
    await until(`!${$("start-button")}.disabled && ${$("pending-actions")}.hidden`);
    await until(`[...document.querySelectorAll(".recording-name")].some(el => el.textContent.endsWith(".${format}"))`);
    await evalPage(`[...document.querySelectorAll(".recording-item")].find(el => el.dataset.recording.endsWith(".${format}")).querySelector("button").click()`);
    await until(`!${$("play-button")}.disabled`);
    await click("play-button");
    await until(`${$("audio-player")}.currentTime > 0.1`);
    await click("pause-button");
    assert.equal(await evalPage(`${$("audio-player")}.paused`), true);
    await click("player-stop-button");
    assert.equal(await evalPage(`${$("audio-player")}.currentTime`), 0);
    const info = await evalPage(`(async () => {
      const { blob } = fixture.files.at(-1);
      const context = new AudioContext();
      const decoded = await context.decodeAudioData(await blob.arrayBuffer());
      await context.close();
      const pcm = decoded.getChannelData(0);
      const start = Math.floor(decoded.sampleRate * 0.4);
      const limit = Math.min(start + decoded.sampleRate, pcm.length);
      let crossings = 0;
      let square = 0;
      for (let i = start; i < limit; i++) {
        if (pcm[i - 1] < 0 && pcm[i] >= 0) crossings++;
        square += pcm[i] ** 2;
      }
      return { format: "${format}", bytes: blob.size, seconds: decoded.duration,
        channels: decoded.numberOfChannels, sampleRate: decoded.sampleRate,
        frequency: crossings * decoded.sampleRate / (limit - start),
        rms: Math.sqrt(square / (limit - start)) };
    })()`);
    assert.ok(info.seconds >= captureSeconds - 1 && info.rms > 0.03, JSON.stringify(info));
    assert.ok(info.frequency > 420 && info.frequency < 460, JSON.stringify(info));
    if (format === "mp3") {
      assert.equal(info.channels, 1);
      assert.ok(Math.abs(info.bytes * 8 / info.seconds / 1000 - 128) < 0.2, JSON.stringify(info));
    }
    const blob = await evalPage(`new Promise((resolve) => {
      const reader = new FileReader();
      reader.onload = () => resolve(reader.result.split(",")[1]);
      reader.readAsDataURL(fixture.files.at(-1).blob);
    })`);
    await writeFile(join(report, `capture.${format}`), Buffer.from(blob, "base64"));
    const stopped = await measurements(browser);
    if (initial && active && stopped) {
      info.performance = {
        initial, active, stopped,
        percentOfOneCore: 100000 * Math.max(0, active.cpuSeconds - initial.cpuSeconds)
          / (active.timestamp - initial.timestamp),
      };
    }
    results.push(info);
  }

  const layouts = [];
  if (process.env.SVR_TEST_AUDIO_ONLY === "1") return { results, layouts };
  for (const [language, startLabel] of [["ja", "録音開始"], ["en", "Start recording"]]) {
    await change("language", language);
    await until(`document.documentElement.lang === "${language}"`);
    assert.equal(await evalPage(`${$("selected-file")}.textContent`), await evalPage("fixture.files.at(-1).name"));
    for (const design of ["night", "blue"]) {
      await click(`design-${design}`);
      await viewport(380, 500, 2);
      const layout = await evalPage(`({
        width: innerWidth, available: document.documentElement.clientWidth, scroll: document.documentElement.scrollWidth, ratio: devicePixelRatio,
        theme: document.documentElement.dataset.design,
        clipped: [...document.querySelectorAll("button, select")].filter(x => x.getClientRects().length
          && (x.scrollWidth > x.clientWidth + 2 || x.getBoundingClientRect().right > document.documentElement.clientWidth + 1))
          .map(x => ({ label: x.textContent.trim(), width: x.clientWidth, scroll: x.scrollWidth,
            right: x.getBoundingClientRect().right })),
      })`);
      assert.equal(layout.scroll, layout.available, JSON.stringify(layout));
      assert.equal(layout.ratio, 2);
      assert.equal(layout.theme, design);
      assert.deepEqual(layout.clipped, [], JSON.stringify(layout));
      const ax = await send("Accessibility.getFullAXTree");
      assert.ok(ax.nodes.some((item) => item.role?.value === "button" && item.name?.value === startLabel));
      await evalPage(`${$("start-button")}.focus()`);
      await send("Input.dispatchKeyEvent", { type: "keyDown", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 });
      await send("Input.dispatchKeyEvent", { type: "keyUp", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 });
      const next = await evalPage('({ id: document.activeElement.id, visible: document.activeElement.matches(":focus-visible") })');
      assert.equal(next.id, "refresh-button");
      assert.equal(next.visible, true);
      await saveListingScreenshot(page, language, design);
      layouts.push({ language, design, ...layout, next });
    }
  }
  assert.deepEqual(page.exceptions, []);
  return { results, layouts };
}

async function run() {
  if (!screenshotsOnly) assert.ok(Number.isFinite(captureSeconds) && captureSeconds >= 2 && captureSeconds <= 900);
  const browser = await browserPath();
  const encoder = screenshotsOnly ? null : process.env.SVR_TEST_NATIVE_ENCODER || execFileSync("cargo", ["test", "--locked",
    "--manifest-path", resolve(__dirname, "../src-tauri/Cargo.toml"), "--lib", "--no-run", "--message-format=json"],
  { encoding: "utf8", windowsHide: true }).trim().split(/\r?\n/).map((line) => JSON.parse(line))
    .find((message) => message.executable && message.profile?.test && message.target.name === "simple_voice_recorder_lib")?.executable;
  if (!screenshotsOnly) assert.ok(encoder, "The native MP3 test encoder is unavailable");
  await mkdir(report, { recursive: true });
  const temporaryRoot = await realpath(tmpdir());
  const profile = await mkdtemp(join(temporaryRoot, "svr-headless-"));
  const wav = join(profile, "fixture.wav");
  const encodeUrl = `/encode/${randomUUID()}`;
  if (!screenshotsOnly) await sampleWav(wav);
  const mime = { ".js": "text/javascript", ".html": "text/html", ".css": "text/css", ".png": "image/png" };
  const server = createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, "http://localhost").pathname;
      if (encoder && request.method === "POST" && pathname === encodeUrl) {
        const directory = await mkdtemp(join(profile, "pcm-"));
        const input = await open(join(directory, "input.pcm"), "wx");
        await pipeline(request, input.createWriteStream());
        const encoded = spawn(encoder, ["--exact", "recordings::tests::native_mp3_pcm_file"], {
          env: { ...process.env, SVR_MP3_TEST_PCM_DIRECTORY: directory }, windowsHide: true, stdio: "ignore",
        });
        const [code] = await once(encoded, "exit");
        if (code !== 0) {
          response.writeHead(500).end("Windows MP3 test encoder failed.");
          return;
        }
        response.writeHead(200, { "Content-Type": "audio/mpeg" }).end(await readFile(join(directory, "output.mp3")));
        return;
      }
      const file = resolve(frontend, `.${pathname === "/" ? "/index.html" : pathname}`);
      if (!file.startsWith(frontend + sep)) throw new Error("outside static root");
      response.setHeader("Content-Type", mime[extname(file)] || "application/octet-stream");
      response.setHeader("Content-Security-Policy", "default-src 'self'; script-src 'self'; style-src 'self'; worker-src 'self'; media-src 'self' blob:; object-src 'none'");
      response.end(await readFile(file));
    } catch {
      response.writeHead(404).end();
    }
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const browserProcess = spawn(browser, [
    "--headless=new", "--disable-gpu", "--disable-background-networking", "--disable-extensions",
    "--no-first-run", "--no-default-browser-check", "--remote-debugging-port=0", "--remote-debugging-address=127.0.0.1",
    ...(!screenshotsOnly ? ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${wav}`] : []), `--user-data-dir=${profile}`, "about:blank",
  ], { windowsHide: true, stdio: "ignore" });
  browserProcess.on("error", (error) => console.error(error.message));
  let page;
  let browserProtocol;
  try {
    const portFile = join(profile, "DevToolsActivePort");
    let port;
    for (let i = 0; i < 150 && !port; i++) {
      port = await readFile(portFile, "utf8").then((text) => Number(text.split(/\r?\n/)[0]), () => null);
      if (!port) await sleep(100);
    }
    assert.ok(port, "Headless browser did not expose its local test endpoint");
    const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    page = await openProtocol(targets.find((target) => target.type === "page").webSocketDebuggerUrl);
    await page.send("Runtime.enable");
    await page.send("Page.enable");
    await page.send("Page.addScriptToEvaluateOnNewDocument", { source: `(${installFixture.toString()})(${JSON.stringify(encodeUrl)}, ${screenshotsOnly})` });
    await page.send("Page.navigate", { url: `http://127.0.0.1:${server.address().port}/` });
    if (!screenshotsOnly && captureSeconds >= 15) {
      const version = await (await fetch(`http://127.0.0.1:${port}/json/version`)).json();
      browserProtocol = await openProtocol(version.webSocketDebuggerUrl);
    }
    const results = await exercise(page, browserProtocol);
    await writeFile(join(report, "results.json"), JSON.stringify(results, null, 2));
    console.log(JSON.stringify(results));
  } catch (error) {
    console.error(error.message);
    throw error;
  } finally {
    if (page) {
      await Promise.race([(browserProtocol || page).send("Browser.close").catch(() => {}), sleep(500)]);
      browserProtocol?.close();
      page.close();
    }
    if (browserProcess.exitCode === null && browserProcess.signalCode === null) browserProcess.kill();
    server.closeAllConnections();
    server.close();
    const resolved = await realpath(profile);
    assert.ok(resolved.startsWith(join(temporaryRoot, "svr-headless-")));
    await rm(resolved, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 })
      .catch((error) => console.error(`Could not remove the dedicated browser profile: ${error.message}`));
  }
}

run().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
