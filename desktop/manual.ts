import { invoke } from "@tauri-apps/api/core";
import { Pad, drawPad } from "./pad";
import { source } from "./connection";
import "./manual.css";

export const testPanel = `<article class="activity" id="testPanel" hidden>
 <div class="head"><i data-lucide="gamepad-2"></i><h2>Проверка ввода</h2></div>
 <div class="goal"><span>Источник нажатий</span>
 <select id="padSource" aria-label="Источник нажатий"><option value="padtest">Геймпад на ПК</option><option value="padclick">Мышь на схеме</option></select>
 <select id="padDevice" aria-label="Устройство"></select></div>
 <div class="testRoute"><b id="padRoute"></b><small id="padHelp"></small></div>
 <div id="testState" role="status"></div>
 <div class="testRoute"><b>Последнее нажатие</b><span id="lastPad">—</span>
 <small id="padAck"></small></div>
 <div class="testReadings"><div>Левый стик<strong id="axisL">0 · 0</strong></div><div>Правый стик<strong id="axisR">0 · 0</strong></div></div>
 <small class="testHint">Сравни нажатие с реакцией игры на видео. Подсветка показывает ввод на ПК. F12 останавливает тест.</small>
 </article>`;
const el = (s: string) => document.getElementById(s)!;
const select = (s: string) => el(s) as HTMLSelectElement;
const text = (s: string, v: string) => {
  if (el(s).textContent !== v) el(s).textContent = v;
};
const neutral = (): Pad => ({
  buttons: 0,
  lx: 128,
  ly: 128,
  rx: 128,
  ry: 128,
  l2: 0,
  r2: 0,
});
const idle = (p: Pad) =>
  !p.buttons &&
  !p.l2 &&
  !p.r2 &&
  [p.lx, p.ly, p.rx, p.ry].every((v) => v === 128);
const mouse = () => select("padSource").value === "padclick";
const remote = () => source() === "PS5Upload";
const clamp = (n: number) => Math.min(1, Math.max(-1, n));
const axis = (n: number) => Math.round(128 + clamp(n) * (n > 0 ? 127 : 128));

// Standard Gamepad mapping. Skip PS/Home and Create. Touchpad click is button 17 on DualSense.
function read(gamepad: Gamepad): Pad {
  const p = neutral();
  const bits = [
    16384, 8192, 32768, 4096, 1024, 2048, 0, 0, 0, 8, 2, 4, 16, 64, 128, 32, 0,
    1048576,
  ];
  bits.forEach((mask, i) => {
    if (gamepad.buttons[i]?.pressed) p.buttons |= mask;
  });
  const trigger = (i: number) => {
    const t = gamepad.buttons[i]?.value || 0;
    return t < 0.025 ? 0 : Math.round(t * 255);
  };
  p.l2 = trigger(6);
  p.r2 = trigger(7);
  if (p.l2) p.buttons |= 256;
  if (p.r2) p.buttons |= 512;
  const stick = (i: number) => {
    const x = gamepad.axes[i] || 0,
      y = gamepad.axes[i + 1] || 0;
    return Math.hypot(x, y) < 0.105 ? [128, 128] : [axis(x), axis(y)];
  };
  [p.lx, p.ly] = stick(0);
  [p.rx, p.ry] = stick(2);
  return p;
}
let token = "",
  active = false,
  armed = false,
  sending = false,
  held = false,
  pad = neutral(),
  lastFrame = 0,
  deviceKey = "",
  lastDevices = "";
