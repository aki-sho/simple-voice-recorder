const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { resolve } = require("node:path");
const { test } = require("node:test");
const vm = require("node:vm");

const load = (name) => readFileSync(resolve(__dirname, "../src", name), "utf8");
const source = ["mp3-capture.js", "recording.js", "waveform.js", "playback.js", "app.js"]
  .map((name) => load(name).replace(/^import .*;$/gm, "").replace(/^export /gm, ""))
  .join("\n").replace(/initialize\(\);\s*$/, "");
const webm = (parts) => new Blob(parts, { type: "audio/webm;codecs=opus" });

function deferred() {
  let resolve;
  const promise = new Promise((done) => { resolve = done; });
  return { promise, resolve };
}

function harness(options = {}) {
  const nodes = new Map();
  const calls = [];
  const recorders = [];
  const tracks = [];
  const stored = [];
  const appEvents = new Map();
  let microphoneRequests = 0;
  let saveFailures = options.saveFailures || 0;
  let appendFailures = options.appendFailures || 0;
  let written = 0;
  let saveCount = 0;
  let discarded = false;
  const node = (selector) => {
    if (!nodes.has(selector)) nodes.set(selector, {
      classList: { toggle() {} }, disabled: false, hidden: false,
      dataset: {}, children: [],
      setAttribute() {}, getAttribute() {},
      addEventListener(name, listener) { this[name] = listener; },
      replaceChildren(...children) { this.children = children; },
      append(...children) { this.children.push(...children); },
      removeAttribute() {}, pause() {}, load() {}, play: async () => {},
    });
    return nodes.get(selector);
  };
  const stream = () => {
    const track = {
      stopped: false,
      addEventListener(name, onEvent) { this[name] = onEvent; },
      stop() { this.stopped = true; },
    };
    tracks.push(track);
    return { getTracks: () => [track] };
  };
  const invoke = async (command, args, ipcOptions) => {
    calls.push({ command, args, ipcOptions });
    switch (command) {
      case "begin_recording":
        if (args.format === "mp3" && options.nativeUnavailable) throw "mp3_encoder_unavailable";
        return 1;
      case "append_recording": {
        if (options.appendGate) await options.appendGate.promise;
        if (appendFailures-- > 0) throw new Error("disk full");
        assert.ok(args instanceof ArrayBuffer, "audio must use binary IPC");
        assert.ok(args.byteLength <= 256 * 1024);
        const offset = Number(ipcOptions.headers["x-recording-offset"]);
        assert.equal(offset, written);
        written += args.byteLength;
        stored.push(Buffer.from(args));
        return;
      }
      case "seal_recording": assert.ok(written > 0); return;
      case "save_recording":
        if (saveFailures-- > 0) throw new Error("destination unavailable");
        saveCount += 1;
        return { name: args.fileName };
      case "choose_save_folder": return options.chooseFolder ?? null;
      case "discard_recording": discarded = true; return;
      case "get_settings": return options.settings?.() ?? { saveFolder: "test", defaultFormat: "webm" };
      case "recover_recording": return options.readRecovery?.() ?? options.recovery ?? null;
      case "list_recordings": return options.list?.() ?? [];
      case "open_recording": return options.open?.(args.fileName) ?? 7;
      case "close_recording": return;
      case "close_app": return;
      default: throw new Error(`unexpected command: ${command}`);
    }
  };
  class Recorder {
    static isTypeSupported(type) { return options.supports ? options.supports(type) : true; }
    constructor(_, config) { this.mimeType = options.actualType ?? config.mimeType; this.state = "inactive"; this.events = new Map(); recorders.push(this); }
    addEventListener(event, listener) {
      if (!this.events.has(event)) this.events.set(event, []);
      this.events.get(event).push(listener);
    }
    emit(event, args = {}) { for (const listener of this.events.get(event) || []) listener(args); }
    start() { this.state = "recording"; }
    stop() {
      this.state = "inactive";
      queueMicrotask(() => {
        this.emit("dataavailable", { data: webm([options.finalBytes ?? "last"]) });
        this.emit("stop");
      });
    }
  }
  class AudioContext {
    sampleRate = 48000;
    destination = {};
    audioWorklet = { addModule: async () => {
      if (!options.mp3) throw new Error("encoder unavailable");
    } };
    createMediaStreamSource() { return { connect: (node) => node, disconnect() {} }; }
    resume() { return Promise.resolve(); }
    close() { return Promise.resolve(); }
  }
  class AudioWorkletNode {
    port = {
      postMessage: (value) => {
        if (value !== "stop") return;
        queueMicrotask(() => {
          this.port.onmessage({ data: { type: "pcm", buffer: Uint8Array.from([1, 2, 3, 4]).buffer } });
          this.port.onmessage({ data: { type: "done" } });
        });
      },
      close() {},
    };
    connect() {}
    disconnect() {}
  }
  const context = vm.createContext({
    document: { documentElement: { dataset: {} }, querySelector: node, querySelectorAll: () => [], createElement: () => node(Symbol()) },
    window: {
      __TAURI__: { event: { listen: async (name, listener) => { appEvents.set(name, listener); } },
        core: { invoke, convertFileSrc: (id, scheme) => `http://${scheme}.localhost/${id}` } },
      confirm: () => true, setInterval: () => 1, clearInterval() {},
    },
    navigator: { language: "ja-JP", mediaDevices: { async getUserMedia() {
      microphoneRequests += 1;
      if (options.microphoneGate) await options.microphoneGate.promise;
      if (options.microphoneError) throw options.microphoneError;
      return stream();
    } } },
    MediaRecorder: Recorder, AudioContext, Uint8Array, Int16Array, Float32Array,
    Blob, ArrayBuffer, Date, Intl, URL, AudioWorkletNode, setTimeout, clearTimeout,
  });
  vm.runInContext(source, context);
  const run = (code) => vm.runInContext(code, context);
  run('saveFolder = "test"; setRecordingState("idle");');
  return {
    run, node, calls, recorders, tracks, appEvents,
    bytes: () => Buffer.concat(stored),
    microphoneRequests: () => microphoneRequests,
    saveCount: () => saveCount,
    discarded: () => discarded,
    async settled(expected) {
      for (let attempt = 0; attempt < 100; attempt += 1) {
        if (run("recordingState") === expected) return;
        await new Promise(setImmediate);
      }
      assert.equal(run("recordingState"), expected);
    },
  };
}

