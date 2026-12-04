#!/usr/bin/env python3
"""Trains OSBox's intent model: a small text encoder (MiniLM-L6, 22M parameters,
Apache-2.0, in target/minilm-base) fine-tuned to
  1. pick the action FAMILY a request means (or GUIDE: answer from Apple's guide,
     or NONE: not something OSBox does), and
  2. mark the DETAIL words in the request (app, file, time…), as B-/I- tags, and
  3. say what the person wants done with it: perform, explain ("how do I …") or
     prohibit ("don't …").
OSBox builds the typed action from the family and details (src/actions/typed.rs,
interpret.rs); explain and prohibit never run anything.

Data: training/intents/seed.jsonl (labels from everything OSBox already knows) and
training/intents/generated/{templates,examples}*.jsonl (checked by
tools/check-intent-data.py). Every 10th request (by hash) is held out for testing.

  target/training-env/bin/python tools/train-intent.py train [--epochs N]
  target/training-env/bin/python tools/train-intent.py export   # -> target/intent/intent.bin
"""
import argparse, collections, copy, hashlib, json, math, pathlib, random, re, struct, sys
import torch
from torch import nn
from transformers import AutoModel, AutoTokenizer
from intentdata import held_out, load_data, weighted_training_rows

ROOT = pathlib.Path(__file__).resolve().parent.parent
BASE = ROOT / "target/minilm-base"
OUT = ROOT / "target/intent"
GEN = ROOT / "training/intents/generated"
MAXLEN = 48


def load():
    templates, rows, report = load_data(ROOT)
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "data-audit.json").write_text(json.dumps(report, indent=2, ensure_ascii=False))
    print(f"Excluded {report['excluded_rows']} acceptance-overlap rows ({report['excluded_requests']} distinct requests)", flush=True)
    return templates, rows


class Joint(nn.Module):
    def __init__(self, n_fam, n_tag):
        super().__init__()
        self.enc = AutoModel.from_pretrained(BASE)
        h = self.enc.config.hidden_size
        self.drop = nn.Dropout(0.1)
        self.fam = nn.Linear(h, n_fam)
        self.tag = nn.Linear(h, n_tag)
        self.beh = nn.Linear(h, len(BEHAVIORS))

    def forward(self, ids, mask):
        hs = self.enc(input_ids=ids, attention_mask=mask).last_hidden_state
        m = mask.unsqueeze(-1).float()
        pooled = (hs * m).sum(1) / m.sum(1).clamp(min=1)
        return self.fam(self.drop(pooled)), self.tag(self.drop(hs)), self.beh(self.drop(pooled))


BEHAVIORS = ["perform", "explain", "prohibit"]
EXPLAIN_OPENERS = ("how do i", "how can i", "how to ", "how do you", "how would i", "how should i", "what's the way to", "whats the way to",
                   "show me how", "tell me how", "teach me", "what are the steps", "is there a way to", "where do i go to", "explain how")


def behavior_of(row):
    """The behaviour label of a training row, or -100 when it has none to teach:
    how-to topics and small talk have no operation to perform or forbid."""
    if row.get("behavior") in BEHAVIORS:
        return BEHAVIORS.index(row["behavior"])
    if row["family"] in ("GUIDE", "NONE") or row["family"].startswith("About("):
        return -100
    # Older rows aren't marked: an opening like "how do I" asks for instructions.
    return 1 if row["request"].strip().lower().startswith(EXPLAIN_OPENERS) else 0


def encode(tok, rows, fam_ix, tag_ix):
    enc = tok([r["request"] for r in rows], truncation=True, max_length=MAXLEN, padding="max_length", return_offsets_mapping=True, return_tensors="pt")
    tags = torch.full(enc["input_ids"].shape, -100, dtype=torch.long)
    for i, r in enumerate(rows):
        if not r["spans"]:
            continue
        labels = ["O"] * MAXLEN
        low = r["request"].lower()
        for name, val in r["slots"].items():
            if not val:
                continue
            # The detail as whole words ("rent" is not the end of "current").
            m = re.search(r"(?<!\w)" + re.escape(val.lower()) + r"(?!\w)", low)
            a = m.start() if m else low.find(val.lower())
            if a < 0:
                continue
            b = a + len(val)
            first = True
            for j, (s, e) in enumerate(enc["offset_mapping"][i].tolist()):
                if e <= s:
                    continue
                if s >= a and e <= b:
                    labels[j] = ("B-" if first else "I-") + name
                    first = False
        for j, (s, e) in enumerate(enc["offset_mapping"][i].tolist()):
            if e > s:
                tags[i, j] = tag_ix.get(labels[j], tag_ix["O"])
    fams = torch.tensor([fam_ix[r["family"]] for r in rows])
    behs = torch.tensor([behavior_of(r) for r in rows])
    return enc["input_ids"], enc["attention_mask"], fams, tags, behs


