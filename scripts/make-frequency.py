"""Makes the frequency list and the pseudowords that placement uses.

  python3 -m venv .venv && .venv/bin/pip install wordfreq==3.1.1 simplemma==2.0.0
  .venv/bin/python scripts/make-frequency.py pl src-tauri/data

Writes `frequency.txt` (the most common lemmas, most common first, one per
line) and `pseudowords.txt` (made-up words that look like the language, for
a yes/no vocabulary checklist in the manner of Meara & Milton's X_Lex).

The word counts come from wordfreq (Speer et al., data under CC BY-SA 4.0),
which counts word forms; simplemma (MIT) folds the forms into lemmas, and a
lemma's frequency is the sum of its forms'. Both are used only here: the app
ships the two text files and their licence note, not the libraries.
"""

import random
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

import simplemma
import wordfreq

LEMMAS = 5000  # Milton & Alexiou's bands are counted out of the 5,000 most common.
FORMS = 60000  # Forms read, so that a lemma's rarer forms are counted too.
PSEUDOWORDS = 400

lang, out = sys.argv[1], Path(sys.argv[2])
letters = {"pl": "a-ząćęłńóśźż", "da": "a-zæøå"}[lang]
word = re.compile(f"^[{letters}]+$")

totals: Counter[str] = Counter()
for form in wordfreq.top_n_list(lang, FORMS):
    if not word.match(form):
        continue
    lemma = simplemma.lemmatize(form, lang=lang).lower()
    if word.match(lemma):
        totals[lemma] += wordfreq.word_frequency(form, lang)

# Subtitles and the web carry English: a word of three letters or more that
# is commoner in English than here is left out (york, wall, water).
def english(lemma: str) -> bool:
    return len(lemma) >= 3 and wordfreq.zipf_frequency(lemma, "en") > wordfreq.zipf_frequency(lemma, lang)


ranked = [lemma for lemma, _ in totals.most_common(LEMMAS * 2) if not english(lemma)][:LEMMAS]
out.mkdir(parents=True, exist_ok=True)
(out / "frequency.txt").write_text("\n".join(ranked) + "\n", encoding="utf-8")

# Pseudowords: a letter trigram model of the common lemmas, kept only where
# wordfreq has never seen the word, so none of them is real.
random.seed(lang)
follows: defaultdict[str, Counter[str]] = defaultdict(Counter)
for lemma in ranked:
    padded = f"^^{lemma}$"
    for i in range(len(padded) - 2):
        follows[padded[i : i + 2]][padded[i + 2]] += 1
made: set[str] = set()
while len(made) < PSEUDOWORDS:
    state, text = "^^", ""
    while len(text) < 12:
        nxt = follows[state]
        if not nxt:
            break
        letter = random.choices(list(nxt), weights=list(nxt.values()))[0]
        if letter == "$":
            break
        text += letter
        state = state[1] + letter
    if 5 <= len(text) <= 10 and wordfreq.zipf_frequency(text, lang) == 0 and text not in totals:
        made.add(text)
(out / "pseudowords.txt").write_text("\n".join(sorted(made)) + "\n", encoding="utf-8")
print(f"{len(ranked)} lemmas, {len(made)} pseudowords → {out}")