test("double click during microphone permission creates one stream and stops it before saving", async () => {
  const gate = deferred();
  const app = harness({ microphoneGate: gate, saveFailures: 1 });
  const first = app.run("startRecording()");
  await app.run("startRecording()");
  assert.equal(app.node("#start-button").disabled, true);
  gate.resolve();
  await first;
  assert.equal(app.microphoneRequests(), 1);
  assert.equal(app.recorders.length, 1);
  app.run("stopRecording()");
  assert.ok(app.tracks.every((track) => track.stopped));
  await app.settled("pending");
});

test("save failure retains audio, blocks another recording, and permits a successful retry", async () => {
  const app = harness({ saveFailures: 1 });
  await app.run("startRecording()");
  app.recorders[0].emit("dataavailable", { data: webm(["first"]) });
  app.run("stopRecording()");
  await app.settled("pending");
  assert.equal(app.discarded(), false);
  assert.equal(app.node("#pending-actions").hidden, false);
  await app.run("startRecording()");
  assert.equal(app.microphoneRequests(), 1);
  await app.run("retrySaveRecording()");
  assert.equal(app.run("recordingState"), "idle");
  assert.equal(app.bytes().toString(), "firstlast");
  assert.equal(app.saveCount(), 1);
});

test("cancelling folder selection preserves the session until save or explicit discard", async () => {
  const app = harness();
  app.run("saveFolder = null");
  await app.run("startRecording()");
  app.run("stopRecording()");
  await app.settled("pending");
  assert.equal(app.discarded(), false);
  app.run('saveFolder = "new-folder"');
  await app.run("retrySaveRecording()");
  assert.equal(app.saveCount(), 1);
  assert.equal(app.bytes().toString(), "last");
});

test("temporary chunk write failure stops the microphone and retries the same bytes", async () => {
  const app = harness({ appendFailures: 1 });
  await app.run("startRecording()");
  app.recorders[0].emit("dataavailable", { data: webm(["first"]) });
  await app.settled("pending");
  assert.ok(app.tracks.every((track) => track.stopped));
  await app.run("retrySaveRecording()");
  assert.equal(app.bytes().toString(), "firstlast");
  assert.equal(app.saveCount(), 1);
});

