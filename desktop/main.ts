import "@fontsource-variable/manrope";
import "./style.css";
import {
  testPanel,
  setupTest,
  resetTest,
  updateTest,
  testOptions,
  seenFrame,
} from "./manual";
import { connectionPage, initConnection, source } from "./connection";
import {
  Layout,
  editor,
  indicator,
  initLayouts,
  setLayout,
  displayContext,
} from "./layouts";
import { setupVoice, voicePages, setGoal } from "./voice";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  createIcons,
  LayoutDashboard,
  Gamepad2,
  Brain,
  Boxes,
  ChartNoAxesCombined,
  Settings2,
  Stethoscope,
  Minus,
  Square,
  X,
  Maximize,
  ScanEye,
  Play,
  Pause,
  Send,
  Sparkles,
  Activity,
  Radio,
  Cpu,
  Camera,
  Monitor,
  HardDrive,
  ChevronDown,
  CircleCheck,
  RefreshCw,
  FolderOpen,
  Zap,
  Eye,
  Target,
  MoveRight,
  Flower2,
  Plus,
  Pencil,
  Search,
  History,
  SlidersHorizontal,
  MessageCircle,
  CircleAlert,
  Mic,
  Headphones,
  Volume2,
} from "lucide";
import { controller, drawPad, Pad } from "./pad";
const symbols = {
  LayoutDashboard,
  Gamepad2,
  Brain,
  Boxes,
  ChartNoAxesCombined,
  Settings2,
  Stethoscope,
  Minus,
  Square,
  X,
  Maximize,
  ScanEye,
  Play,
  Pause,
  Send,
  Sparkles,
  Activity,
  Radio,
  Cpu,
  Camera,
  Monitor,
  HardDrive,
  ChevronDown,
  CircleCheck,
  RefreshCw,
  FolderOpen,
  Zap,
  Eye,
  Target,
  MoveRight,
  Flower2,
  Plus,
  Pencil,
  Search,
  History,
  SlidersHorizontal,
  MessageCircle,
  CircleAlert,
  Mic,
  Headphones,
  Volume2,
};
const icons = () => createIcons({ icons: symbols });
const ic = (v: string) => `<i data-lucide="${v}"></i>`;
const $ = <T extends HTMLElement = HTMLElement>(s: string) =>
  document.getElementById(s) as T;
const input = (s: string) => $<HTMLInputElement>(s);
const select = (s: string) => $<HTMLSelectElement>(s);
const label = (s: string, t: string) => {
  if ($(s).textContent !== t) $(s).textContent = t;
};
const safe = (s: string) => {
  const d = document.createElement("span");
  d.textContent = s;
  return d.innerHTML.replaceAll('"', "&quot;");
};
const pages = [
  ["Главная", "layout-dashboard"],
  ["Игры", "gamepad-2"],
  ["Память", "brain"],
  ["Модели", "boxes"],
  ["Статистика", "chart-no-axes-combined"],
  ["Настройки", "settings-2"],
  ["Диагностика", "stethoscope"],
  ["Голос", "mic"],
  ["Discord", "headphones"],
  ["Подключение", "radio"],
];
const win = getCurrentWindow();
const trigger = (id: number) =>
  `<div class="trigger"><b>${id ? "R" : "L"}2</b><span id="pressure${id}">0%</span><div><i id="meter${id}"></i></div></div>`;
const card = (title: string, body: string) =>
  `<article class="content"><h2>${title}</h2>${body}</article>`;
const pathField = (id: string, title: string) =>
  `<label>${title}</label><div class="row"><input id="${id}" placeholder="Файл .gguf на компьютере" readonly><button id="pick${id}">${ic("folder-open")}Выбрать</button></div>`;
const page = (id: number, body: string) =>
  `<section id="page${id}" class="page" hidden>${body}</section>`;
