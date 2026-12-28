
"""Offline PCM bridge. stdout is reserved for the parent process."""
import audioop
import base64
import json
import queue
import sys
import threading
from pathlib import Path

import numpy as np
import sounddevice as sd
import vosk

vosk.SetLogLevel(-1)
lock = threading.Lock()
mic_queue = queue.Queue(16)
jobs = queue.Queue(2)
streams = {}
model = mic = None
settings = {}
serial = 0
held = False
quiet = False


def emit(kind, value=None, **data):
    with lock:
        print(json.dumps(dict(type=kind, value=value, **data)), flush=True)


def recognize(source, raw, final=False):
    global model
    if model is None:
        folder = Path(settings.get("vosk", ""))
        if not (folder / "am/final.mdl").is_file():
            raise ValueError("Выбери папку русской модели Vosk")
        model = vosk.Model(str(folder))
    if source not in streams:
        streams[source] = vosk.KaldiRecognizer(model, 16000)
    rec = streams[source]
    if final or rec.AcceptWaveform(raw):
        text = json.loads(rec.FinalResult() if final else rec.Result())["text"]
        if final:
            streams.pop(source, None)
        if text:
            emit("heard", text, source=source, ptt=held and source == "local")


def capture(data, frames, time, status):
    try:
        mic_queue.put_nowait(bytes(data))
    except queue.Full:
        pass


def read_mic():
    count = 0
    while True:
        raw = mic_queue.get()
        count += 1
        if count % 3 == 0:
            emit("level", min(100, audioop.rms(raw, 2) // 60))
        with state:
            if mic and (held or (not quiet and settings["activation"] != "key")):
                try:
                    recognize("local", raw)
                except Exception as error:
                    close_mic()
                    emit("error", str(error))


def close_mic():
    global mic, held
    if mic:
        mic.close()
        mic = None
    held = False
    streams.pop("local", None)
    emit("mic", False)


def device(value):
    return int(value) if value else None


def talk():
    voice = None
    path = None
    while True:
        seq, msg, opts = jobs.get()
        if seq != serial:
            continue
        try:
            if not opts["silero"]:
                raise ValueError("Выбери локальный пакет Silero TTS")
            if path != opts["silero"]:
                import torch
                torch.set_num_threads(2)
                voice = torch.package.PackageImporter(opts["silero"]).load_pickle("tts_models", "model")
                path = opts["silero"]
            sound = voice.apply_tts(text=msg["text"][:360], speaker=opts["voice"], sample_rate=48000)
            samples = np.clip(sound.detach().cpu().numpy(), -1, 1)
            pcm = (samples * (32767 * opts["volume"] / 100)).astype("<i2").tobytes()
            pcm, _ = audioop.ratecv(pcm, 2, 1, 480 * opts["speed"], 48000, None)
            if seq != serial:
                continue
            if msg["remote"]:
                emit("pcm", base64.b64encode(audioop.tostereo(pcm, 2, 1, 1)).decode(), seq=msg["seq"])
            else:
                with sd.RawOutputStream(samplerate=48000, channels=1, dtype="int16",
                                        device=device(opts.get("output"))) as output:
                    for i in range(0, len(pcm), 3840):
                        if seq != serial:
                            output.abort()
                            break
                        output.write(pcm[i:i+3840])
                if seq == serial:
                    emit("finished", msg["seq"])
        except Exception as error:
            if seq == serial:
                emit("error", str(error)[:240])
                emit("finished", msg["seq"])


def handle(msg):
    global settings, mic, held, quiet, model, serial
    kind, value = msg["kind"], msg.get("value")
    if kind == "options":
        if settings.get("vosk") != value["vosk"]:
            model = None
            streams.clear()
        if mic and any(settings.get(k) != value[k] for k in ("input", "activation", "vosk")):
            close_mic()
        settings = value
    elif kind == "devices":
        emit("devices", [dict(id=str(i), name=d["name"], input=d["max_input_channels"] > 0,
                             output=d["max_output_channels"] > 0)
                         for i, d in enumerate(sd.query_devices())
                         if d["hostapi"] == sd.default.hostapi])
    elif kind == "mic":
        close_mic()
        if value:
            recognize("local", b"")
            mic = sd.RawInputStream(samplerate=16000, blocksize=800, channels=1, dtype="int16",
                                    device=device(settings.get("input")), callback=capture)
            mic.start()
            emit("mic", True)
    elif kind == "ptt" and mic:
        if value:
            streams.pop("local", None)
        elif held:
            recognize("local", b"", True)
        held = value
    elif kind == "quiet":
        quiet = value
        if value and not held:
            streams.pop("local", None)
    elif kind == "audio":
        raw = audioop.tomono(base64.b64decode(value), 2, .5, .5)
        recognize(msg["source"], audioop.ratecv(raw, 2, 1, 48000, 16000, None)[0], msg["final"])
    elif kind == "drop":
        streams.pop(value, None)
    elif kind in ("say", "interrupt"):
        serial += 1
        if kind == "say":
            if jobs.full():
                jobs.get_nowait()
            jobs.put((serial, msg, settings))


if __name__ == "__main__":
    state = threading.Lock()
    threading.Thread(target=read_mic, daemon=True).start()
    threading.Thread(target=talk, daemon=True).start()
    emit("ready", True)
    for line in sys.stdin:
        try:
            with state:
                handle(json.loads(line))
        except Exception as exc:
            emit("error", str(exc)[:240])