test("large chunks are transferred in bounded binary slices and playback uses a URL", async () => {
  const payload = Buffer.alloc(600 * 1024, 37);
  const app = harness({ finalBytes: "" });
  await app.run("startRecording()");
  app.recorders[0].emit("dataavailable", { data: webm([payload]) });
  app.run("stopRecording()");
  await app.settled("idle");
  assert.deepEqual(app.bytes(), payload);
  assert.equal(app.calls.filter((call) => call.command === "append_recording").length, 3);
  await app.run('selectRecording("test.webm")');
  assert.equal(app.node("#audio-player").src, "http://recording.localhost/7");
  assert.equal(app.calls.some((call) => call.command === "load_recording"), false);
});

test("a slow disk stops capture at the queue limit and still saves queued data", async () => {
  const gate = deferred();
  const app = harness({ appendGate: gate, finalBytes: "" });
  await app.run("startRecording()");
  app.recorders[0].emit("dataavailable", { data: webm([Buffer.alloc(8 * 1024 * 1024, 3)]) });
  assert.notEqual(app.run("recordingState"), "recording");
  assert.ok(app.tracks.every((track) => track.stopped));
  gate.resolve();
  await app.settled("idle");
  assert.equal(app.bytes().length, 8 * 1024 * 1024);
  assert.match(app.node("#message").textContent, /上限/);
});

test("encoder setup failure releases the microphone and removes only the empty session", async () => {
  const app = harness();
  app.run('defaultFormat = "mp3"');
  await app.run("startRecording()");
  assert.equal(app.run("recordingState"), "idle");
  assert.ok(app.tracks.every((track) => track.stopped));
  assert.equal(app.discarded(), true);
});

test("MP3 final bytes survive save failure and can be saved again", async () => {
  const app = harness({ mp3: true, saveFailures: 1 });
  app.run('defaultFormat = "mp3"');
  await app.run("startRecording()");
  app.run("stopRecording()");
  await app.settled("pending");
  assert.ok(app.tracks.every((track) => track.stopped));
  await app.run("retrySaveRecording()");
  assert.deepEqual(app.bytes(), Buffer.from([1, 2, 3, 4]));
  assert.equal(app.saveCount(), 1);
});

test("unsupported formats and a recorder reporting another MIME are rejected", async () => {
  const unsupported = harness({ supports: () => false });
  await unsupported.run("startRecording()");
  assert.equal(unsupported.microphoneRequests(), 0);
  assert.equal(unsupported.calls.some((call) => call.command === "begin_recording"), false);

  const wrong = harness({ actualType: "audio/mp4" });
  await wrong.run("startRecording()");
  assert.equal(wrong.run("recordingState"), "idle");
  assert.equal(wrong.discarded(), true);
  assert.equal(wrong.saveCount(), 0);
});

test("a misleading media blob never reaches the backend and cannot be saved", async () => {
  const app = harness();
  await app.run("startRecording()");
  app.recorders[0].emit("dataavailable", { data: new Blob(["wrong"], { type: "audio/mp4" }) });
  await app.settled("pending");
  assert.equal(app.bytes().length, 0);
  assert.equal(app.saveCount(), 0);
});

test("microphone denial and disconnect release resources and preserve captured audio", async () => {
  const denied = harness({ microphoneError: { name: "NotAllowedError" } });
  await denied.run("startRecording()");
  assert.equal(denied.discarded(), true);
  assert.match(denied.node("#message").textContent, /許可/);
  const app = harness();
  await app.run("startRecording()");
  app.recorders[0].emit("dataavailable", { data: webm(["audio"]) });
  app.tracks[0].ended();
  await app.settled("idle");
  assert.equal(app.bytes().toString(), "audiolast");
  assert.match(app.node("#message").textContent, /接続/);
});

test("refresh commits only the latest result and renders unique files", async () => {
  const old = deferred();
  const latest = deferred();
  const files = [old, latest];
  const app = harness({ list: () => files.shift().promise });
  const initial = app.run("refreshRecordings()");
  const updated = app.run("refreshRecordings()");
  latest.resolve([{ name: "new.webm", size: 10, modifiedAt: 1 }, { name: "new.webm", size: 10, modifiedAt: 1 }]);
  await updated;
  old.resolve([{ name: "old.webm", size: 10, modifiedAt: 1 }]);
  await initial;
  assert.deepEqual(app.node("#recordings-list").children.map((item) => item.dataset.recording), ["new.webm"]);
});