$("app").innerHTML =
  `<header><div class="brand"><img src="/sakura.svg">Sakura <span>PS5 VLM Agent</span></div><div class="drag" data-tauri-drag-region></div>
<button id="micQuick" title="Голос · отключить микрофон">${ic("mic")}<span id="micStatus">Голос</span></button><div class="connection"><span id="ps">Chiaki</span><span id="ai">Модель</span></div>
<button id="mini" title="Свернуть">${ic("minus")}</button><button id="maxi" title="Развернуть">${ic("square")}</button><button id="close" title="Закрыть">${ic("x")}</button></header>
<div class="shell"><aside><nav>${pages.map(([t, i], n) => `<button id="nav${n}">${ic(i)}${t}</button>`).join("")}</nav>
<div class="aside-foot">${ic("flower-2")}<div>Sakura <small>Версия 2.3.1</small></div></div></aside>
<main><div class="bar"><h1 id="heading">Главная</h1><div class="grow"></div><div class="selector">${ic("gamepad-2")}<select id="game" aria-label="Профиль игры"><option>Универсальный</option></select></div>
<div class="selector">${ic("radio")}<select id="mode" aria-label="Режим"><option value="demo">Демонстрация</option><option value="observe">Наблюдение</option><option value="padtest">Проверка геймпада</option><option value="play">Автономная игра</option></select></div></div>
<section id="page0" class="page home"><div class="left">
<article class="stream" id="screen"><img class="art" id="scenery" src="/summit.svg" alt=""><img id="frame" alt="Видео PS5" hidden>
<div id="waiting" hidden>Ожидание видео PS5</div>
<div class="overlay"><span id="badge">ДЕМО</span><div class="grow"></div><button title="Вход модели" id="vision">${ic("scan-eye")}</button><button title="Полный экран" id="full">${ic("maximize")}</button></div>
<div class="reticle" id="reticle" hidden></div>
<div class="metrics"><span>${ic("activity")}<b id="fps">—</b> FPS</span><span>${ic("zap")}<b id="delay">—</b> мс</span><span>${ic("cpu")} GPU <b id="gpu">—</b></span><span>${ic("hard-drive")} VRAM <b id="vram">—</b></span></div>
</article>
<article class="controller" id="padCard"><div class="head">${ic("gamepad-2")}<h2>Геймпад</h2><span class="grow"></span><span id="pressed">Нет нажатий</span><button id="padFull" title="Увеличить геймпад">${ic("maximize")}</button></div><div class="device">${trigger(0)}${controller}${trigger(1)}</div></article></div>
${testPanel}<article class="activity" id="aiActivity"><div class="head">${ic("sparkles")}<h2>Активность ИИ</h2><span class="grow"></span><button id="logs" title="История сессий">${ic("history")}</button></div>
<div class="goal"><span>${ic("target")}Текущая цель</span><strong id="objective">Свободная игра</strong></div>
${indicator}<div id="feed"></div><small id="sessionState">Готов к запуску</small></article>
<article class="command"><span id="manualHint" hidden>Без ИИ · нажатия могут управлять PS5</span><select id="policy" aria-label="Тип цели"><option value="free">Свободная игра</option><option value="task">Задание</option></select>
<input id="goal" maxlength="300" placeholder="Введи задание для ИИ…" aria-label="Задание">
<button id="replaceGoal" hidden title="Изменить цель">${ic("send")}</button><button id="go" class="primary">${ic("play")}Старт</button><button id="stop" title="Стоп · F12" disabled>${ic("square")}</button></article>
</section>
${page(1, editor)}
${page(2, card("История сессий", `<p>Наблюдения, решения и результаты для выбранной игры. Демо не сохраняется.</p><div class="row"><input id="filter" placeholder="Найти событие…"><button id="refresh">${ic("refresh-cw")}Обновить</button></div><div id="memory"></div>`))}
${page(
  3,
  card(
    "Локальная модель",
    `<p>Qwen3-VL-4B Instruct · Q4_K_M · llama.cpp. Выбери два локальных файла. Приложение не скачивает веса.</p>
${pathField("model", "Основная модель")}${pathField("projector", "Модуль зрения · mmproj")}
<label>Контекст</label><select id="context"><option>2048</option><option>4096</option><option>8192</option></select>
<div class="row actions"><button id="load" class="primary">${ic("play")}Запустить сервер</button><button id="unload">Остановить свой сервер</button><button id="saveModel">Сохранить</button></div><p id="serverState"></p>`,
  ),
)}
${page(4, card("Мониторинг за минуту", `<p>Показатели текущего сеанса. Прочерк означает, что данных пока нет.</p><div class="charts">${["Кадры в секунду", "Ответ модели, мс", "Видеокарта, %", "Видеопамять, ГБ", "ОЗУ системы, ГБ", "Решения за секунду"].map((title, i) => `<div>${title}<strong id="metric${i}">—</strong><canvas id="chart${i}" width="440" height="96"></canvas></div>`).join("")}</div>`))}
${page(
  5,
  card(
    "Подключение и управление",
    `<div id="windowSettings"><label>Часть заголовка окна Chiaki</label><input id="window"></div><label>Максимальная частота захвата</label><select id="rate"><option>15</option><option>30</option><option>60</option></select>
