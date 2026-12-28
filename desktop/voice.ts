import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./voice.css";

const icon = (s: string) => `<i data-lucide="${s}"></i>`;
const path = (field: string, title: string) =>
  `<label for="${field}">${title}</label><div class="row"><input id="${field}" placeholder="Не выбрано" readonly><button id="pick-${field}">${icon("folder-open")}Выбрать</button></div>`;
export const voicePages = `
<section id="page7" class="page talk" hidden>
<article class="content voiceTop"><div class="row"><span class="orb">${icon("mic")}</span>
<div class="grow"><h2>Голос Сакуры</h2><small id="speechStatus">Микрофон выключен</small></div>
<button id="devices">${icon("refresh-cw")}Устройства</button>
<button class="primary" id="micToggle">Включить микрофон</button></div>
<div class="wave"><b id="level"></b></div>
<div class="cols"><div><label>Микрофон</label><select id="input"></select></div>
<div><label>Вывод звука</label><select id="output"></select></div></div>
<p><kbd>F9</kbd> Удерживай для команды или скажи «Сакура, найди деревню». В голосовом канале Discord локально доступна только F9.</p>
<div class="row"><select id="activation"><option value="wake">«Сакура» и F9</option><option value="key">Только F9</option></select><small id="recognized">Здесь появится распознанная фраза</small></div>
</article>
<div class="cols">
<article class="content"><h2>Характер и речь</h2>
<div class="row"><select id="style"><option value="quiet">Спокойная</option><option value="partner">Напарница</option><option value="stream">Стример</option></select>
<select id="voice"><option value="xenia">Ксения</option><option value="baya">Байя</option><option value="kseniya">Ксения II</option><option value="aidar">Айдар</option></select></div>
<label>Как со мной общаться</label><textarea id="persona" maxlength="400" rows="2"></textarea>
<label>Громкость <output id="vol"></output></label><input type="range" min="0" max="100" id="volume">
<label>Темп <output id="rateVoice"></output></label><input type="range" min="75" max="125" id="speed">
<div class="row actions"><button class="primary" id="voiceSave">Сохранить</button><button id="sayTest">${icon("volume-2")}Проверить</button></div>
</article>
<article class="content thread"><div class="row"><h2 class="grow">Диалог</h2><button id="interrupt" title="Прервать ответ">${icon("square")}</button></div>
<div id="lines"><p>Спроси, что происходит в игре, или отправь команду «Задание, найти укрытие».</p></div>
<div class="row"><input id="utterance" placeholder="Скажи или напиши…" maxlength="300"><button class="primary" id="submitVoice" title="Отправить">${icon("send")}</button></div>
</article></div>
<article class="content"><h2>Локальные компоненты</h2>
<p id="runtimeState">Выбери диск со свободным местом и установи библиотеки. Модели подключаются отдельно.</p>
${path("root", "Папка для библиотек")}
<div class="row actions"><button id="installStt">Установить распознавание</button><button id="installTts">Установить голос и распознавание</button></div>
${path("vosk", "Папка модели Vosk · small-ru-0.22")}
${path("silero", "Пакет Silero TTS · v5_4_ru.pt")}
<p>Открывай только проверенные пакеты Silero. Файлы .pt могут выполнять код. Инструкции и источники указаны в README.</p>
</article></section>
<section id="page8" class="page talk" hidden>
<article class="content voiceTop"><div class="row"><span class="orb">${icon("headphones")}</span><div class="grow"><h2>Discord</h2><small id="bot">Отключён</small></div>
<button id="disconnect">Отключить</button><button class="primary" id="connect">Подключить</button></div>
<p>Пригласи бота на сервер с правами bot и applications.commands. Введи токен и свой ID. После подключения выбери каналы и подключись повторно.</p>
<div class="cols"><div><label>Токен бота</label><div class="row"><input type="password" id="token" autocomplete="off" placeholder="Только для локального хранения"><button id="forget">Забыть</button></div></div>
<div><label>ID владельца</label><input id="owner" inputmode="numeric" maxlength="20" placeholder="Твой Discord ID"></div></div>
<label class="check"><input type="checkbox" id="auto"> Подключать бота при запуске Sakura</label>
</article>
<div class="cols"><article class="content"><h2>Каналы и доступ</h2>
<label>Сервер</label><select id="guild"></select>
<label>Голосовой канал</label><select id="channel"></select>
<label>Текстовый канал для упоминаний</label><select id="text"></select>
<label>Кто ещё может управлять игрой</label><input id="allowed" placeholder="ID друзей через запятую" maxlength="512">
<p>По умолчанию управляешь только ты. Упоминания в чате открывают обычный диалог.</p>
<button id="saveDiscord">Сохранить настройки</button>
</article>
<article class="content"><h2>Голосовая комната</h2><div class="row"><button class="primary" id="join">Войти</button><button id="leave">Выйти</button><button id="mute">Выключить голос</button></div>
<p id="room">Вне голосового канала</p><div id="members"></div>
<p>Каждый участник сам включает распознавание своей речи через <kbd>/listen</kbd>. Повторная команда отменяет согласие. Аудио не сохраняется.</p>
<div class="shortcuts">/join　/leave　/status　/task　/pause　/resume　/stop　/mute</div>
</article></div></section>`;

