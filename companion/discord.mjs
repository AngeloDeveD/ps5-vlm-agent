import {
  Client,
  GatewayIntentBits as Intent,
  ChannelType,
  Events,
  MessageFlags,
} from "discord.js";
import {
  createAudioPlayer,
  createAudioResource,
  joinVoiceChannel,
  entersState,
  VoiceConnectionStatus as State,
  EndBehaviorType,
  AudioPlayerStatus,
  StreamType,
} from "@discordjs/voice";
import Opus from "opusscript";
import { Readable } from "node:stream";
import { canControl, id, safeText } from "./policy.mjs";

const commands = Object.entries({
  join: "Подключить Сакуру к выбранному каналу",
  leave: "Выйти из голосового канала",
  status: "Что происходит в игре",
  task: "Поставить цель в игре",
  pause: "Пауза",
  resume: "Продолжить игру",
  stop: "Остановить игру",
  mute: "Включить или выключить голос бота",
  listen:
    "Разрешить обработку моей речи до выхода из канала или отозвать согласие",
}).map(([name, description]) => ({
  name,
  description,
  ...(name === "task"
    ? {
        options: [
          {
            type: 3,
            name: "goal",
            description: "Задание или «свободная игра»",
            required: true,
            max_length: 300,
          },
        ],
      }
    : {}),
}));

