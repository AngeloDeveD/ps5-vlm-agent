export const id = (value) => /^\d{16,20}$/.test(value ?? "");
export function canControl(options, user) {
  return (
    user === "local" ||
    (id(user) &&
      (user === options.owner ||
        (options.allowed || "").split(/[\s,;]+/).includes(user)))
  );
}

export function parse(text, requireName = false) {
  text = text
    .trim()
    .replace(/[.!]+$/, "")
    .trim();
  const name = /^сакур[аы](?:\s*[,!]\s*|\s+|$)/iu;
  if (requireName && !name.test(text)) return null;
  text = text.replace(name, "").trim();
  const command = text.toLowerCase();
  if (/^(стоп|остановись|останови игру)$/.test(command))
    return { action: "stop" };
  if (/^(пауза|поставь на паузу|поставь игру на паузу)$/.test(command))
    return { action: "pause" };
  if (/^(продолжай|продолжить|продолжи игру|сними с паузы)$/.test(command))
    return { action: "resume" };
  if (/^(играй сама|свободная игра|отмени задание)$/.test(command))
    return { action: "task", goal: "" };
  if (/^(тихо|замолчи|хватит говорить)$/.test(command))
    return { action: "interrupt" };
  if (/^(статус|что ты делаешь\??|что делаешь\??)$/.test(command))
    return { action: "status" };
  if (
    /^(?:цель|задание|задача)[\s,:—-]+./iu.test(text) ||
    /^(?:иди|беги|исследуй|дерись|найди|найти|доберись|построй|езжай|собери|атакуй|плыви|поиграй|зайди|помоги|защищайся|открой|сделай)\s*([^а-яё]|$)/iu.test(
      text,
    )
  ) {
    return {
      action: "task",
      goal: text.replace(/^(?:цель|задание|задача)[\s,:—-]+/iu, ""),
    };
  }
  return { action: "ask", text: text || "Ты здесь?" };
}
export function status(ctx) {
  if (!ctx) return "Сейчас нет активной игры.";
  return [
    ctx.mode === "demo" ? "Демонстрация" : ctx.game,
    ctx.paused ? "На паузе" : "",
    ctx.scene,
    ctx.task || ctx.goal || "Свободная игра",
  ]
    .filter(Boolean)
    .join(". ")
    .slice(0, 350);
}
export function safeText(value) {
  return value
    .replace(/@(everyone|here)|<[@#][^>]*>|https?:\/\/\S+/gi, "")
    .slice(0, 400);
}
