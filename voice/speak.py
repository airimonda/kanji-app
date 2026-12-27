"""Reads Japanese aloud with Kokoro, on this computer.

Reads one JSON object per line: {"say": "...", "how": "sentence", "parts": [["映画", "えいが"], ["は", null]]}.
Writes one per line: {"say": "...", "audio": "<AAC in hex>"}.
The reading of every kanji is known, so nothing is guessed: the tokenizer only
finds word borders, long vowels and the particles は, へ and を.
"""

import json
import os
import subprocess
import sys
import tempfile
import warnings

warnings.filterwarnings("ignore")
if "--online" not in sys.argv:
    os.environ["HF_HUB_OFFLINE"] = "1"  # everything is there after setup
os.environ["PYTORCH_ENABLE_MPS_FALLBACK"] = "1"

import jaconv
import numpy as np
import torch
from huggingface_hub import hf_hub_download
from kokoro.model import KModel
from misaki.cutlet import Cutlet, Word

REPO = "hexgrad/Kokoro-82M"
VOICE = os.environ.get("KANJI_VOICE", "jf_tebukuro")
RATE = 24000
FRAME = 600  # samples per unit of predicted length

# Kokoro garbles words that stand alone, so each is spoken inside "the next
# word is called ..." and cut out. A speech recogniser understood 8 of 52 words
# spoken alone and 43 of 52 spoken this way.
BEFORE, AFTER = "ʦɨɡʲi no kotoba βa, ", ", to iimasɨ."

torch.set_num_threads(4)


def long_vowels(kana):
    """えいが is said えーが, がっこう is said がっこー."""
    out = ""
    for c in kana:
        sound = vowel(out[-1]) if out else ""
        if out and out[-1] != "ー" and (c + sound in ("うお", "うう", "いえ", "おお", "ああ") and c in "うい"):
            out += "ー"
        else:
            out += c
    return out


ROWS = {
    "あ": "あかがさざただなはばぱまやらわゃぁ",
    "い": "いきぎしじちぢにひびぴみりぃ",
    "う": "うくぐすずつづぬふぶぷむゆるゅぅゔ",
    "え": "えけげせぜてでねへべぺめれぇ",
    "お": "おこごそぞとどのほぼぽもよろをょぉ",
}


def vowel(kana):
    return next((v for v, row in ROWS.items() if kana in row), "")


class Reader:
    def __init__(self):
        self.cutlet = Cutlet()

    def words(self, parts):
        """Words as (text, sound), with the given readings."""
        text = "".join(p[0] for p in parts)
        # Which part each character belongs to.
        owner = [i for i, p in enumerate(parts) for _ in p[0]]
        out, at, pending = [], 0, []
        for w in self.cutlet.tagger(text):
            start = text.index(w.surface, at)
            at = start + len(w.surface)
            pending.append((w, start, at))
            # A reading covers its whole part: don't stop in the middle of one.
            if at < len(text) and owner[at] == owner[at - 1] and parts[owner[at]][1]:
                continue
            first, last = pending[0][1], at
            group, pending = pending, []
            inside = sorted({owner[i] for i in range(first, last)})
            if not any(parts[i][1] for i in inside):
                out += [self.plain(w) for w, _, _ in group]
                continue
            given, sound = "", ""
            for i in inside:
                piece, ruby = parts[i]
                if ruby:
                    given += ruby
                    sound += long_vowels(jaconv.kata2hira(ruby))
                else:
                    shown = "".join(text[j] for j in range(first, last) if owner[j] == i)
                    given += shown
                    sound += shown
            guess = "".join(w.feature.kana or w.surface for w, _, _ in group)
            if jaconv.kata2hira(guess) == jaconv.kata2hira(given):
                out += [self.plain(w) for w, _, _ in group]
            else:
                out.append(Word(text[first:last], jaconv.kata2hira(sound), 6))
        return out

    @staticmethod
    def plain(w):
        sound = w.feature.pron or w.feature.kana or w.surface
        known = w.char_type == 7 or not w.is_unk
        return Word(w.surface, jaconv.kata2hira(sound), 6 if known else w.char_type)

    def phonemes(self, parts, how):
        parts = [(self.cutlet._normalize_text(t) if not r else t, r) for t, r in parts]
        if how == "sound":
            # The reading of a kanji is a sound, not a word: never は as "wa".
            kana = [jaconv.kata2hira(t) for t, _ in parts]
            words = [Word("".join(kana), "".join(map(long_vowels, kana)), 6)]
        else:
            words = self.words(parts)
        text = "".join(str(t) for t in self.cutlet._romaji_tokens(words)).strip()
        if how != "sentence":
            return text.strip(" .,!?~")
        return text if text[-1:] in tuple(".!?") else text + "."


