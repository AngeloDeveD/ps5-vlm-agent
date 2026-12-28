// Exercise the packaged WebView2 with real IPC and a temporary data directory.
import { chromium } from "playwright-core";
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { strict as assert } from "node:assert";
import { createServer } from "node:net";
const dir = mkdtempSync(join(tmpdir(), "sakura-test-"));
const socket = createServer();
await new Promise((resolve) => socket.listen(0, "127.0.0.1", resolve));
const port = socket.address().port;
await new Promise((resolve) => socket.close(resolve));
const exe = join(
  process.env.CARGO_TARGET_DIR || "target",
  "release",
  "PS5-VLM-Agent.exe",
);
// An isolated window and WebView input fixture. Never target Chiaki or a real PS5.
const title = "Sakura-Test-Source-" + port;
const fixture = process.env.SAKURA_PAD_FIXTURE === "1";
writeFileSync(
  join(dir, "settings.json"),
  JSON.stringify({
    model: "",
    projector: "",
    context: 4096,
    fps: 30,
    window: title,
  }),
);
const video = fixture
  ? spawn(
      "ffplay.exe",
      [
        "-hide_banner",
        "-loglevel",
        "error",
        "-an",
        "-alwaysontop",
        "-window_title",
        title,
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=640x360:rate=30",
      ],
      { windowsHide: false, stdio: "ignore" },
    )
  : null;
