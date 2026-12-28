import { invoke } from "@tauri-apps/api/core";
import "./connection.css";

type Provider = "chiaki" | "ps5upload";
type Link = { provider: Provider; host: string };
type Check = {
  installed: boolean;
  version: string;
  support: boolean;
  latest: string | null;
  upgrade: boolean;
};
const el = (id: string) => document.getElementById(id)!;
const button = (id: string) => el(id) as HTMLButtonElement;
const titles = { chiaki: "Chiaki-ng", ps5upload: "PS5Upload" };
let provider: Provider = "chiaki";
let saved: Link = { provider: "chiaki", host: "" };
export const source = () => titles[saved.provider];
export const connectionPage = `<article class="content" id="linkPanel">
<h2>Какая у тебя PS5?</h2>
<div class="providers">
<button id="chiaki" aria-pressed="true"><i data-lucide="monitor"></i><span><b>Обычная PS5</b><small>Chiaki-ng · захват окна</small></span><i data-lucide="circle-check"></i></button>
<button id="ps5upload" aria-pressed="false"><i data-lucide="radio"></i><span><b>Модифицированная PS5</b><small>PS5Upload · прямой поток</small></span><i data-lucide="circle-check"></i></button>
</div>
<div class="linkTitle"><h2 id="clientName"></h2><span id="linkRepo"></span></div>
<div class="linkGrid">
<div><small>На компьютере</small><strong id="clientVersion"></strong></div>
<div><small>Стабильная версия</small><strong id="clientLatest"></strong></div>
<div><small id="supportName"></small><strong id="supportState"></strong></div>
</div>
<div class="row">
<button id="checkClient"><i data-lucide="refresh-cw"></i>Проверить обновления</button>
<button id="installClient" hidden></button><button id="installSupport" hidden></button>
<button id="openClient" hidden><i data-lucide="play"></i>Открыть клиент</button></div>
<hr>
<h2>Настройка трансляции</h2>
<p id="instructions"></p>
<div class="row" id="remoteAddress" hidden><input id="linkHost" aria-label="IP консоли" placeholder="IP консоли, например 192.168.1.40"><button id="findPS"><i data-lucide="search"></i>Найти сессию</button></div>
<div class="row"><button id="saveLink" class="primary">Сохранить</button>
<button id="testLink"><i data-lucide="eye"></i>Сохранить и проверить видео</button>
<button title="Сохранить выбор и открыть ручной тест" id="testPadLink"><i data-lucide="gamepad-2"></i>Проверить геймпад</button><button id="skipLink">Перейти на главную</button></div>
<div id="linkNote" role="status"></div>
</article>`;
export async function initConnection(
  home: () => void,
  observe: (test: boolean) => Promise<void>,
) {
  const host = el("linkHost") as HTMLInputElement;
  const note = (msg: string) => (el("linkNote").textContent = msg);
  const run = async (fn: () => Promise<void>, status: string) => {
    const controls = el("linkPanel").querySelectorAll<
      HTMLInputElement | HTMLButtonElement
    >("input,button");
    controls.forEach((b) => (b.disabled = true));
    note(status);
    try {
      await fn();
    } catch (e) {
      note(String(e));
    } finally {
      controls.forEach((b) => (b.disabled = false));
    }
  };
  function apply() {
    el("ps").textContent = source();
    el("windowSettings").hidden = saved.provider !== "chiaki";
    el("chiakiHint").hidden = saved.provider !== "chiaki";
  }
  function action(action: string) {
    return run(
      async () => {
        const data = await invoke<Check>("client_action", { provider, action });
        el("clientVersion").textContent = data.installed
          ? data.version || "Установлен"
          : "Не найден";
        el("supportState").textContent = data.support
          ? "Работает"
          : "Не найден";
        el("installSupport").hidden = data.support;
        el("openClient").hidden = !data.installed;
        if (data.latest) {
          el("clientLatest").textContent = data.latest;
          el("installClient").hidden = !data.upgrade;
          el("installClient").textContent =
            (data.installed ? "Обновить " : "Установить ") + sourceName();
        }
        note(
          action === "support" && !data.support
            ? "Перезапусти Sakura и повтори проверку."
            : data.upgrade
              ? "Доступен установщик Windows x64. Перед запуском Sakura проверит SHA-256. Закрой клиент перед обновлением."
              : action === "install"
                ? "Установка подтверждена."
                : action === "check"
                  ? "Проверка GitHub завершена."
                  : "Проверка видео включает наблюдение без нажатий и без модели.",
        );
      },
      action === "install" || action === "support"
        ? "Установка… Подтверди запрос Windows, если он появится."
        : action === "check"
          ? "Проверяю релиз на GitHub…"
          : "Проверяю компоненты на компьютере…",
    );
  }
  function sourceName() {
    return titles[provider];
  }
  function choose(p: Provider) {
    provider = p;
    const remote = p === "ps5upload";
    for (const id of ["chiaki", "ps5upload"])
      el(id).setAttribute("aria-pressed", String(id === p));
    el("clientName").textContent = sourceName();
    el("linkRepo").textContent = remote
      ? "github.com/phantomptr/ps5upload"
      : "github.com/chiaki-ng/chiaki-ng";
    el("remoteAddress").hidden = !remote;
    el("instructions").textContent = remote
      ? "Запусти Remote Play в PS5Upload. Найди активную сессию на этом ПК или введи IP своей PS5. Sakura подключится через локальный API на порту 19113."
      : "Сопряги PS5 в Chiaki-ng, запусти трансляцию и оставь окно видимым. Для игры разреши фоновый ввод. Заголовок окна можно изменить в настройках.";
    el("supportName").textContent = remote
      ? "Декодер FFmpeg"
      : "Драйвер ViGEmBus";
    el("installSupport").textContent = remote
      ? "Установить FFmpeg"
      : "Установить ViGEmBus";
    for (const id of ["installClient", "installSupport", "openClient"])
      el(id).hidden = true;
    el("clientLatest").textContent = "Нет проверки";
    el("clientVersion").textContent = el("supportState").textContent =
      "Проверяю…";
    void action("local");
  }
  const save = async () => {
    saved = await invoke<Link>("connection", {
      value: {
        provider,
        host: provider === "chiaki" ? saved.host : host.value.trim(),
      },
    });
    apply();
    note("Сохранено · " + source());
  };
  el("findPS").onclick = () =>
    void run(async () => {
      host.value = await invoke<string>("discover_session");
      note("Сессия найдена. Проверь IP и сохрани выбор.");
    }, "Проверяю активную сессию…");
  el("saveLink").onclick = () => void run(save, "Сохраняю…");
  el("testLink").onclick = () =>
    void run(async () => {
      await save();
      await observe(false);
    }, "Проверяю…");
  el("testPadLink").onclick = () =>
    void run(async () => {
      await save();
      await observe(true);
    }, "Сохраняю…");
  el("skipLink").onclick = home;
  el("chiaki").onclick = () => choose("chiaki");
  el("ps5upload").onclick = () => choose("ps5upload");
  for (const [id, what] of Object.entries({
    checkClient: "check",
    openClient: "open",
    installClient: "install",
    installSupport: "support",
  })) {
    el(id).onclick = () => void action(what);
  }
  saved = await invoke<Link>("connection");
  host.value = saved.host;
  apply();
  choose(saved.provider);
}