<label>Пауза между наблюдением и решением в демо, мс</label><input type="number" min="150" max="3000" step="50" value="700" id="demoDelay">
<p><kbd>F8</kbd> Пауза или продолжение · <kbd>F12</kbd> Полная остановка</p>
<p id="chiakiHint">Запусти трансляцию в Chiaki-ng и разреши фоновый ввод. Для ручного перехвата подключи физический XInput-геймпад до запуска агента.</p>
<div class="row"><button class="primary" id="save">Сохранить настройки</button><button id="changeLink">Подключение</button><button id="check">Диагностика</button></div>`,
  ),
)}
${page(
  6,
  card(
    "Компоненты Windows",
    `<p>Проверка установленных программ и доступности видеокарты. Исправление загружает только недостающие компоненты. Для драйвера может понадобиться подтверждение Windows.</p>
<div class="row"><button id="probe">${ic("refresh-cw")}Проверить</button><button class="primary" id="repair">${ic("stethoscope")}Исправить</button></div>
<progress id="progress" hidden></progress><div id="checks"></div><p id="checkStatus"></p>`,
  ),
)}
${voicePages}${page(9, connectionPage)}</main></div><div id="toast" hidden></div>`;
icons();
let toastTimer = 0;
function notify(t: unknown) {
  label("toast", String(t));
  $("toast").hidden = false;
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => ($("toast").hidden = true), 4600);
}
function click(id: string, fn: () => unknown) {
  $(id).onclick = () => void Promise.resolve().then(fn).catch(notify);
}
type Note = { kind: string; text: string; id: number; at: string };
type Status = {
  task?: string;
  running: boolean;
  paused: boolean;
  mode: string;
  video: boolean;
  game: string;
  pad: Pad;
  report?: {
    context: string;
    confidence: number;
    fixed: boolean;
    pages: number;
    fps: number;
    latency: number;
    goal: string;
    decisions: number;
    target?: number[];
    status: string;
  };
};
type Profile = {
  games: string[];
  layout: Layout;
};
let pending = false;
let current = 0,
  running = false,
  paused = false,
  vision = false,
  hasSession = false,
  lastSeen = "",
  frameUrl = "",
  busy = false,
  timer = 0,
  report: Status["report"],
  ready = false,
  latestGame = localStorage.game || "Универсальный";
