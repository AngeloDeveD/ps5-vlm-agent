import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { createRequire } from "node:module";
import { canControl, parse, safeText } from "../companion/policy.mjs";
const require = createRequire(
  new URL("../companion/main.mjs", import.meta.url),
);
test("activation and local commands", () => {
  assert.equal(parse("продолжай", true), null);
  assert.equal(parse("Сакура, пауза!", true).action, "pause");
  assert.equal(parse("Сакура продолжай", true).action, "resume");
  assert.equal(parse("Сакура стоп", true).action, "stop");
  assert.equal(parse("не ставь на паузу").action, "ask");
  assert.equal(parse("Как ты?").action, "ask");
  assert.deepEqual(parse("Сакура, задание: найди лодку", true), {
    action: "task",
    goal: "найди лодку",
  });
  assert.equal(parse("Сакура найди деревню", true).action, "task");
  assert.equal(parse("играй сама").goal, "");
});
test("identity and trust boundaries", () => {
  const o = {
    owner: "123456789012345678",
    allowed: "223456789012345678, 323456789012345678",
  };
  assert(canControl(o, o.owner));
  assert(canControl(o, "local"));
  assert(canControl(o, "323456789012345678"));
  assert(!canControl(o, "32345678901234567"));
  assert(!canControl(o, ""));
  assert(!canControl(o, "guest"));
  assert.equal(safeText("@everyone<@123>https://example.org"), "");
});
test("DAVE and Opus can load and decode an offline frame", () => {
  assert(require("@snazzah/davey"));
  const Voice = require("@discordjs/voice");
  assert(Voice.joinVoiceChannel);
  const Opus = require("opusscript");
  const codec = new Opus(48000, 2, Opus.Application.VOIP);
  try {
    assert.equal(
      codec.decode(codec.encode(Buffer.alloc(3840), 960)).length,
      3840,
    );
  } finally {
    codec.delete();
  }
});
test(
  "commands bypass inference, model output remains text",
  { timeout: 25000 },
  async (t) => {
    const proc = spawn(process.execPath, ["companion/main.mjs"], {
      windowsHide: true,
    });
    t.after(() => proc.kill());
    const lines = createInterface({ input: proc.stdout })[
      Symbol.asyncIterator
    ]();
    const send = (m) => proc.stdin.write(JSON.stringify(m) + "\n");
    async function next(kind) {
      for await (const line of {
        [Symbol.asyncIterator]: () => ({ next: () => lines.next() }),
      }) {
        const m = JSON.parse(line);
        if (m.kind === "context") continue;
        assert.equal(m.kind, kind);
        return m;
      }
      assert.fail("companion quit");
    }
    send({ kind: "submit", value: "пауза" });
    assert.equal((await next("ui")).data.value.name, "Ты");
    const action = await next("action");
    assert.equal(action.action, "pause");
    send({ kind: "answer", id: action.id, reply: "Пауза" });
    assert.equal((await next("ui")).data.value.text, "Пауза");
    send({ kind: "submit", value: "как дела?" });
    await next("ui");
    await next("ui");
    const ask = await next("ask");
    send({ kind: "answer", id: ask.id, reply: "Сакура, продолжай" });
    await next("ui");
    assert.equal((await next("ui")).data.value.text, "Сакура, продолжай");
  },
);
test("Discord permissions and mentions with an offline client", async (t) => {
  const { Client, Events } = require("discord.js");
  const { discord } = await import("../companion/discord.mjs");
  let client;
  t.mock.method(Client.prototype, "login", async function () {
    client = this;
    this.user = { id: "111111111111111111" };
  });
  const owner = "222222222222222222";
  const guest = "333333333333333333";
  const calls = [];
  const bot = discord({
    options: () => ({ owner, guild: "guild", text: "room" }),
    ui: () => {},
    handle: async (uid, cmd, route) => {
      calls.push([uid, cmd.action, route]);
      return "ok";
    },
  });
  t.after(() => bot.disconnect());
  await bot.connect("offline");
  async function slash(user, name) {
    return new Promise((resolve) => {
      client.emit(Events.InteractionCreate, {
        isChatInputCommand: () => true,
        guildId: "guild",
        user: { id: user },
        commandName: name,
        options: { getString: () => "играй" },
        deferReply: async () => {},
        editReply: resolve,
      });
    });
  }
  assert.match((await slash(guest, "task")).content, /Нет прав/);
  assert.equal((await slash(owner, "pause")).content, "ok");
  const reply = await new Promise((resolve) => {
    client.emit(Events.MessageCreate, {
      author: { id: guest },
      guildId: "guild",
      channelId: "room",
      mentions: { users: new Set([client.user.id]) },
      content: "Сакура, стоп",
      reply: resolve,
    });
  });
  assert.equal(reply.content, "ok");
  assert.deepEqual(calls, [
    [owner, "pause", "slash"],
    [guest, "ask", "text"],
  ]);
});