test("playback switches to the latest selection after an older backend request returns", async () => {
  const old = deferred();
  const opened = deferred();
  const app = harness({ open(fileName) {
    if (fileName === "old.webm") { opened.resolve(); return old.promise; }
    return 42;
  } });
  const first = app.run('selectRecording("old.webm")');
  await opened.promise;
  const latest = app.run('selectRecording("new.mp3")');
  old.resolve(35);
  await Promise.all([first, latest]);
  assert.equal(app.node("#audio-player").src, "http://recording.localhost/42");
  assert.equal(app.node("#selected-file").textContent, "new.mp3");
  assert.equal(app.calls.filter((call) => call.command === "close_recording").length, 2);
});

test("corrupt crash recovery remains available for discard without claiming a save", async () => {
  const app = harness({ recovery: { id: 1, format: "webm", length: 6, interrupted: true, problem: "damage" } });
  await app.run("initialize()");
  assert.equal(app.run("recordingState"), "pending");
  assert.equal(app.node("#retry-save-button").disabled, true);
  assert.match(app.node("#message").textContent, /復元できません/);
  await app.run("retrySaveRecording()");
  assert.equal(app.saveCount(), 0);
  await app.run("discardPendingRecording()");
  assert.equal(app.discarded(), true);
});

test("unreadable settings leave recovery and confirmed exit available", async () => {
  const app = harness({ settings: () => { throw new Error("DPAPI failure"); }, chooseFolder: "one-time-folder",
    recovery: { id: 17, format: "mp3", length: 384, interrupted: false } });
  await app.run("initialize()");
  assert.equal(app.run("recordingState"), "pending");
  assert.equal(app.node("#retry-save-button").disabled, false);
  await app.appEvents.get("confirm-close")();
  assert.equal(app.calls.some((call) => call.command === "close_app"), true);
  assert.equal(app.discarded(), false);
  await app.run("retrySaveRecording()");
  const chosen = app.calls.find((call) => call.command === "choose_save_folder");
  assert.equal(chosen.args.recoveryId, 17);
  assert.equal(app.saveCount(), 1);
  assert.equal(app.run("recordingState"), "startup-error");
  assert.equal(app.node("#start-button").disabled, true);
});

test("refresh retries failed startup reads without discarding a recording or adding a close listener", async () => {
  let failed = true;
  const staleName = "recording.mp3";
  const app = harness({ settings: () => {
    if (failed) throw new Error("settings unavailable");
    return { saveFolder: "test", defaultFormat: "mp3" };
  }, readRecovery: () => {
    if (failed) throw new Error("recording check unavailable");
    return { id: 7, format: "mp3", length: 384, interrupted: false };
  } });
  await app.run("initialize()");
  assert.equal(app.run("recordingState"), "startup-error");
  assert.equal(app.node("#refresh-button").disabled, false);
  const close = app.appEvents.get("confirm-close");
  failed = false;
  await app.node("#refresh-button").click();
  assert.equal(app.run("recordingState"), "pending");
  assert.equal(app.run("recordingSession.id"), 7);
  app.run(`recordingSession.fileName = ${JSON.stringify(staleName)}`);
  await app.run("retrySaveRecording()");
  assert.equal(app.saveCount(), 1);
  assert.equal(app.appEvents.get("confirm-close"), close);
  assert.equal(app.discarded(), false);
});

test("AudioWorklet transfers signed PCM and flushes only the captured samples", () => {
  const messages = [];
  let Processor;
  class AudioWorkletProcessor { port = { postMessage: (data) => messages.push(data) }; }
  vm.runInNewContext(load("pcm-worklet.js"), {
    AudioWorkletProcessor, Int16Array,
    registerProcessor: (_, implementation) => { Processor = implementation; },
  });
  const worklet = new Processor();
  worklet.process([[Float32Array.from([-1.2, -0.5, 0.5, 1.2])]]);
  worklet.port.onmessage({ data: "stop" });
  assert.equal(messages[0].type, "pcm");
  assert.deepEqual([...new Int16Array(messages[0].buffer)], [-32768, -16384, 16383, 32767]);
  assert.equal(messages.at(-1).type, "done");
});

test("an unavailable native MP3 encoder leaves WebM usable and explains Windows N setup", async () => {
  const app = harness({ nativeUnavailable: true });
  app.run('defaultFormat = "mp3"');
  await app.run("startRecording()");
  assert.equal(app.microphoneRequests(), 0);
  assert.match(app.node("#message").textContent, /Windows N/);
  app.run('defaultFormat = "webm"');
  await app.run("startRecording()");
  assert.equal(app.run("recordingState"), "recording");
  await app.run("stopRecording()");
  await app.settled("idle");
});
