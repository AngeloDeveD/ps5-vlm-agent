const bits: Record<string, number> = {
  L3: 2,
  R3: 4,
  OPTIONS: 8,
  "↑": 16,
  "→": 32,
  "↓": 64,
  "←": 128,
  L2: 256,
  R2: 512,
  L1: 1024,
  R1: 2048,
  "△": 4096,
  "○": 8192,
  "×": 16384,
  "□": 32768,
  TOUCH: 1048576,
};
export type Pad = {
  buttons: number;
  lx: number;
  ly: number;
  rx: number;
  ry: number;
  l2: number;
  r2: number;
};
// Front elevation. Coordinates are shared by outlines and live hit indicators.
const shoulder = (
  right: boolean,
) => `<g transform="${right ? "translate(1280 0) scale(-1 1)" : ""}">
<path class="surface" data-bit="${right ? 512 : 256}" d="M174 88L176 65Q176 52 196 44C232 27 285 14 319 21Q336 24 337 32L339 61Z"/>
</g>`;
const face = (key: string, x: number, y: number, shape: string) =>
  `<g transform="translate(${x} ${y})" class="face" data-bit="${bits[key]}"><circle r="41"/><path d="${shape}" /></g>`;
const dpad = ["↑", "→", "↓", "←"]
  .map(
    (
      key,
      i,
    ) => `<g class="face" data-bit="${bits[key]}" transform="translate(254 257) rotate(${i * 90})">
<path d="M-34-85Q-34-104-15-104H15Q34-104 34-85V-52Q34-44 27-37L9-20Q0-11-9-20L-27-37Q-34-44-34-52Z"/>
<path class="unit" d="M-7-73L0-80 7-73Z"/></g>`,
  )
  .join("");
const stick = (
  x: number,
  i: number,
) => `<g transform="translate(${x} 426)"><circle r="94" class="base"/><circle r="81" class="base"/>
<g id="stick${i}" class="knob"><circle r="72" data-bit="${2 << i}" class="surface"/><circle r="47" fill="none"/></g></g>`;
export const controller = `<svg class="pad outline" viewBox="0 0 1280 865" role="img" aria-label="DualSense, вид спереди. Нажатые кнопки выделены розовым">
<title>Состояние геймпада DualSense</title>
<path class="base" d="M640 34C487 34 409 39 335 52C281 60 193 73 155 87C111 166 43 367 28 499C10 653 29 765 80 812Q98 831 120 831L185 842C205 846 257 674 286 616Q323 536 410 553Q430 557 470 557H810Q850 557 870 553Q957 536 994 616C1023 674 1075 846 1095 842L1160 831Q1182 831 1200 812C1251 765 1270 653 1252 499C1237 367 1169 166 1125 87C1087 73 999 60 945 52C871 39 793 34 640 34Z"/>
${shoulder(false)}${shoulder(true)}
<path class="grip" d="M338 52Q375 57 385 103L413 239Q424 279 382 332C257 480 194 659 148 798Q136 834 113 831C75 826 50 789 35 723C-7 541 64 285 146 102Q151 87 163 84Q239 64 338 52Z"/>
<path class="grip" d="M942 52Q905 57 895 103L867 239Q856 279 898 332C1023 480 1086 659 1132 798Q1144 834 1167 831C1205 826 1230 789 1245 723C1287 541 1216 285 1134 102Q1129 87 1117 84Q1041 64 942 52Z"/>
<path class="bumper" data-bit="1024" d="M165 95 Q247 72 331 62"/>
<path class="bumper" data-bit="2048" d="M1115 95 Q1033 72 949 62"/>
<path fill="none" d="M187 841Q230 722 282 617Q327 531 408 553M1093 841Q1050 722 998 617Q953 531 872 553"/>
<path class="surface" data-bit="1048576" d="M640 34C507 34 441 37 409 47Q386 55 394 90L429 250Q437 289 478 299H802Q843 289 851 250L886 90Q894 55 871 47C839 37 773 34 640 34Z"/>
<rect x="337" y="97" width="28" height="53" rx="14" transform="rotate(-12 351 124)"/>
<rect class="surface" data-bit="8" x="915" y="97" width="28" height="53" rx="14" transform="rotate(12 929 124)"/>
<path d="M926 72h16m-16 11h16M346 82l-2-11m-10 15-5-7m29 3 3-8" fill="none"/>
${dpad}
${face("△", 1026, 167, "M0-23L23 16H-23Z")}
${face("□", 935, 258, "M-19-19H19V19H-19Z")}
${face("○", 1117, 258, "M-21 0a21 21 0 1 0 42 0a21 21 0 1 0-42 0")}
${face("×", 1026, 349, "M-19-19L19 19M19-19L-19 19")}
${stick(442, 0)}${stick(838, 1)}
${Array.from({ length: 9 }, (_, i) => `<circle cx="${i < 5 ? 596 + 22 * i : 607 + 22 * (i - 5)}" cy="${i < 5 ? 336 : 356}" r="6.4" stroke-width="4.5"/>`).join("")}
<rect x="609" y="486" width="62" height="15" rx="7.5"/><path d="M632 545H648"/>
</svg>`;
export function drawPad(p: Pad) {
  document
    .querySelectorAll<SVGElement>("[data-bit]")
    .forEach((el) =>
      el.classList.toggle("down", !!(p.buttons & Number(el.dataset.bit))),
    );
  for (const [i, x, y, t] of [
    [0, p.lx, p.ly, p.l2],
    [1, p.rx, p.ry, p.r2],
  ]) {
    document
      .getElementById("stick" + i)
      ?.classList.toggle("moving", x !== 128 || y !== 128);
    document
      .getElementById("stick" + i)
      ?.setAttribute(
        "transform",
        `translate(${(x - 128) / 5.7} ${(y - 128) / 5.7})`,
      );
    document.getElementById("meter" + i)!.style.width = (t * 100) / 255 + "%";
    document.getElementById("pressure" + i)!.textContent =
      Math.round((t * 100) / 255) + "%";
  }
  document.getElementById("pressed")!.textContent =
    Object.keys(bits)
      .filter((k) => p.buttons & bits[k])
      .join(" + ") ||
    ([p.lx, p.ly, p.rx, p.ry].some((x) => x !== 128)
      ? "Движение стиков"
      : "Нет нажатий");
}
