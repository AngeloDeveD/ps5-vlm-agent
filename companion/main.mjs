import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { discord } from "./discord.mjs";
import { canControl, parse, status } from "./policy.mjs";

const send = (msg) => process.stdout.write(JSON.stringify(msg) + "\n");
const ui = (type, value) => send({ kind: "ui", data: { type, value } });
let options = {},
  ctx = null,
  worker,
  serial = 0,
  seq = 0,
  mic = false,
  busy = false,
  speaking = false;
let lastComment = Date.now(),
  previous = "",
  lastError = "",
  lastErrorTime = 0,
  timeout;
const pending = new Map(),
  history = new Map();
function error(text) {
  if (text === lastError && Date.now() - lastErrorTime < 5000) return;
  lastError = text;
  lastErrorTime = Date.now();
  ui("error", text);
}
function request(kind, data) {
  const id = ++serial;
  send({ kind, id, ...data });
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      pending.delete(id);
      resolve(null);
    }, 7500);
    pending.set(id, (result) => {
      clearTimeout(timer);
      pending.delete(id);
      resolve(result);
    });
  });
}
const bot = discord({
  options: () => options,
  ui,
  handle,
  audio,
  finish,
  clear: (user) => history.delete("voice" + user),
});
const python = () => join(options.root, "python", "python.exe");
function audio(msg) {
  if (!worker && ["interrupt", "drop", "quiet", "ptt"].includes(msg.kind))
    return;
  if (!worker) {
    if (!existsSync(python())) {
      error("Подготовь зависимости на вкладке «Голос»");
      return false;
    }
    const child = (worker = spawn(
      python(),
      ["-B", "-u", "-W", "ignore", "speech.py"],
      {
        windowsHide: true,
        stdio: ["pipe", "pipe", "ignore"],
        env: { ...process.env, PYTHONIOENCODING: "utf-8" },
      },
    ));
    child.on("error", () => error("Ошибка запуска голоса"));
    child.stdin.on("error", () => {});
    child.on("close", () => {
      if (worker !== child) return;
      worker = undefined;
      mic = false;
      ui("mic", false);
      finish(seq);
      error("Процесс речи остановлен. Проверь зависимости.");
    });
    createInterface({ input: child.stdout }).on("line", (line) => {
      if (child !== worker) return;
      try {
        onAudio(JSON.parse(line));
      } catch {
        error("Ошибка обработки аудио");
      }
    });
    audio({ kind: "options", value: options });
  }
  if (
    msg.kind === "audio" &&
    !msg.final &&
    worker.stdin.writableLength > 500000
  )
    return false;
  worker.stdin.write(JSON.stringify(msg) + "\n");
  return true;
}
function onAudio(msg) {
  const { type, value, source } = msg;
  if (type === "heard") {
    if (source !== "local" && !bot.canHear(source)) return;
    if (source === "local" && !msg.ptt && bot.live()) return;
    if (source === "local") ui("recognized", value);
    const cmd = parse(value, !msg.ptt);
    if (cmd && cmd.action !== "ask")
      log(source === "local" ? "Ты" : "Discord", value);
    if (cmd)
      void handle(source, cmd, source === "local" ? "local" : "voice").catch(
        () => error("Ошибка диалога"),
      );
  } else if (type === "pcm") {
    if (msg.seq === seq) bot.play(Buffer.from(value, "base64"), seq);
  } else if (type === "finished") finish(value);
  else if (type === "error") error(value);
  else {
    if (type === "mic") mic = value;
    ui(type, value);
  }
}
function finish(n) {
  if (n !== seq) return;
  clearTimeout(timeout);
  speaking = false;
  ui("speaking", false);
  setTimeout(() => {
    if (seq === n) audio({ kind: "quiet", value: false });
  }, 300);
}
function interrupt() {
  seq++;
  bot.stop();
  audio({ kind: "interrupt" });
  if (speaking) finish(seq);
}
function say(text, remote) {
  if (!options.silero) {
    error("Для озвучки выбери Silero TTS");
    return;
  }
  interrupt();
  if (!audio({ kind: "say", text, remote, seq })) return;
  speaking = true;
  audio({ kind: "quiet", value: true });
  ui("speaking", true);
  const n = seq;
  timeout = setTimeout(() => finish(n), 45000);
}
function log(name, text) {
  ui("line", { name, text });
}
async function handle(user, cmd, route) {
  const local = user === "local",
    remote = route === "voice";
  if (remote && !bot.canHear(user)) return "";
  let reply;
  if (cmd.action === "ask") {
    if (busy) return "Секунду, я ещё отвечаю.";
    busy = true;
    ui("busy", true);
    const key = route + user;
    const text = cmd.text.slice(0, 360);
    const memory = history.get(key) || [];
    const generation = seq;
    try {
      log(local ? "Ты" : route === "event" ? "Игра" : "Discord", text);
      const prompt = JSON.stringify({
        характер: options.persona,
        режим: options.style,
        вопрос: text,
        игра: ctx,
        диалог: memory,
      }).slice(0, 3500);
      const response = await request("ask", { prompt });
      if (generation !== seq || (remote && !bot.canHear(user))) return "";
      reply =
        response ||
        (ctx
          ? status(ctx)
          : "Для разговора запусти модель на вкладке «Модели».");
      if (history.size >= 32) history.delete(history.keys().next().value);
      history.set(key, [...memory, [text, reply]].slice(-3));
    } finally {
      busy = false;
      ui("busy", false);
    }
  } else if (cmd.action === "status") reply = status(ctx);
  else if (!canControl(options, user))
    reply = "Управлять игрой может владелец или выбранный друг.";
  else if (cmd.action === "interrupt") {
    interrupt();
    return "";
  } else {
    interrupt();
    reply = (await request("action", cmd)) || "Нет ответа от игры";
  }
  if (remote && !bot.canHear(user)) return "";
  log("Сакура", reply);
  if ((local || remote || route === "event") && options.silero)
    say(reply, remote || (route === "event" && bot.live()));
  return reply;
}
function context(data) {
  const changed = data?.count !== ctx?.count || data?.game !== ctx?.game;
  ctx = data;
  if (!ctx) {
    previous = "";
    return;
  }
  if (
    !changed ||
    !ctx.count ||
    ctx.paused ||
    speaking ||
    busy ||
    !options.silero ||
    options.style === "quiet" ||
    (!mic && !bot.hasListeners())
  )
    return;
  const stream = options.style === "stream";
  const fact = stream ? ctx.scene : ctx.result || ctx.goal;
  if (
    !fact ||
    fact === previous ||
    Date.now() - lastComment < (stream ? 12000 : 45000)
  )
    return;
  previous = fact;
  lastComment = Date.now();
  void handle(
    "event",
    {
      action: "ask",
      text: stream
        ? "Коротко и с юмором прокомментируй сцену"
        : "Расскажи о новом результате или цели",
    },
    "event",
  );
}
async function dispatch(msg) {
  const { kind, value } = msg;
  if (msg.options) {
    const next = msg.options;
    if (worker && options.root !== next.root) {
      worker.kill();
      worker = undefined;
      mic = false;
      ui("mic", false);
    }
    if (
      options.guild &&
      (options.guild !== next.guild || options.channel !== next.channel)
    )
      bot.disconnect();
    options = next;
    if (worker && kind === "save") audio({ kind: "options", value: options });
  }
  switch (kind) {
    case "context":
      context(msg.data);
      break;
    case "answer":
      pending.get(msg.id)?.(msg.reply);
      break;
    case "connect":
      await bot.connect(msg.token);
      break;
    case "disconnect":
    case "forget":
      bot.disconnect();
      history.clear();
      break;
    case "join":
      await bot.join();
      break;
    case "leave":
      bot.leave();
      break;
    case "mute":
      bot.toggle();
      break;
    case "interrupt":
      interrupt();
      break;
    case "ptt":
      if (mic) {
        if (value) interrupt();
        audio({ kind, value });
      }
      break;
    case "mic":
    case "devices":
      audio({ kind, value });
      break;
    case "test":
      say("Привет! Я Сакура. Давай поиграем вместе.", false);
      break;
    case "submit":
      if (parse(value).action !== "ask") log("Ты", value);
      await handle("local", parse(value), "local");
      break;
    case "probe":
      ui("probe", existsSync(python()));
      break;
  }
}
createInterface({ input: process.stdin })
  .on("line", (line) => {
    try {
      dispatch(JSON.parse(line)).catch((e) => error(e.message));
    } catch {
      error("Ошибка команды");
    }
  })
  .on("close", () => {
    worker?.kill();
    process.exit(0);
  });
setInterval(() => send({ kind: "context" }), 500);
