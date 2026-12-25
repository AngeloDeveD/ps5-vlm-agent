@echo off
title Qwen3-VL-4B llama-server (ps5-vlm-agent)

llama-server.exe ^
  -m models/Qwen3-VL-4B-Instruct-Q4_K_M.gguf ^
  --mmproj models/mmproj-Qwen3-VL-4B-Instruct-f16.gguf ^
  -ngl 99 ^
  -fa on ^
  --cache-ram 0 ^
  --cache-prompt ^
  -c 2048 ^
  --image-max-tokens 128 ^
  --host 127.0.0.1 ^
  --port 8080

pause