const game = () => select("game").value;
const mode = () => select("mode").value;
const testing = () => mode() === "padtest";
function show(n: number) {
  if (n !== 0 && current === 0 && testing() && running)
    void invoke("control", { pause: false });
  current = n;
  if (n === 0 && testing()) testOptions();
  pages.forEach(([t], i) => {
    $("page" + i).hidden = i !== n;
    $("nav" + i).classList.toggle("active", n === i);
    if (i === n) label("heading", t);
  });
  if (n === 2) void memory().catch(notify);
  if (n === 1) void profile(game()).catch(notify);
}
pages.forEach((_, i) => click("nav" + i, () => show(i)));
click("mini", () => win.minimize());
click("maxi", () => win.toggleMaximize());
click("close", () => win.close());
click("full", () =>
  document.fullscreenElement
    ? document.exitFullscreen()
    : $("screen").requestFullscreen(),
);
click("padFull", () =>
  document.fullscreenElement
    ? document.exitFullscreen()
    : $("padCard").requestFullscreen(),
);
click("vision", () => {
  vision = !vision;
  $("vision").classList.toggle("selected", vision);
  if (mode() === "demo") notify("В демо модель отключена");
});
click("logs", () => show(2));
click("check", () => show(6));
function feed(data: Note[], into: string) {
  const el = $(into);
  el.innerHTML = data.length
    ? data
        .map(
          (n) =>
            `<div class="note"><div class="bullet">${ic(({ Наблюдение: "eye", Решение: "brain", Действие: "move-right", Результат: "circle-check", Ошибка: "circle-alert" } as Record<string, string>)[n.kind] || "message-circle")}</div><div><div class="meta"><b>${safe(n.kind)}</b><time>${safe(n.at.slice(into === "feed" ? 11 : 0))}</time></div><p>${safe(n.text)}</p></div></div>`,
        )
        .join("")
    : `<div class="empty">${ic("sparkles")}<b>${into === "feed" ? "Сессия готова" : "Здесь пока пусто"}</b><p>${into === "feed" ? "Нажми «Старт», чтобы увидеть наблюдения и действия агента." : "События выбранной игры появятся после запуска."}</p></div>`;
  icons();
}
async function memory() {
  const history = await invoke<Note[]>("history", {
    game: game(),
    live: false,
  });
  feed(
    history.filter((n) =>
      (n.kind + " " + n.text)
        .toLowerCase()
        .includes(input("filter").value.toLowerCase()),
    ),
    "memory",
  );
}
input("filter").oninput = () => void memory().catch(notify);
click("refresh", memory);
async function profile(title: string, bindings?: Record<string, string>) {
  const data = await invoke<Profile>("profile", { game: title, bindings });
  const entries = [...new Set(["Универсальный", ...data.games])];
  select("game").replaceChildren(...entries.map((s) => new Option(s, s)));
  select("game").value = entries.includes(title) ? title : entries[0];
  localStorage.game = game();
  setLayout(game(), data.layout);
  icons();
}
select("game").onchange = () => {
  void profile(game()).catch(notify);
  if (current === 2) void memory().catch(notify);
  clearSession();
};
click("create", async () => {
  const g = input("newGame").value.trim();
  if (!g || running) throw Error("Останови сессию и введи название игры");
  await profile(g, {});
  input("newGame").value = "";
  clearSession();
});
initLayouts(game, profile, begin, notify);
function clearSession() {
  hasSession = false;
  const test = testing();
  $("page0").classList.toggle("testing", test);
  $("aiActivity").hidden = test;
  $("testPanel").hidden = $("manualHint").hidden = !test;
  $("waiting").textContent = test
    ? "Ожидание трансляции PS5"
    : "Ожидание видео PS5";
  if (test) {
    vision = false;
    $("vision").classList.remove("selected");
    resetTest();
    testOptions();
  }
  $("frame").removeAttribute("src");
  if (frameUrl) URL.revokeObjectURL(frameUrl);
  frameUrl = "";
  label("fps", "—");
  label("delay", "—");
  $("reticle").hidden = true;
  lastSeen = "";
  feed([], "feed");
  label("objective", "Свободная игра");
  label("sessionState", "Готов к запуску");
  display(false);
}
function display(video: boolean) {
  const demo = mode() === "demo";
  $("scenery").hidden = !demo;
  $("frame").hidden = demo || !video;
  $("waiting").hidden = demo || video;
  label(
    "badge",
    demo
      ? "ДЕМО · БЕЗ ВВОДА"
      : video
        ? vision
          ? "ВХОД МОДЕЛИ"
          : source().toUpperCase() + (testing() ? " · РУЧНОЙ ТЕСТ" : " · LIVE")
        : "НЕТ СИГНАЛА",
  );
  $("ps").classList.toggle("connected", video);
  label("ps", source() + (video ? " онлайн" : ""));
}
select("mode").onchange = clearSession;
input("goal").oninput = () =>
  (select("policy").value = input("goal").value.trim() ? "task" : "free");