export function discord({ options, ui, handle, audio, finish, clear }) {
  let client,
    connection,
    player,
    channel,
    muted = false,
    sequence,
    attempt = 0;
  const consent = new Set(),
    active = new Map(),
    speaking = new Set();
  const error = (value) => ui("error", value);
  const refresh = () => {
    const users = channel
      ? [...channel.members.values()]
          .filter((m) => !m.user.bot)
          .map((m) => ({
            name: m.displayName,
            allowed: consent.has(m.id),
            talking: speaking.has(m.id),
          }))
      : [];
    ui("members", users);
  };
  function revoke(user) {
    consent.delete(user);
    active.get(user)?.destroy();
    active.delete(user);
    speaking.delete(user);
    audio({ kind: "drop", value: user });
    clear(user);
  }
  function leave() {
    for (const user of consent) revoke(user);
    player?.stop(true);
    player = undefined;
    const old = connection;
    connection = channel = undefined;
    if (old && old.state.status !== State.Destroyed) old.destroy();
    refresh();
    ui("channel", "Вне голосового канала");
  }
  function disconnect() {
    ++attempt;
    leave();
    client?.destroy();
    client = undefined;
    ui("bot", "Отключён");
  }
  function receive(conn, user) {
    if (
      conn !== connection ||
      !consent.has(user) ||
      active.has(user) ||
      !channel.members.has(user) ||
      !options().vosk
    )
      return;
    const stream = conn.receiver.subscribe(user, {
      end: { behavior: EndBehaviorType.AfterSilence, duration: 600 },
    });
    const codec = new Opus(48000, 2, Opus.Application.VOIP);
    active.set(user, stream);
    speaking.add(user);
    refresh();
    stream.on("data", (buf) => {
      if (active.get(user) !== stream || !consent.has(user)) return;
      try {
        audio({
          kind: "audio",
          source: user,
          value: codec.decode(buf).toString("base64"),
          final: false,
        });
      } catch {
        stream.destroy();
      }
    });
    stream.on("error", () =>
      error("Discord не передал звук. Используй текст."),
    );
    stream.on("close", () => {
      codec.delete();
      if (active.get(user) !== stream) return;
      active.delete(user);
      speaking.delete(user);
      if (consent.has(user))
        audio({ kind: "audio", source: user, value: "", final: true });
      refresh();
    });
  }
  async function join() {
    const o = options();
    const target = client?.guilds.cache
      .get(o.guild)
      ?.channels.cache.get(o.channel);
    if (target?.type !== ChannelType.GuildVoice)
      throw Error("Выбери голосовой канал и подключи бота");
    leave();
    const conn = (connection = joinVoiceChannel({
      channelId: target.id,
      guildId: target.guildId,
      adapterCreator: target.guild.voiceAdapterCreator,
      selfDeaf: false,
      selfMute: false,
      daveEncryption: true,
    }));
    conn.on("error", () => error("Ошибка голосового канала Discord"));
    conn.on(State.Disconnected, async () => {
      if (connection !== conn) return;
      ui("channel", "Переподключение…");
      try {
        await entersState(conn, State.Ready, 12000);
      } catch {
        if (connection === conn) {
          leave();
          error("Голосовая связь потеряна. Доступен текст.");
        }
      }
    });
    conn.on(State.Ready, () => {
      if (connection === conn) ui("channel", target.name);
    });
    try {
      await entersState(conn, State.Ready, 15000);
    } catch {
      if (connection === conn) leave();
      throw Error("Не удалось войти в канал. Проверь права Connect и Speak.");
    }
    if (connection !== conn) return;
    channel = target;
    const p = (player = createAudioPlayer());
    p.on(AudioPlayerStatus.Idle, () => {
      if (p === player) finish(sequence);
    });
    p.on("error", () => {
      error("Не получилось озвучить ответ");
      finish(sequence);
    });
    conn.subscribe(p);
    conn.receiver.speaking.on("start", (user) => receive(conn, user));
    refresh();
    await target
      .send({
        content:
          "Я Сакура, игровой ИИ. Обрабатываю речь локально без аудиозаписи. Введи /listen, чтобы разрешить обработку своего голоса. Повторная команда отменяет согласие.",
      })
      .catch(() => {});
  }
  function toggle() {
    muted = !muted;
    if (muted) player?.stop(true);
    ui("muted", muted);
    return muted ? "Голос выключен" : "Голос включён";
  }
  async function command(i) {
    if (!i.isChatInputCommand() || i.guildId !== options().guild) return;
    const user = i.user.id,
      action = i.commandName;
    await i.deferReply({ flags: MessageFlags.Ephemeral });
    let result;
    if (action === "listen") {
      if (!channel?.members.has(user))
        result = "Сначала войди в мой голосовой канал";
      else if (consent.has(user)) {
        revoke(user);
        result = "Обработка речи выключена";
      } else {
        consent.add(user);
        result =
          "Обрабатываю твою речь до выхода или повторной команды. Обращайся по имени «Сакура».";
      }
      refresh();
    } else if (["join", "leave", "mute"].includes(action)) {
      if (user !== options().owner) result = "Только для владельца";
      else if (action === "mute") result = toggle();
      else if (action === "leave") {
        leave();
        result = "Вышла из канала";
      } else {
        await join();
        result = "В канале. Для обработки своего голоса введи /listen";
      }
    } else if (action === "status" || canControl(options(), user)) {
      const goal = i.options.getString("goal");
      result = await handle(
        user,
        { action, goal: goal === "свободная игра" ? "" : goal },
        "slash",
      );
    } else result = "Нет прав управления игрой";
    await i.editReply({
      content: safeText(result),
      allowedMentions: { parse: [] },
    });
  }
  async function connect(token) {
    disconnect();
    const o = options(),
      n = attempt;
    if (!id(o.owner)) throw Error("Укажи свой Discord ID");
    ui("bot", "Подключение…");
    const c = (client = new Client({
      intents: [Intent.Guilds, Intent.GuildVoiceStates, Intent.GuildMessages],
      allowedMentions: { parse: [], repliedUser: false },
    }));
    c.on("error", () => error("Ошибка Discord Gateway"));
    c.on(Events.VoiceStateUpdate, (old, v) => {
      if (!channel) return;
      if (old.channelId === channel.id && v.channelId !== channel.id)
        revoke(v.id);
      refresh();
    });
    c.on(Events.InteractionCreate, (i) =>
      command(i).catch(() => {
        error("Ошибка команды Discord");
        if (i.deferred)
          i.editReply("Проверь подключение и права бота").catch(() => {});
      }),
    );
    c.on(Events.MessageCreate, async (m) => {
      const cfg = options();
      if (
        m.author.bot ||
        m.guildId !== cfg.guild ||
        m.channelId !== cfg.text ||
        !m.mentions.users.has(c.user.id)
      )
        return;
      try {
        const answer = await handle(
          m.author.id,
          { action: "ask", text: m.content.replace(/<@!?\d+>/g, "").trim() },
          "text",
        );
        if (answer && c === client)
          await m.reply({
            content: safeText(answer),
            allowedMentions: { parse: [], repliedUser: false },
          });
      } catch {
        error("Нет доступа к текстовому каналу");
      }
    });
    c.once(Events.ClientReady, async () => {
      if (n !== attempt) return;
      ui("bot", c.user.username);
      ui(
        "guilds",
        [...c.guilds.cache.values()].map((g) => ({
          id: g.id,
          name: g.name,
          channels: [...g.channels.cache.values()]
            .filter((ch) =>
              [ChannelType.GuildVoice, ChannelType.GuildText].includes(ch.type),
            )
            .map((ch) => ({
              id: ch.id,
              name: ch.name,
              voice: ch.type === ChannelType.GuildVoice,
            })),
        })),
      );
      const guild = c.guilds.cache.get(o.guild);
      if (!guild) {
        ui("channel", "Выбери сервер и подключись повторно");
        return;
      }
      try {
        for (const cmd of commands) {
          if (n !== attempt) return;
          await guild.commands.create(cmd);
        }
      } catch {
        error("Проверь право applications.commands");
      }
    });
    try {
      await c.login(token);
    } catch {
      if (n === attempt) {
        disconnect();
        throw Error("Проверь токен бота и подключение Discord");
      }
    }
  }
  return {
    join,
    leave,
    disconnect,
    connect,
    toggle,
    canHear: (u) => consent.has(u) && channel?.members.has(u),
    live: () => !!channel,
    hasListeners: () => consent.size > 0,
    stop: () => player?.stop(true),
    play: (pcm, seq) => {
      if (!player || muted) return finish(seq);
      sequence = seq;
      player.play(
        createAudioResource(Readable.from([pcm]), {
          inputType: StreamType.Raw,
        }),
      );
    },
  };
}