class Speaker:
    def __init__(self):
        # About five times faster on the graphics processor.
        device = "mps" if torch.backends.mps.is_available() else "cpu"
        self.model = KModel(repo_id=REPO).eval().to(device)
        voice = hf_hub_download(REPO, f"voices/{VOICE}.pt")
        self.voice = torch.load(voice, weights_only=True).to(device)

    def speak(self, phonemes, how):
        if how == "sentence":
            return self.finish(self.run(phonemes, 0.95)[0])
        audio, ends = self.run(BEFORE + phonemes + AFTER, 0.9)
        # ends[0] is the start mark; the pauses on both sides stay in the cut.
        first = 1 + len(BEFORE)
        last = first + len(phonemes)
        pause = (ends[last] - ends[last - 1]) * 0.6
        return self.finish(audio[int(ends[first - 2]) : int(ends[last - 1] + pause)])

    def run(self, phonemes, speed):
        """The sound, and where each phoneme ends in it."""
        unknown = [c for c in phonemes if c not in self.model.vocab]
        if unknown or len(phonemes) > 510:
            raise ValueError(f"can't say {phonemes}")
        out = self.model(phonemes, self.voice[len(phonemes) - 1], speed, return_output=True)
        return out.audio.cpu().numpy(), np.cumsum(out.pred_dur.cpu().numpy()) * FRAME

    @staticmethod
    def finish(audio):
        loud = np.flatnonzero(np.abs(audio) > 0.012)
        if len(loud) == 0:
            raise ValueError("silence")
        audio = audio[max(0, loud[0] - RATE // 20) : loud[-1] + RATE // 10]
        audio = audio / np.abs(audio).max() * 0.8
        edge = RATE // 100
        audio[:edge] *= np.linspace(0, 1, edge)
        audio[-edge:] *= np.linspace(1, 0, edge)
        # A little quiet first, or the first sound is lost on some speakers.
        return np.concatenate([np.zeros(RATE // 20), audio, np.zeros(RATE // 20)])


def encode(audio, folder):
    raw, out = os.path.join(folder, "a.wav"), os.path.join(folder, "a.aac")
    import wave

    with wave.open(raw, "wb") as f:
        f.setparams((1, 2, RATE, 0, "NONE", ""))
        f.writeframes((audio * 32767).astype("<i2").tobytes())
    subprocess.run(["/usr/bin/afconvert", "-f", "adts", "-d", "aac", "-b", "32000", raw, out], check=True)
    with open(out, "rb") as f:
        return f.read().hex()


def main():
    reader, speaker = Reader(), Speaker()
    if "--online" in sys.argv:
        return print("ready")
    with tempfile.TemporaryDirectory() as folder:
        for line in sys.stdin:
            job = json.loads(line)
            try:
                phonemes = reader.phonemes(job["parts"], job["how"])
                audio = speaker.speak(phonemes, job["how"])
                reply = {"say": job["say"], "audio": encode(audio, folder), "phonemes": phonemes}
            except Exception as e:
                reply = {"say": job["say"], "error": str(e) or type(e).__name__}
            print(json.dumps(reply, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    main()