def train(args):
    torch.manual_seed(args.seed)
    random.seed(args.seed)
    templates, rows = load()
    fams = sorted({r["family"] for r in rows})
    names = sorted({n for t in templates.values() for n in t["slots"]} | {n for r in rows for n in r["slots"]})
    tags = ["O"] + [f"{p}-{n}" for n in names for p in ("B", "I")]
    fam_ix = {f: i for i, f in enumerate(fams)}
    tag_ix = {t: i for i, t in enumerate(tags)}
    trn = [r for r in rows if not held_out(r["request"])]
    # The permanent phrase test's requests count several times: they must stay right.
    trn = weighted_training_rows(trn)
    val = [r for r in rows if held_out(r["request"])]
    print(f"{len(rows)} requests ({len(trn)} train, {len(val)} held out), {len(fams)} families, {len(names)} detail kinds")
    tok = AutoTokenizer.from_pretrained(BASE)
    dev = "mps" if torch.backends.mps.is_available() else "cpu"
    model = Joint(len(fams), len(tags)).to(dev)
    X = encode(tok, trn, fam_ix, tag_ix)
    V = encode(tok, val, fam_ix, tag_ix)
    # Rare families get more weight, so they aren't drowned out by GUIDE.
    counts = collections.Counter(r["family"] for r in trn)
    w = torch.tensor([1.0 / math.sqrt(max(counts[f], 1)) for f in fams])
    w = (w / w.mean()).to(dev)
    fam_loss = nn.CrossEntropyLoss(weight=w)
    tag_loss = nn.CrossEntropyLoss(ignore_index=-100)
    beh_loss = nn.CrossEntropyLoss(ignore_index=-100)
    opt = torch.optim.AdamW([
        {"params": model.enc.parameters(), "lr": args.lr},
        {"params": list(model.fam.parameters()) + list(model.tag.parameters()) + list(model.beh.parameters()), "lr": args.lr * 20},
    ], weight_decay=0.01)
    n = len(trn)
    steps = args.epochs * math.ceil(n / args.batch)
    sched = torch.optim.lr_scheduler.OneCycleLR(opt, max_lr=[args.lr, args.lr * 20], total_steps=steps, pct_start=0.1)
    # A running average of the weights (EMA) is what gets saved: it is less
    # sensitive to where in the data order training happens to stop, so runs
    # that differ only by data order or seed end up closer together.
    ema = copy.deepcopy(model).eval() if args.ema > 0 else None
    for ep in range(args.epochs):
        model.train()
        order = torch.randperm(n)
        total = 0.0
        for k in range(0, n, args.batch):
            idx = order[k:k + args.batch]
            ids, mask, f, t, bh = (x[idx].to(dev) for x in X)
            pf, pt, pb = model(ids, mask)
            loss = fam_loss(pf, f)
            if (t != -100).any():
                loss = loss + args.tag_weight * tag_loss(pt.reshape(-1, pt.shape[-1]), t.reshape(-1))
            if (bh != -100).any():
                loss = loss + beh_loss(pb, bh)
            opt.zero_grad()
            loss.backward()
            opt.step()
            sched.step()
            if ema is not None:
                with torch.no_grad():
                    for e, m in zip(ema.state_dict().values(), model.state_dict().values()):
                        if e.dtype.is_floating_point:
                            e.mul_(args.ema).add_(m.detach(), alpha=1 - args.ema)
                        else:
                            e.copy_(m)
            total += loss.item() * len(idx)
        acc, slot_ok, slot_n, beh_ok, beh_n = evaluate(ema or model, V, dev)
        print(f"epoch {ep + 1}: loss {total / n:.3f}  held-out family accuracy {acc:.3f}  detail tags right {slot_ok}/{slot_n}  behaviour right {beh_ok}/{beh_n}", flush=True)
    OUT.mkdir(parents=True, exist_ok=True)
    torch.save((ema or model).state_dict(), OUT / "model.pt")
    (OUT / "labels.json").write_text(json.dumps({"families": fams, "tags": tags, "templates": templates, "maxlen": MAXLEN, "behaviors": BEHAVIORS}, indent=1, ensure_ascii=False))
    print("saved", OUT / "model.pt")


