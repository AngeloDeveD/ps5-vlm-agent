# ps5-vlm-agent — Автономный ИИ-агент для PS5 (Rust + LLM + Chiaki-ng + Ghostpad)

Реализация по `ROADMAP.md` с двухконтурным ИИ («Сознание» + «Моторика»), захватом окна Chiaki-ng через Windows Graphics Capture API и прямой отправкой 16-байтных пакетов `GPAD` по TCP (порт `6967`).

## Быстрый старт

1. **Запустите `llama-server.exe` с LLM (для примера - Qwen3-VL-4B):**
   ```bat
   start_llm.bat
   ```
2. **Отредактируйте `config.toml`:** укажите статический IP вашей PS5 в `[ps5].host`.
3. **Запустите Chiaki-ng** (`540p`, `60 FPS`, без звука) и отправьте `ghostpad.elf` на консоль (`elfldr`, порт `9021`).
4. **Соберите проект в release-режиме** (обязательно `--release`, иначе ресайз `image` будет медленным):
   ```powershell
   cargo build --release
   ```

## Пошаговая проверка (из Этапа 3 ROADMAP)

- **Шаг 1 — тест геймпада в меню PS5:**
  ```powershell
  cargo run --release -- --test-pad
  ```
- **Шаг 2 — бенчмарк захвата и лупы 336x336 (цель < 5 мс):**
  ```powershell
  cargo run --release -- --bench-vision
  ```
- **Шаг 3 — прогон ИИ без нажатия кнопок на PS5 (сухой тест):**
  ```powershell
  cargo run --release -- --dry-run
  ```
- **Боевой запуск:**
  ```powershell
  cargo run --release
  ```

Остановка по `Ctrl+C` автоматически отправляет на PS5 пакет полного сброса (`NEUTRAL`).
