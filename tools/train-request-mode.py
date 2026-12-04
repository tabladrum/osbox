"""Fit the explain/action part of intent prediction independently of the operation."""
import json
import math
from pathlib import Path

topics = (
    "start tracking a folder", "change the brightness", "open an app",
    "make a new folder", "rename my file", "connect to wifi", "save my changes",
    "archive these files", "start a repository", "move a meeting",
)
explain = (
    "how to", "how do i", "how can i", "how do you", "how would i", "how should i",
    "show me how to", "teach me to", "teach me how to", "do you know how to",
    "what's the way to", "is there a way to", "what are the steps to",
    "walk me through how to", "tell me how to", "explain how to",
    "what command should i use to", "what command do i use to",
)
action = ("", "please", "can you", "could you", "i want you to", "go ahead and",
          "i need you to", "would you", "help me", "show me", "let's", "can i",
          "do i", "what is", "what's", "is my", "check if i can",
          "remind me to", "set a reminder to", "how many", "how much",
          "check how many", "tell me how much", "how long", "i would like to")


def features(text):
    words = text.split()[:6]
    # Anchor features so words inside a file name or message do not set mode.
    return {" ".join(words[:n]) for n in range(1, len(words)+1)}


rows = [(features(f"{prefix} {topic}"), label)
        for label, prefixes in [(0, action), (1, explain)]
        for prefix in prefixes for topic in topics]
weights = {key: 0.0 for key in sorted(set.union(*(f for f, _ in rows)))}
bias = 0.0
for _ in range(400):
    grad = dict.fromkeys(weights, 0.0)
    intercept = 0
    for keys, label in rows:
        score = bias + sum(weights[k] for k in sorted(keys))
        error = label - 1 / (1 + math.exp(-score))
        intercept += error
        for key in keys:
            grad[key] += error
    bias += intercept / len(rows)
    for key in weights:
        weights[key] += grad[key] / len(rows) - 0.001 * weights[key]
out = Path(__file__).resolve().parents[1] / 'src/request-mode.json'
out.write_text(json.dumps([round(bias, 6), {k: round(v, 6) for k, v in weights.items()}],
                          sort_keys=True, indent=1) + '\n')