type Choice = {
  id: string;
  name: string;
  voice?: boolean;
  input?: boolean;
  output?: boolean;
};
type Guild = Choice & { channels: Choice[] };
type Options = Record<string, string | number | boolean | null>;
const field = (id: string) => document.getElementById(id) as HTMLInputElement;
const set = (id: string, t: string) => {
  field(id).textContent = t;
};
const voice = (action: string, data: unknown = null) =>
  invoke("voice", { action, data });
export const setGoal = (goal: string) => voice("task", goal);
export async function setupVoice(notify: (t: unknown) => void, go: () => void) {
  let mic = false,
    speaking = false,
    busy = false,
    guilds: Guild[] = [];
  const { options, token } = await invoke<{ options: Options; token: boolean }>(
    "voice",
    { action: "settings" },
  );
  const defaults: Options = {
    activation: "wake",
    voice: "xenia",
    style: "partner",
    persona:
      "Общайся по-дружески, с лёгким юмором. Говори о том, что видишь в игре.",
  };
  const fields = [
    "voice",
    "activation",
    "persona",
    "style",
    "owner",
    "allowed",
  ];
  for (const key of fields)
    field(key).value = String(options[key] || defaults[key] || "");
  field("volume").value = String(options.volume ?? 80);
  field("speed").value = String(options.speed ?? 100);
  field("auto").checked = !!options.auto;
  if (token) field("token").placeholder = "Токен сохранён в Windows";
  function update() {
    set("vol", field("volume").value + " %");
    set("rateVoice", field("speed").value + " %");
    const label = speaking
      ? "Говорит"
      : busy
        ? "Обрабатывает"
        : mic
          ? "Слушает"
          : "Микрофон выключен";
    set("speechStatus", label);
    set("micStatus", speaking || busy || mic ? label : "Голос");
    field("micQuick").classList.toggle("selected", mic);
    set("micToggle", mic ? "Выключить микрофон" : "Включить микрофон");
    if (!mic) field("level").style.width = "0%";
  }
  field("speed").oninput = field("volume").oninput = update;
  update();
  const select = (key: string, items: Choice[], fallback = "Не выбрано") => {
    const el = document.getElementById(key) as HTMLSelectElement;
    const current = el.value || String(options[key] || "");
    if (current && !items.some((v) => v.id === current))
      items = [...items, { id: current, name: current }];
    el.replaceChildren(
      new Option(fallback, ""),
      ...items.map((c) => new Option(c.name, c.id)),
    );
    el.value = current;
  };
  const channels = () => {
    const list =
      guilds.find((g) => g.id === field("guild").value)?.channels || [];
    select(
      "channel",
      list.filter((c) => c.voice),
    );
    select(
      "text",
      list.filter((c) => !c.voice),
    );
  };
  field("guild").onchange = () => {
    for (const key of ["channel", "text"]) options[key] = field(key).value = "";
    channels();
  };
  select("guild", []);
  channels();
  for (const k of ["input", "output"]) select(k, [], "По умолчанию");
  const save = () =>
    voice("save", {
      ...Object.fromEntries(
        [...fields, "guild", "channel", "text", "input", "output"].map((k) => [
          k,
          field(k).value.trim(),
        ]),
      ),
      volume: Number(field("volume").value),
      speed: Number(field("speed").value),
      auto: field("auto").checked,
    });
  function click(id: string, fn: () => unknown) {
    field(id).onclick = () => void Promise.resolve().then(fn).catch(notify);
  }
  for (const key of ["root", "vosk", "silero"]) {
    field(key).value = String(options[key] || "");
    click("pick-" + key, async () => {
      const value = await invoke<string>("voice_pick", { field: key });
      if (value) {
        field(key).value = value;
        await save();
        await voice("probe");
      }
    });
  }
  for (const k of ["voiceSave", "saveDiscord"])
    click(k, async () => {
      await save();
      notify("Настройки сохранены");
    });
  const toggle = async () => {
    if (!mic) await save();
    await voice("mic", !mic);
  };
  click("micToggle", toggle);
  click("micQuick", () => (mic ? toggle() : go()));
  for (const [id, cmd] of Object.entries({
    sayTest: "test",
    devices: "devices",
    join: "join",
    interrupt: "interrupt",
    leave: "leave",
    mute: "mute",
    disconnect: "disconnect",
  }))
    click(id, async () => {
      if (["test", "devices", "join"].includes(cmd)) await save();
      await voice(cmd);
    });
  click("connect", async () => {
    if (!/^\d{16,20}$/.test(field("owner").value.trim()))
      throw Error("Проверь ID владельца");
    await save();
    const t = field("token").value.trim();
    field("token").value = "";
    await voice("connect", t);
    field("token").placeholder = "Токен сохранён в Windows";
  });
  click("forget", async () => {
    await voice("forget");
    field("token").value = "";
    field("token").placeholder = "Токен удалён";
  });
  click("submitVoice", async () => {
    const text = field("utterance").value.trim();
    if (!text) return;
    field("utterance").value = "";
    await save();
    await voice("submit", text);
  });
  field("utterance").onkeydown = (e) => {
    if (e.key === "Enter") field("submitVoice").click();
  };
  for (const key of ["installStt", "installTts"])
    click(key, async () => {
      field("installTts").disabled = field("installStt").disabled = true;
      set(
        "runtimeState",
        "Подготовка библиотек… Это может занять несколько минут.",
      );
      try {
        await invoke("voice_install", { tts: key === "installTts" });
        await voice("devices");
        set("runtimeState", "Зависимости установлены и проверены");
      } catch (e) {
        set("runtimeState", String(e));
      } finally {
        field("installTts").disabled = field("installStt").disabled = false;
      }
    });
  await listen<{ type: string; value: any }>(
    "voice-event",
    ({ payload: { type, value } }) => {
      switch (type) {
        case "offline":
          mic = speaking = busy = false;
          set("bot", value);
          break;
        case "mic":
          mic = value;
          break;
        case "speaking":
          speaking = value;
          break;
        case "busy":
          busy = value;
          break;
        case "level":
          field("level").style.width = value + "%";
          return;
        case "recognized":
          set("recognized", value);
          break;
        case "error":
          notify(value);
          break;
        case "probe":
          set(
            "runtimeState",
            value
              ? "Среда речи найдена. Проверь устройства и выбери модели."
              : "Для полного набора нужно 5 ГБ на время установки. Веса моделей не скачиваются.",
          );
          break;
        case "devices":
          for (const k of ["input", "output"])
            select(
              k,
              value.filter((v: Record<string, boolean>) => v[k]),
              "По умолчанию",
            );
          break;
        case "guilds":
          guilds = value;
          select("guild", guilds);
          channels();
          break;
        case "bot":
          set("bot", value);
          break;
        case "channel":
          set("room", value);
          break;
        case "muted":
          set("mute", value ? "Включить голос" : "Выключить голос");
          break;
        case "members": {
          const list = field("members");
          list.replaceChildren();
          for (const m of value) {
            const el = document.createElement("div");
            el.textContent = m.name + (m.allowed ? " · /listen" : "");
            el.classList.toggle("active", m.talking);
            list.append(el);
          }
          break;
        }
        case "line": {
          const lines = field("lines");
          lines.querySelector("p")?.remove();
          const li = document.createElement("div");
          const author = document.createElement("b");
          author.textContent = value.name;
          li.classList.toggle("human", value.name !== "Сакура");
          li.append(author, document.createTextNode(value.text));
          lines.append(li);
          if (lines.children.length > 40) lines.firstElementChild?.remove();
          lines.scrollTop = lines.scrollHeight;
          break;
        }
      }
      update();
    },
  );
  await voice("probe");
  if (options.auto && token) await voice("connect", "");
}
