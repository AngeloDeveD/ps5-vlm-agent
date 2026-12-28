// Exercise the packaged WebView2 with real IPC and a temporary data directory.
import { chromium } from "playwright-core";
import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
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
  await p.click("#nav0");
  await p.waitForSelector("#toast", { state: "hidden" });
  await p.selectOption("#mode", "play");
  if (!(await p.locator("#ai.connected").count())) {
    await p.click("#go");
    await p.waitForSelector("#toast");
    assert.match(await p.innerText("#toast"), /модель/);
  }
  console.log(
    "Window, demo, controls, pages, diagnostics, bindings and missing-model guard OK",
  );
  await p.click("#close");
} finally {
  await browser?.close().catch(() => {});
  if (child.exitCode === null) child.kill();
}