let pointer: number | null = null;
let downAt = 0;
let releaseTimer = 0;
let drag: { x: number; y: number; r: number; bit: number } | null = null;
export function seenFrame() {
  lastFrame = performance.now();
}
export function resetTest() {
  token = "";
  armed = false;
  held = false;
  deviceKey = "";
  lastFrame = -Infinity;
  releaseMouse();
  display(neutral());
  text("lastPad", "—");
  text("padAck", "");
  text("testState", "Запусти трансляцию и нажми «Старт».");
}
function display(p: Pad) {
  drawPad(p);
  const pct = (v: number) =>
    Math.round(((v - 128) * 100) / (v >= 128 ? 127 : 128));
  text("axisL", pct(p.lx) + " · " + pct(p.ly));
  text("axisR", pct(p.rx) + " · " + pct(p.ry));
  if (!idle(p)) text("lastPad", el("pressed").textContent || "—");
}
export function testOptions() {
  const device = select("padDevice");
  device.hidden = mouse();
  text(
    "padRoute",
    remote()
      ? "PS5Upload → PS5"
      : mouse()
        ? "ViGEmBus → Chiaki-ng → PS5"
        : "Геймпад → Chiaki-ng → PS5",
  );
  text(
    "padHelp",
    mouse()
      ? "Удерживай кнопки на схеме. Перетаскивай стики. Shift + щелчок — L3 или R3."
      : remote()
        ? "Подключи геймпад к ПК по USB или Bluetooth. Sakura передаёт ввод в PS5Upload."
        : "Включи фоновый ввод в Chiaki-ng. Он передаёт нажатия напрямую, Sakura показывает их.",
  );
}
function devices() {
  const list = Array.from(navigator.getGamepads?.() || []).filter(
    (g): g is Gamepad => !!g && g.connected,
  );
  const key = JSON.stringify(list.map((g) => [g.index, g.id, g.mapping]));
  const sel = select("padDevice");
  if (lastDevices !== key) {
    const old = sel.value;
    lastDevices = key;
    sel.replaceChildren(
      ...list.map(
        (g) => new Option(g.index + 1 + " · " + g.id, String(g.index)),
      ),
    );
    if (!list.length) sel.add(new Option("Геймпад не найден", ""));
    if (list.some((g) => String(g.index) === old)) sel.value = old;
  }
  return list.find((g) => String(g.index) === sel.value);
}
function releaseMouse() {
  clearTimeout(releaseTimer);
  pointer = null;
  drag = null;
  pad = neutral();
}
export function setupTest() {
  select("padSource").onchange = () => {
    resetTest();
    testOptions();
  };
  const device = el("padCard").querySelector<HTMLElement>(".device")!;
  device.onpointerdown = (e) => {
    if (
      !active ||
      !token ||
      !mouse() ||
      !armed ||
      pointer !== null ||
      e.button !== 0
    )
      return;
    const hit = (e.target as Element).closest<SVGGraphicsElement>("[data-bit]");
    if (!hit) return;
    e.preventDefault();
    clearTimeout(releaseTimer);
    pad = neutral();
    downAt = performance.now();
    pointer = e.pointerId;
    device.setPointerCapture(pointer);
    const bit = Number(hit.dataset.bit);
    if ((bit === 2 || bit === 4) && !e.shiftKey) {
      const b = hit.getBoundingClientRect();
      drag = {
        x: e.clientX,
        y: e.clientY,
        r: Math.max(b.width * 0.75, 15),
        bit,
      };
      return;
    }
    pad = {
      ...neutral(),
      buttons: bit,
      l2: bit === 256 ? 255 : 0,
      r2: bit === 512 ? 255 : 0,
    };
    transmit(pad);
  };
  device.onpointermove = (e) => {
    if (!drag || pointer !== e.pointerId) return;
    const x = (e.clientX - drag.x) / drag.r,
      y = (e.clientY - drag.y) / drag.r;
    if (Math.hypot(x, y) < 0.12) {
      pad = neutral();
      return;
    }
    pad =
      drag.bit === 2
        ? { ...neutral(), lx: axis(x), ly: axis(y) }
        : { ...neutral(), rx: axis(x), ry: axis(y) };
  };
  device.onpointerup =
    device.onpointercancel =
    device.onlostpointercapture =
      (e) => {
        if (e.pointerId === pointer) {
          pointer = null;
          const release = () => {
            releaseMouse();
            transmit(pad);
          };
          const remaining = 40 - (performance.now() - downAt);
          if (!drag && e.type === "pointerup" && remaining > 0) {
            releaseTimer = window.setTimeout(release, remaining);
          } else release();
        }
      };
  window.addEventListener("blur", releaseMouse);
}
function transmit(p: Pad) {
  if (!token || sending || (!held && idle(p))) return;
  sending = true;
  held = !idle(p);
  const sentToken = token;
  void invoke<boolean>("manual_input", { token, pad: p })
    .then((ok) => {
      if (!ok && token === sentToken) armed = false;
    })
    .catch(() => {
      if (token === sentToken) armed = false;
    })
    .finally(() => {
      sending = false;
    });
}
type Snapshot = {
  inputToken?: string;
  acks?: number;
  running: boolean;
  paused: boolean;
  mode: string;
  report?: { status: string };
};
export function updateTest(s: Snapshot, visible: boolean) {
  const g = mouse() ? undefined : devices();
  const live = (active = s.running && s.mode === select("padSource").value);
  if (
    visible &&
    !live &&
    s.mode?.startsWith("pad") &&
    s.report?.status &&
    s.report.status !== "Изображение PS5 получено"
  )
    text("testState", s.report.status);
  select("padSource").disabled = live;
  select("padDevice").disabled = live && !!deviceKey;
  const canSend =
    live &&
    visible &&
    !s.paused &&
    document.hasFocus() &&
    !document.hidden &&
    performance.now() - lastFrame < 350;
  const current = canSend ? s.inputToken || "" : "";
  if (current !== token) {
    if (token) transmit(neutral());
    token = current;
    armed = false;
    held = false;
    releaseMouse();
  }
  el("padCard").classList.toggle("clickPad", !!token && mouse());
  const p = mouse() ? pad : g?.mapping === "standard" ? read(g) : neutral();
  display(live && !s.paused ? p : neutral());
  if (live)
    text(
      "padAck",
      remote()
        ? "Пакетов принято PS5Upload · " + (s.acks ?? 0)
        : mouse()
          ? "Вывод через виртуальный геймпад"
          : "Ввод передаёт клиент Chiaki-ng",
    );
  if (!live) {
    deviceKey = "";
    return;
  }
  if (!mouse() && deviceKey && deviceKey !== g?.index + "-" + g?.id) {
    deviceKey = "";
    transmit(neutral());
    void invoke("control", { pause: false });
    text("testState", "Геймпад отключён. Тест остановлен.");
    return;
  }
  if (s.paused) {
    text("testState", "Пауза · F8 для продолжения");
    return;
  }
  if (!token) {
    text(
      "testState",
      !visible
        ? "Вернись на главную"
        : !document.hasFocus()
          ? "Нажми на окно Sakura"
          : "Ожидание видео PS5",
    );
    return;
  }
  if (!mouse()) {
    if (!g) {
      text("testState", "Нажми кнопку на геймпаде, подключённом к ПК.");
      return;
    }
    if (g.mapping !== "standard") {
      text("testState", "Нет стандартной раскладки. Выбери другой геймпад.");
      return;
    }
    deviceKey = g.index + "-" + g.id;
  }
  if (!armed && !idle(p)) {
    text("testState", "Отпусти кнопки и верни стики в центр.");
    return;
  }
  armed = true;
  text(
    "testState",
    idle(p)
      ? "Готово · нажми кнопку"
      : "Ввод на ПК · " + el("pressed").textContent,
  );
  if (mouse() || remote()) transmit(p);
}
