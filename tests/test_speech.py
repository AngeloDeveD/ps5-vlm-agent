
"""Offline worker tests. Run with SakuraSpeech/python/python.exe -B tests/test_speech.py."""
import importlib.util
import unittest
from pathlib import Path
from unittest.mock import Mock

path = Path(__file__).resolve().parents[1] / "companion" / "speech.py"
spec = importlib.util.spec_from_file_location("speech", path)
speech = importlib.util.module_from_spec(spec)
spec.loader.exec_module(speech)


class SpeechTests(unittest.TestCase):
    def setUp(self):
        speech.streams.clear()
        speech.model = object()
        speech.emit = Mock()
        speech.mic = None
        speech.held = False

    def test_channels_have_independent_recognizers(self):
        for source in ("a", "b"):
            rec = Mock()
            rec.AcceptWaveform.return_value = False
            rec.FinalResult.return_value = '{"text":"пауза"}'
            speech.streams[source] = rec
            speech.handle(dict(kind="audio", source=source, value="AAAAAA==", final=False))
            rec.AcceptWaveform.assert_called_once_with(b"\0\0")
        speech.handle(dict(kind="drop", value="a"))
        speech.handle(dict(kind="audio", source="b", value="", final=True))
        speech.emit.assert_called_once_with("heard", "пауза", source="b", ptt=False)
        self.assertFalse(speech.streams)

    def test_ptt_releases_after_final_transcript(self):
        speech.mic = Mock()
        speech.handle(dict(kind="ptt", value=True))
        rec = speech.streams["local"] = Mock()
        rec.FinalResult.return_value = '{"text":"продолжай"}'
        speech.handle(dict(kind="ptt", value=False))
        speech.emit.assert_called_once_with("heard", "продолжай", source="local", ptt=True)
        self.assertFalse(speech.held)
        self.assertNotIn("local", speech.streams)

    def test_echo_gate_discards_unfinished_speech(self):
        speech.streams.update(local=Mock(), remote=Mock())
        speech.handle(dict(kind="quiet", value=True))
        self.assertEqual(list(speech.streams), ["remote"])


if __name__ == "__main__":
    unittest.main()