if (video) await new Promise((resolve) => setTimeout(resolve, 2200));
const child = spawn(exe, ["--smoke-test", dir], {
  windowsHide: true,
  env: {
    ...process.env,
    WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
      "--remote-debugging-address=127.0.0.1 --remote-debugging-port=" + port,
  },
});
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
let browser;
try {
  for (let i = 0; i < 80; i++) {
    try {
      browser = await chromium.connectOverCDP("http://127.0.0.1:" + port, {
        timeout: 1500,
      });
      break;
    } catch {
      await sleep(250);
    }
  }
  assert(browser, "WebView2 did not start");
  const ctx = browser.contexts()[0];
  const p =
    ctx.pages()[0] || (await ctx.waitForEvent("page", { timeout: 6000 }));
  p.setDefaultTimeout(6000);
  p.on("pageerror", (e) => console.error(e));
  await p.waitForSelector("#page9");
  await p.waitForSelector("#ps5upload:enabled", { timeout: 15000 });
  await p.click("#ps5upload");
  await p.waitForSelector("#linkHost:enabled", { timeout: 15000 });
  await p.fill("#linkHost", "invalid");
  await p.click("#saveLink");
  await p.waitForFunction(() =>
    document.querySelector("#linkNote").textContent.includes("Укажите IP"),
  );
  await p.fill("#linkHost", "192.0.2.7");
  await p.click("#saveLink");
  await p.waitForFunction(
    () => document.querySelector("#ps").textContent === "PS5Upload",
  );
  assert.deepEqual(JSON.parse(readFileSync(join(dir, "link.json"), "utf8")), {
    provider: "ps5upload",
    host: "192.0.2.7",
  });
  if (process.env.SAKURA_CHECK_RELEASES === "1") {
    await p.click("#checkClient");
    await p.waitForSelector("#checkClient:enabled", { timeout: 30000 });
    assert.match(await p.innerText("#clientLatest"), /^\d+\.\d+\.\d+$/);
  }
  await p.screenshot({
    scale: "css",
    path: join(tmpdir(), "sakura-connect.png"),
  });
  await p.click("#chiaki");
  await p.waitForSelector("#saveLink:enabled", { timeout: 15000 });
  await p.click("#saveLink");
  await p.waitForFunction(
    () => document.querySelector("#ps").textContent === "Chiaki-ng",
  );
  await p.click("#testPadLink");
  await p.waitForSelector("#testPanel");
  assert.equal(await p.inputValue("#mode"), "padtest");
  assert.equal(await p.locator("#aiActivity").isVisible(), false);
  assert.equal(await p.locator("#goal").isVisible(), false);
  await p.selectOption("#padSource", "padclick");
  assert.match(await p.innerText("#padRoute"), /ViGEmBus/);
  await p.selectOption("#padSource", "padtest");
  await p.evaluate(() => {
    window.testPads = [
      {
        id: "Test Gamepad",
        mapping: "standard",
        index: 0,
        connected: true,
        buttons: Array.from({ length: 18 }, () => ({
          pressed: false,
          value: 0,
        })),
        axes: [0, 0, 0, 0],
      },
    ];
    Object.defineProperty(navigator, "getGamepads", {
      value: () => window.testPads,
      configurable: true,
    });
  });
  await p.bringToFront();
  await p.click("#go");
  await p.waitForSelector("#stop:enabled");
  if (fixture) {
    await p.waitForFunction(
      () => document.querySelector("#frame").naturalWidth > 0,
      undefined,
      { timeout: 12000 },
    );
    await p.waitForFunction(() =>
      document.querySelector("#testState").textContent.includes("Готово"),
    );
  }
  await p.evaluate(() => {
    const g = window.testPads[0];
    g.buttons[0] = { pressed: true, value: 1 };
    g.buttons[7] = { pressed: true, value: 0.75 };
    g.axes = [-0.7, 0.4, 0.5, -1];
  });
  await p.waitForSelector('[data-bit="16384"].down');
  await p.waitForSelector('[data-bit="512"].down');
  assert.equal(await p.innerText("#pressure1"), "75%");
  assert.equal(await p.innerText("#axisR"), "50 · -100");
  assert.match(await p.innerText("#lastPad"), /×/);
  await p.screenshot({
    scale: "css",
    path: join(
      tmpdir(),
      fixture ? "sakura-manual.png" : "sakura-manual-offline.png",
    ),
  });
  await p.click("#go");
  await p.waitForFunction(
    () => document.querySelector("#pressed").textContent === "Нет нажатий",
  );
  assert.equal(await p.innerText("#pressure1"), "0%");
  await p.evaluate(() => {
    const g = window.testPads[0];
    g.buttons.forEach((b) => {
      b.pressed = false;
      b.value = 0;
    });
    g.axes = [0, 0, 0, 0];
  });
  await p.click("#go");
  if (fixture) {
    await p.waitForFunction(() =>
      document.querySelector("#testState").textContent.includes("Готово"),
    );
    await p.evaluate(() => {
      window.testPads = [];
    });
  } else await p.click("#stop");
  await p.waitForSelector("#mode:enabled");
  await p.evaluate(() => {
    delete navigator.getGamepads;
    delete window.testPads;
  });
  await p.selectOption("#mode", "demo");
  await p.waitForSelector("#go");
  assert.equal(await p.locator("svg.outline [data-bit]").count(), 16);
  await p.waitForFunction(
    () => document.querySelector("#game").options.length >= 3,
  );
  await p.click("#go");
  await p.waitForSelector("#feed .note");
  await p.waitForSelector("#feed .note:nth-child(3)");
  await p.waitForFunction(
    () => !!document.querySelector('[data-bit="16384"].down'),
    undefined,
    { timeout: 13000 },
  );
  await sleep(450);
  await p.screenshot({
    scale: "css",
    path: join(tmpdir(), "sakura-preview.png"),
  });
  await p.click("#padFull");
  await p.waitForFunction(() => document.fullscreenElement?.id === "padCard");
  await p.click("#padFull");
  await p.waitForFunction(() => !document.fullscreenElement);
  await p.click("#go");
  await p.waitForFunction(() =>
    document.querySelector("#go").textContent.includes("Продолжить"),
  );
  await p.waitForFunction(
    () => document.querySelector("#pressed").textContent === "Нет нажатий",
  );
  await p.waitForFunction(
    () => document.querySelector("#ctxScore").textContent === "97 %",
  );
  await p.selectOption("#ctxLock", "foot");
  await p.waitForFunction(
    () => document.querySelector("#ctxScore").textContent === "Вручную",
  );
  await p.selectOption("#ctxLock", "");
  await p.click("#nav9");
  await p.click("#saveLink");
  await p.waitForFunction(() =>
    document
      .querySelector("#linkNote")
      .textContent.includes("остановите сессию"),
  );
  await p.click("#nav7");
  await p.waitForFunction(
    () => document.getElementById("root").value.length > 0,
  );
  await p.fill("#utterance", "Сакура, пауза");
  await p.click("#submitVoice");
  await p.waitForSelector("#lines div");
  await p.fill("#utterance", "Сакура, найди деревню");
  await p.click("#submitVoice");
  await p.waitForFunction(
    () => document.querySelector("#goal").value === "найди деревню",
  );
  await p.waitForFunction(() =>
    document.querySelector("#go").textContent.includes("Продолжить"),
  );
  async function checkCards(id) {
    await p.locator(id).evaluate((el) => {
      el.scrollTop = 0;
    });
    await sleep(300);
    const clipped = await p
      .locator(id + " .content")
      .evaluateAll((cards) =>
        cards.some(
          (c) =>
            c.scrollHeight > c.clientHeight + 2 ||
            c.scrollWidth > c.clientWidth + 2,
        ),
      );
    assert(!clipped, "Clipped settings in " + id);
  }
  await checkCards("#page7");
  await p.screenshot({
    scale: "css",
    path: join(tmpdir(), "sakura-voice.png"),
  });
  await p.click("#nav8");
  await p.waitForSelector("#connect");
  await checkCards("#page8");
  await p.screenshot({
    scale: "css",
    path: join(tmpdir(), "sakura-discord.png"),
  });
  await p.click("#nav0");
  await p.click("#stop");
  await p.waitForFunction(() =>
    document.querySelector("#go").textContent.includes("Старт"),
  );
  for (let i = 1; i < 7; i++) {
    await p.click("#nav" + i);
    await p.waitForSelector("#page" + i);
  }
  await p.click("#probe");
  await p.waitForFunction(
    () =>
      document.getElementById("progress").hidden &&
      document.getElementById("checkStatus").innerText.length > 0,
    undefined,
    { timeout: 40000 },
  );
  console.log(await p.locator("#checkStatus").innerText());
  await p.waitForSelector("#checks .component", { timeout: 4000 });
  console.log(await p.locator("#checks").innerText());
  await p.click("#nav1");
  await p.fill("#newGame", "Sakura Test");
  await p.click("#create");
  await p.waitForFunction(
    () => document.querySelector("#game").value === "Sakura Test",
  );
  await p.fill("#key", "foot.jump");
  await p.fill("#button", "square");
  await p.click("#bind");
  await p.waitForSelector("#bindings button");
  await p.click("#newMode");
  await p.fill("#modeId", "minigame.fishing");
  await p.fill("#modeLabel", "Рыбалка");
  await p.click("#saveMode");
  await p.waitForFunction(
    () => document.querySelector("#groupName").textContent === "Рыбалка",
  );
  await p.fill("#key", "cast");
  await p.fill("#button", "l1+cross");
  await p.selectOption("#press", "repeat");
  await p.fill("#holdMs", "180");
  await p.fill("#repeatCount", "3");
  await p.click("#bind");
  await p.waitForSelector("#bindings button");
  assert.match(await p.innerText("#bindings"), /180 мс × 3/);
  await p.locator("#modeList button").first().click();
  assert.match(await p.innerText("#bindings"), /square/);
  await p.locator("#modeList button").last().click();
  await p.click("#bindings button");
  assert.equal(await p.inputValue("#key"), "minigame.fishing.cast");
  assert.equal(await p.inputValue("#repeatCount"), "3");
  await p.click("#scan");
  await p.waitForSelector("#scanDialog[open]");
  await p.click("#cancelScan");
  await p.selectOption("#game", "GTA VI");
  await p.waitForFunction(
    () => document.querySelectorAll("#modeList button").length === 4,
  );
  await p.locator('#modeList button[title="vehicle"]').click();
  await p.locator("#bindings button").first().click();
  await p.locator("#page1").evaluate((el) => (el.scrollTop = 0));
  await p.waitForSelector("#toast", { state: "hidden" });
  await p.screenshot({
    scale: "css",
    path: join(tmpdir(), "sakura-contexts.png"),
  });
  await p.click("#nav0");
  await p.waitForSelector("#toast", { state: "hidden" });
  await p.selectOption("#mode", "play");
  if (!(await p.locator("#ai.connected").count())) {
    await p.click("#go");
    await p.waitForSelector("#toast");
    assert.match(await p.innerText("#toast"), /модель/);
  }
  console.log(
    "Window, connection wizard, manual pad, demo, controls, pages, diagnostics, bindings and missing-model guard OK",
  );
  await p.click("#close");
} finally {
  await browser?.close().catch(() => {});
  if (child.exitCode === null) child.kill();
  if (video && video.exitCode === null) video.kill();
}