select("policy").onchange = () => {
  if (select("policy").value === "free") input("goal").value = "";
  else input("goal").focus();
};
async function begin(m: string) {
  if (pending || running) return;
  const goal =
    m !== "padtest" && select("policy").value === "task"
      ? input("goal").value.trim()
      : "";
  if (!goal && select("policy").value === "task" && m === "play")
    throw Error("Введи задание");
  if (m === "learn" || m === "scan") select("mode").value = "observe";
  clearSession();
  pending = true;
  select("mode").disabled = select("padSource").disabled = true;
  try {
    await invoke("start", {
      req: {
        mode: m === "padtest" ? select("padSource").value : m,
        goal,
        game: game(),
        delay: Number(input("demoDelay").value) || 700,
      },
    });
    hasSession = true;
    show(0);
    controlState(await invoke<Status>("status"));
  } finally {
    pending = false;
    select("mode").disabled = running;
    select("padSource").disabled = running;
  }
}
click("go", async () => {
  if (running) await invoke("control", { pause: true });
  else await begin(mode());
});
click("replaceGoal", async () => {
  const goal = input("goal").value.trim();
  if (!goal && select("policy").value === "task") throw Error("Введи задание");
  notify(await setGoal(goal));
});
input("goal").onkeydown = (e) => {
  if (e.key === "Enter" && running && !$("replaceGoal").hidden)
    $("replaceGoal").click();
};
let appliedTask: string | undefined;
click("stop", () => invoke("control", { pause: false }));
click("learn", () => begin("learn"));
const controlState = (s: Status) => {
  if (!testing() && s.running && s.task !== appliedTask) {
    appliedTask = s.task;
    input("goal").value = s.task || "";
    select("policy").value = s.task ? "task" : "free";
  }
  if (!s.running) appliedTask = undefined;
  if (s.running !== running || !!s.paused !== paused) {
    if (running && !s.running && ["learn", "scan"].includes(s.mode))
      void profile(game()).catch(notify);
    running = s.running;
    paused = !!s.paused;
    for (const id of [
      "mode",
      "game",
      "learn",
      "scan",
      "create",
      "bind",
      "removeAction",
      "saveMode",
    ])
      input(id).disabled = running;
    const live = running && ["demo", "play"].includes(s.mode);
    input("policy").disabled = input("goal").disabled = running && !live;
    $("replaceGoal").hidden = !live;
    input("stop").disabled = !running;
    $("go").innerHTML =
      running && !paused
        ? ic("pause") + "Пауза"
        : ic("play") + (paused && running ? "Продолжить" : "Старт");
    icons();
  }
  if (testing()) {
    if (!pending) updateTest(s, current === 0 && hasSession);
    if (
      !s.running &&
      hasSession &&
      (!s.report?.status || s.report.status === "Изображение PS5 получено")
    )
      label("testState", "Тест остановлен");
  } else drawPad(s.pad);
  report = s.report;
  displayContext(hasSession ? report : undefined, running, s.mode);
  if (!hasSession) return;
  display(!!s.video && s.running);
  label("fps", s.video ? String(report?.fps || 0) : "—");
  label("delay", report?.latency ? String(report.latency) : "—");
  label("objective", report?.goal || input("goal").value || "Свободная игра");
  label(
    "sessionState",
    !running
      ? "Остановлено · " + (report?.status || "Нет ввода")
      : paused
        ? "Пауза · F8 для продолжения"
        : s.mode === "demo"
          ? "Демонстрация · ввод отключён"
          : s.mode === "scan"
            ? "Сканирую страницы · F12 для остановки"
            : s.mode === "learn"
              ? "Читаю экран без нажатий"
              : s.video
                ? "Идёт сессия · F12 для остановки"
                : "Ожидание видео PS5",
  );
  const xy = report?.target;
  $("reticle").hidden = !xy || !s.video;
  if (xy) {
    $("reticle").style.left = xy[0] * 100 + "%";
    $("reticle").style.top = xy[1] * 100 + "%";
  }
};
async function poll() {
  try {
    controlState(await invoke<Status>("status"));
  } catch (e) {
    notify(e);
  }
  setTimeout(poll, running && current === 0 ? 17 : 200);
}
async function video() {
  try {
    if (running && mode() !== "demo" && current === 0 && !paused) {
      const data = await invoke<ArrayBuffer>("picture", { vision });
      if (data.byteLength && hasSession && running && !paused) {
        const old = frameUrl;
        frameUrl = URL.createObjectURL(
          new Blob([data], { type: "image/jpeg" }),
        );
        const img = $<HTMLImageElement>("frame");
        img.src = frameUrl;
        await img
          .decode()
          .then(() => {
            if (testing() && img.src === frameUrl) seenFrame();
          })
          .catch(() => {});
        if (old) URL.revokeObjectURL(old);
      }
    }
  } finally {
    setTimeout(video, running ? 32 : 300);
  }
}
setInterval(async () => {
  if (!hasSession || testing()) return;
  const notes = await invoke<Note[]>("history", { game: game(), live: true });
  const key = String(notes[0]?.id ?? 0);
  if (lastSeen !== key) {
    lastSeen = key;
    feed(notes, "feed");
    $("feed").scrollTop = 0;
  }
}, 350);
type Settings = {
  window: string;
  fps: number;
  context: number;
  model: string;
  projector: string;
};
async function save() {
  const value = {
    window: input("window").value.trim(),
    fps: +select("rate").value,
    context: +select("context").value,
    model: input("model").value,
    projector: input("projector").value,
  };
  localStorage.delay = input("demoDelay").value;
  await invoke("settings", { value });
  notify("Настройки сохранены");
}
click("save", save);
click("saveModel", save);
for (const id of ["model", "projector"])
  click("pick" + id, async () => {
    const p = await invoke<string | null>("choose");
    if (p) input(id).value = p;
  });
