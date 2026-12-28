// Exercise the same TS input bridge as WebView2 with no console or virtual driver.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import ts from "typescript";

const js = ts.transpileModule(
  readFileSync(new URL("../desktop/manual.ts", import.meta.url), "utf8"),
  {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.CommonJS,
    },
  },
).outputText;

function fixture(source, mode) {
  const calls = [],
    nodes = {},
    device = { setPointerCapture() {} };
  const el = (id) =>
    (nodes[id] ??= {
      value: "",
      textContent: "",
      classList: { toggle() {} },
      querySelector: () => device,
      add() {},
      replaceChildren(first) {
        this.value = first?.value ?? "";
      },
    });
  el("padSource").value = mode;
  const g = {
    connected: true,
    mapping: "standard",
    index: 0,
    id: "Fixture",
    axes: [0, 0, 0, 0],
    buttons: Array.from({ length: 18 }, () => ({ pressed: false, value: 0 })),
  };
  const app = {};
  let now = 10,
    focus = true;
  const imports = {
    "./connection": { source: () => source },
    "./pad": {
      drawPad(p) {
        el("pressed").textContent = String(p.buttons);
      },
    },
    "@tauri-apps/api/core": {
      async invoke(name, data) {
        calls.push({ name, ...data });
        return true;
      },
    },
    "./manual.css": {},
  };
  runInNewContext(js, {
    exports: app,
    require: (id) => imports[id],
    document: { getElementById: el, hasFocus: () => focus },
    navigator: { getGamepads: () => (g.connected ? [g] : []) },
    window: { addEventListener() {}, setTimeout },
    clearTimeout,
    Option: class {
      constructor(name, value) {
        this.value = value;
      }
    },
    performance: { now: () => now },
  });
  app.setupTest();
  app.resetTest();
  const poll = async () => {
    app.updateTest(
      { inputToken: "1-1", running: true, paused: false, mode },
      true,
    );
    await new Promise((resolve) => setImmediate(resolve));
  };
  return {
    app,
    device,
    calls,
    g,
    poll,
    el,
    advance: () => {
      now += 400;
    },
    blur: () => {
      focus = false;
    },
  };
}
test("PS5Upload waits for video and neutral, then maps gamepad and releases on stale frame", async () => {
  const { app, g, calls, poll, advance } = fixture("PS5Upload", "padtest");
  g.buttons[0].pressed = true;
  await poll();
  app.seenFrame();
  await poll();
  assert.equal(calls.length, 0);
  g.buttons[0].pressed = false;
  await poll();
  g.buttons[0].pressed = true;
  g.buttons[6].value = 0.5;
  g.axes = [0, -1, 1, 0.02];
  await poll();
  assert.equal(calls[0].name, "manual_input");
  assert.equal(calls[0].pad.buttons, 16384 | 256);
  assert.equal(calls[0].pad.l2, 128);
  assert.equal(calls[0].pad.ly, 0);
  assert.equal(calls[0].pad.rx, 255);
  advance();
  await poll();
  assert.equal(calls.at(-1).pad.buttons, 0);
  app.seenFrame();
  await poll();
  assert.equal(calls.length, 2);
});
test("Chiaki physical controller is only displayed, never duplicated", async () => {
  const { app, g, calls, poll, el } = fixture("Chiaki-ng", "padtest");
  app.seenFrame();
  await poll();
  g.buttons[2].pressed = true;
  await poll();
  assert.equal(el("lastPad").textContent, "32768");
  assert.equal(calls.length, 0);
  g.connected = false;
  await poll();
  assert.equal(calls[0].name, "control");
  assert.equal(calls[0].pause, false);
});
for (const provider of ["Chiaki-ng", "PS5Upload"])
  test(provider + " pointer clicks, drag and focus loss", async () => {
    const { app, device, calls, poll, blur, advance } = fixture(
      provider,
      "padclick",
    );
    const pointer = (bit) => ({
      pointerId: 1,
      button: 0,
      clientX: 5,
      clientY: 5,
      preventDefault() {},
      target: {
        closest() {
          return {
            dataset: { bit },
            getBoundingClientRect: () => ({ width: 24 }),
          };
        },
      },
    });
    device.onpointerdown(pointer(512));
    assert.equal(calls.length, 0);
    app.seenFrame();
    await poll();
    device.onpointerdown(pointer(512));
    await poll();
    assert.equal(calls[0].pad.r2, 255);
    advance();
    device.onpointerup(pointer(512));
    await poll();
    assert.equal(calls.at(-1).pad.r2, 0);
    app.seenFrame();
    await poll();
    device.onpointerdown(pointer(2));
    device.onpointermove({ ...pointer(2), clientX: 30 });
    await poll();
    assert.equal(calls.at(-1).pad.lx, 255);
    assert.equal(calls.at(-1).pad.buttons, 0);
    blur();
    await poll();
    assert.equal(calls.at(-1).pad.lx, 128);
  });
