import { invoke } from "@tauri-apps/api/core";
import "./layouts.css";
type Binding = {
  button: string;
  source: string;
  ms: number;
  repeats: number;
  evidence: string;
};
export type Layout = {
  modes: Record<string, string>;
  actions: Record<string, Binding>;
};
export const editor = `<article class="content gamesCard">
<div class="row"><h2 class="grow">Профиль управления</h2><input id="newGame" placeholder="Новая игра"><button id="create"><i data-lucide="plus"></i>Создать</button></div>
<div class="scanBar"><div><b>Изучение управления</b><small>Открой назначения кнопок в Chiaki. Проверь результат после сканирования.</small></div>
<button id="learn" title="Одна страница без нажатий"><i data-lucide="scan-eye"></i>Изучить экран</button>
<button id="scan" class="primary">Сканировать страницы</button></div>
<dialog id="scanDialog"><h2>Листать страницы управления?</h2><p>Сначала открой меню назначений в игре. Сакура сможет нажимать R1, → или ↓ для перехода к следующей странице, до 16 страниц. Ошибка распознавания может привести к нажатию в игре.</p><p>Остановка — F12. Для чтения без ввода используй «Изучить экран».</p><div class="row"><button id="cancelScan">Отмена</button><button id="confirmScan" class="primary">Начать сканирование</button></div></dialog>
<div class="layouts">
<div><div class="row"><h3 class="grow">Режимы</h3><button id="newMode" title="Создать режим"><i data-lucide="plus"></i></button></div>
<div id="modeList"></div>
<details id="modeForm"><summary>Параметры режима</summary>
<label>Код режима</label><input id="modeId" placeholder="minigame.fishing" maxlength="54">
<label>Название</label><input id="modeLabel" placeholder="Рыбалка" maxlength="48">
<button id="saveMode">Сохранить режим</button></details></div>
<div><div class="row"><h3 id="groupName" class="grow">Действия</h3><small id="groupCode"></small></div>
<div id="bindings"></div>
<div class="editAction">
<div class="row"><b class="grow" id="actionTitle">Добавить действие</b><button id="clearAction">Очистить</button></div>
<div class="row"><input id="key" placeholder="foot.jump" maxlength="64" aria-label="Действие"><input id="button" placeholder="cross или l1+cross" aria-label="Кнопка"></div>
<div class="row"><select id="press"><option value="auto">По ситуации</option><option value="tap">Нажать</option><option value="hold">Удерживать</option><option value="repeat">Серия</option></select>
<label id="timeLabel" hidden><input id="holdMs" type="number" min="40" max="1200" value="600"> мс</label>
<label id="countLabel" hidden>× <input id="repeatCount" type="number" min="2" max="6" value="2"></label>
<span class="grow"></span><button id="removeAction" hidden>Убрать</button><button id="bind" class="primary">Сохранить</button></div>
<small>Направления стиков — ls_up, rs_right. Для общих действий создай режим global. Ручные назначения имеют приоритет.</small>
</div></div></div></article>`;
export const indicator = `<div id="contextBar"><span id="ctxName">Режим управления</span><small id="ctxScore">—</small><select aria-label="Закрепить режим управления" title="Закрепить режим вручную" id="ctxLock" disabled><option value="">Авто</option></select></div>`;
const el = (id: string) => document.getElementById(id) as HTMLInputElement;
const label = (id: string, value: string) => {
  if (el(id).textContent !== value) el(id).textContent = value;
};
const names = new Map(
  Object.entries({
    foot: "Пешком",
    vehicle: "Транспорт",
    menu: "Меню",
    combat: "Бой",
    global: "Общие",
    aircraft: "Самолёт",
    swim: "Плавание",
    "minigame.fishing": "Рыбалка",
  }),
);
const modeOf = (key: string) => key.slice(0, key.lastIndexOf("."));
let layout: Layout = { actions: {}, modes: {} },
  current = "",
  title = "",
  edited = "";
const name = (id: string) =>
  (Object.prototype.hasOwnProperty.call(layout.modes, id) &&
    layout.modes[id]) ||
  names.get(id) ||
  id;