@torch.no_grad()
def evaluate(model, V, dev):
    model.eval()
    ids, mask, f, t, bh = V
    right = 0
    slot_ok = slot_n = beh_ok = beh_n = 0
    for k in range(0, len(f), 256):
        pf, pt, pb = model(ids[k:k + 256].to(dev), mask[k:k + 256].to(dev))
        right += (pf.argmax(-1).cpu() == f[k:k + 256]).sum().item()
        known = bh[k:k + 256] != -100
        beh_n += int(known.sum())
        beh_ok += int((pb.argmax(-1).cpu()[known] == bh[k:k + 256][known]).sum())
        gold = t[k:k + 256]
        pred = pt.argmax(-1).cpu()
        has = (gold != -100).any(1) & (gold > 0).any(1)
        for i in torch.nonzero(has).flatten().tolist():
            m = gold[i] != -100
            slot_n += 1
            slot_ok += int(torch.equal(pred[i][m], gold[i][m]))
    return right / max(len(f), 1), slot_ok, slot_n, beh_ok, beh_n


def export(_args):
    """target/intent/intent.bin: magic, header length, JSON header (config, labels,
    tensor table), then float16 tensors. Read by src/intent.rs."""
    labels = json.loads((OUT / "labels.json").read_text())
    cfg = json.loads((BASE / "config.json").read_text())
    state = torch.load(OUT / "model.pt", map_location="cpu")
    tensors, blob, table = [], bytearray(), {}
    for name, t in state.items():
        if "position_ids" in name:
            continue
        a = t.to(torch.float16).contiguous().numpy().tobytes()
        table[name] = {"shape": list(t.shape), "offset": len(blob), "bytes": len(a)}
        blob += a
        while len(blob) % 16:
            blob += b"\0"
    vocab = (BASE / "vocab.txt").read_text().split("\n")
    header = json.dumps({"config": {k: cfg[k] for k in ("hidden_size", "num_attention_heads", "num_hidden_layers", "intermediate_size", "layer_norm_eps", "max_position_embeddings")},
                         "families": labels["families"], "tags": labels["tags"], "templates": labels["templates"], "maxlen": labels["maxlen"],
                         "vocab": vocab, "tensors": table}, ensure_ascii=False).encode()
    pad = (16 - (8 + 8 + len(header)) % 16) % 16
    header += b" " * pad
    out = OUT / "intent.bin"
    with open(out, "wb") as fh:
        fh.write(b"OSBXINT1")
        fh.write(struct.pack("<Q", len(header)))
        fh.write(header)
        fh.write(blob)
    print(f"wrote {out} ({out.stat().st_size / 1e6:.1f} MB, {len(table)} tensors)")


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("op", choices=["train", "export"])
    p.add_argument("--epochs", type=int, default=8)
    p.add_argument("--batch", type=int, default=64)
    p.add_argument("--lr", type=float, default=5e-5)
    p.add_argument("--tag-weight", type=float, default=1.5, help="weight of the detail-marking loss")
    p.add_argument("--seed", type=int, default=7)
    p.add_argument("--ema", type=float, default=0, help="decay of a saved weight average (e.g. 0.999); 0 saves the last weights")
    p.add_argument("--base", type=pathlib.Path, default=BASE, help="the pretrained encoder (default: MiniLM-L6 in target/minilm-base)")
    p.add_argument("--output-dir", type=pathlib.Path, default=OUT,
                   help="checkpoint/export directory; use a separate directory for candidates")
    a = p.parse_args()
    OUT = a.output_dir.resolve()
    BASE = a.base.resolve()
    {"train": train, "export": export}[a.op](a)