async function server(action = "check") {
  ready = await invoke<boolean>("server", { action });
  label("ai", ready ? "Модель онлайн" : "Модель");
  $("ai").classList.toggle("connected", ready);
  label(
    "serverState",
    ready
      ? "Доступен сервер 127.0.0.1:8080"
      : action === "start"
        ? "Запуск модели…"
        : "Сервер недоступен. После запуска проверь llama.log в каталоге приложения.",
  );
}
click("load", async () => {
  await save();
  await server("start");
});
click("unload", () => server("stop"));
const arrays: number[][] = Array.from({ length: 6 }, () => []);
let previous = 0;
const gb = (n: number | null) =>
  n == null ? null : +(n / 1073741824).toFixed(1);
async function metrics() {
  const m = await invoke<{
    gpu: number | null;
    vram: number | null;
    ram: number;
  }>("metrics");
  const count = report?.decisions || 0;
  const next = [
    report?.fps || null,
    report?.latency || null,
    m.gpu,
    gb(m.vram),
    gb(m.ram),
    running ? Math.max(0, count - previous) : null,
  ];
  previous = count;
  label("gpu", m.gpu == null ? "—" : m.gpu + "%");
  label("vram", m.vram == null ? "—" : gb(m.vram) + " ГБ");
  next.forEach((value, i) => {
    const a = arrays[i];
    a.push(value || 0);
    if (a.length > 60) a.shift();
    label("metric" + i, String(value ?? "—"));
    const ctx = $<HTMLCanvasElement>("chart" + i).getContext("2d")!;
    ctx.clearRect(0, 0, 440, 96);
    ctx.beginPath();
    ctx.strokeStyle = "#ec4899";
    ctx.lineWidth = 3;
    a.forEach((v, j) => ctx.lineTo(j * 7.4, 93 - (v * 88) / Math.max(...a, 1)));
    ctx.stroke();
  });
}
async function diagnose(repair: boolean) {
  if (busy) return;
  busy = true;
  $("checks").replaceChildren();
  $("progress").hidden = false;
  label("checkStatus", "Идёт проверка…");
  try {
    const [code, lines] = await invoke<[number, string[]]>("diagnose", {
      repair,
    });
    lines.forEach(component);
    label(
      "checkStatus",
      code ? "Есть замечания. Проверь результаты выше." : "Проверка завершена",
    );
  } catch (e) {
    label("checkStatus", String(e));
  } finally {
    busy = false;
    $("progress").hidden = true;
  }
}
click("changeLink", () => show(9));
click("probe", () => diagnose(false));
click("repair", () => diagnose(true));
function component(line: string) {
  const [name, state, ...parts] = line.split("|");
  if (!state) return;
  const id = "dep" + name;
  let el = $(id);
  if (!el) {
    el = document.createElement("div");
    el.id = id;
    $("checks").append(el);
  }
  el.className = "component " + state;
  el.innerHTML = `<b>${safe(name)}</b><span>${safe(parts.join(" "))}</span>`;
}
async function init() {
  setupTest();
  show(0);
  clearSession();
  await listen<string>("component", (e) => component(e.payload));
  const conf = await invoke<Settings>("settings");
  input("window").value = conf.window;
  select("rate").value = String(conf.fps);
  select("context").value = String(conf.context);
  input("demoDelay").value = localStorage.delay || "700";
  input("model").value = conf.model;
  input("projector").value = conf.projector;
  await initConnection(
    () => show(0),
    async (test) => {
      if (running || pending) throw Error("Останови сессию");
      select("mode").value = test ? "padtest" : "observe";
      if (test) {
        select("padSource").value = "padtest";
        clearSession();
        show(0);
      } else await begin("observe");
    },
  );
  await profile(latestGame);
  void setupVoice(notify, () => show(7)).catch(notify);
  void poll();
  void video();
  void metrics();
  void server();
  setInterval(metrics, 1000);
  timer = window.setInterval(() => void server(), 5000);
  if (await invoke("setup_mode")) {
    show(9);
  }
}
void init().catch(notify);