function timing() {
  const kind = el("press").value;
  el("timeLabel").hidden = kind === "auto";
  el("countLabel").hidden = kind !== "repeat";
}
function edit(key = "") {
  const a = layout.actions[key];
  edited = key;
  label("actionTitle", a ? "Изменить действие" : "Добавить действие");
  el("removeAction").hidden = !a;
  el("key").value = key;
  el("key").placeholder = (current || "foot") + ".jump";
  el("button").value = a?.button || "";
  el("press").value = !a?.ms
    ? "auto"
    : a.repeats > 1
      ? "repeat"
      : a.ms <= 200
        ? "tap"
        : "hold";
  el("holdMs").value = String(a?.ms || 600);
  el("repeatCount").value = String(a?.repeats > 1 ? a.repeats : 2);
  timing();
}
function render() {
  const list = el("modeList"),
    rows = el("bindings");
  list.replaceChildren();
  rows.replaceChildren();
  for (const id of Object.keys(layout.modes)) {
    const b = document.createElement("button");
    b.classList.toggle("active", id === current);
    const count = document.createElement("small");
    count.textContent = String(
      Object.keys(layout.actions).filter((k) => modeOf(k) === id).length,
    );
    b.append(name(id), count);
    b.title = id;
    b.onclick = () => {
      current = id;
      render();
    };
    list.append(b);
  }
  if (!list.children.length) list.textContent = "Создай режим или изучи экран";
  label("groupName", current ? name(current) : "Действия");
  label("groupCode", current);
  el("modeId").value = current;
  el("modeLabel").value = layout.modes[current] || "";
  for (const [k, a] of Object.entries(layout.actions)) {
    if (modeOf(k) !== current) continue;
    const b = document.createElement("button");
    const key = document.createElement("b"),
      button = document.createElement("code"),
      source = document.createElement("small");
    key.textContent = k.slice(current.length + 1);
    button.textContent =
      a.button +
      (a.ms ? ` · ${a.ms} мс${a.repeats > 1 ? " × " + a.repeats : ""}` : "");
    source.textContent =
      (a.source === "manual"
        ? "Вручную"
        : a.source === "preset"
          ? "Шаблон"
          : "С экрана") +
      (a.evidence === "yes"
        ? " · ИИ видит результат"
        : a.evidence === "no"
          ? " · Перепроверь"
          : "");
    b.classList.toggle("review", a.evidence === "no");
    b.append(key, button, source);
    b.onclick = () => {
      edit(k);
      el("button").focus();
    };
    rows.append(b);
  }
  if (!rows.children.length)
    rows.textContent = "Здесь появятся распознанные и добавленные действия.";
  edit();
}
export function setLayout(game: string, l: Layout) {
  layout = l;
  if (
    title !== game ||
    !Object.prototype.hasOwnProperty.call(layout.modes, current)
  )
    current = Object.keys(l.modes)[0] || "";
  title = game;
  render();
  const sel = el("ctxLock"),
    prev = sel.value;
  sel.replaceChildren(
    new Option("Авто", ""),
    ...Object.keys(l.modes)
      .filter((k) => k !== "global")
      .map((k) => new Option(name(k), k)),
  );
  sel.value = Object.prototype.hasOwnProperty.call(l.modes, prev) ? prev : "";
}
type ContextReport = {
  context: string;
  confidence: number;
  fixed: boolean;
  pages: number;
};
export function displayContext(
  r: ContextReport | undefined,
  running: boolean,
  mode: string,
) {
  const sel = el("ctxLock") as unknown as HTMLSelectElement;
  const scan = mode === "scan" || mode === "learn";
  sel.disabled = !running || scan || mode === "observe";
  const id = r?.context || "";
  label(
    "ctxName",
    id ? name(id) : running ? "Определяю режим…" : "Режим управления",
  );
  label(
    "ctxScore",
    r?.fixed
      ? "Вручную"
      : scan && r?.pages
        ? `Страниц · ${r.pages}`
        : id
          ? Math.round((r?.confidence || 0) * 100) + " %"
          : "—",
  );
  if (
    id &&
    id !== "global" &&
    !Array.from(sel.options).some((o) => o.value === id)
  )
    sel.add(new Option(name(id), id));
  const next = r?.fixed ? id : "";
  if (document.activeElement !== sel && sel.value !== next) sel.value = next;
}
export function initLayouts(
  game: () => string,
  reload: (game: string) => Promise<void>,
  begin: (m: string) => Promise<void>,
  notify: (s: unknown) => void,
) {
  const on = (id: string, fn: () => unknown) => {
    el(id).onclick = () => void Promise.resolve().then(fn).catch(notify);
  };
  const dialog = document.getElementById("scanDialog") as HTMLDialogElement;
  on("scan", () => dialog.showModal());
  on("cancelScan", () => dialog.close());
  on("confirmScan", () => {
    dialog.close();
    return begin("scan");
  });
  el("ctxLock").onchange = () =>
    void invoke("lock_context", { id: el("ctxLock").value }).catch(notify);
  el("press").onchange = () => {
    el("holdMs").value = el("press").value === "hold" ? "600" : "90";
    timing();
  };
  on("clearAction", () => edit());
  on("newMode", () => {
    el("modeId").value = el("modeLabel").value = "";
    el("modeForm").setAttribute("open", "");
    el("modeId").focus();
  });
  async function update(kind: string, key: string, extra: object = {}) {
    await invoke("edit_layout", { game: game(), kind, key, ...extra });
    current = kind === "mode" ? key : modeOf(key);
    await reload(game());
    notify(kind === "hide" ? "Назначение убрано" : "Сохранено");
  }
  on("saveMode", async () => {
    await update("mode", el("modeId").value.trim(), {
      label: el("modeLabel").value.trim(),
    });
    el("modeForm").removeAttribute("open");
  });
  on("removeAction", () => update("hide", edited));
  on("bind", async () => {
    const id = el("key").value.trim(),
      press = el("press").value;
    const key = id.includes(".") ? id : (current || "foot") + "." + id;
    const ms = press === "auto" ? 0 : Number(el("holdMs").value);
    const repeats = press === "repeat" ? Number(el("repeatCount").value) : 0;
    if (press !== "auto" && (!Number.isInteger(ms) || ms < 40 || ms > 1200))
      throw Error("Укажи длительность 40–1200 мс");
    if (
      press === "repeat" &&
      (!Number.isInteger(repeats) || repeats < 2 || repeats > 6)
    )
      throw Error("Укажи от 2 до 6 нажатий");
    await update("save", key, {
      action: {
        button: el("button").value.replace(/\s/g, "").toLowerCase(),
        ms,
        repeats,
      },
    });
  });
}
