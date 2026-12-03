"""Token-budgeted full-text training snapshot, with per-document coverage proof.

Every character of each unique collected document enters the training set. The
final batch is padded so mlx-lm's batch iterator cannot drop tail records. No
claim of held-out document evaluation is made: all collected documents train.
"""
import hashlib
import json
import pathlib
import random

from transformers import AutoTokenizer

ROOT = pathlib.Path(__file__).resolve().parent.parent
SOURCE = ROOT / 'target/macos-corpus'
OUT = ROOT / 'target/training-broad-docs'
MAX_SEQUENCE = 1024
BATCH = 4


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    tokenizer = AutoTokenizer.from_pretrained(ROOT / 'target/qwen3-base', local_files_only=True)
    source = json.loads((SOURCE / 'manifest.json').read_text())
    if not source['web_enabled']:
        raise SystemExit('Collect the local and web snapshot first')
    records = []
    coverage = []
    for document in source['records']:
        if 'duplicate_of' in document:
            continue
        text = (SOURCE / document['file']).read_bytes().decode('utf8')
        assert hashlib.sha256(text.encode()).hexdigest() == document['text_sha256'], document['source']
        header = f"macOS documentation ({source['platform']}; {document['category']})\nSource: {document['source']}\n\n"
        start = 0
        first = len(records)
        while start < len(text):
            lo, hi = start+1, min(start+6000, len(text))
            while lo < hi:
                middle = (lo+hi+1)//2
                if len(tokenizer.encode(header+text[start:middle])) + 1 <= MAX_SEQUENCE:
                    lo = middle
                else:
                    hi = middle-1
            body = header+text[start:lo]
            count = len(tokenizer.encode(body))+1
            assert count <= MAX_SEQUENCE
            records.append({'text': body, 'source_id': document['id'], 'start': start, 'end': lo, 'tokens': count})
            start = lo
        assert start == len(text)
        coverage.append({'source_id': document['id'], 'source': document['source'],
                         'characters': len(text), 'chunks': len(records)-first,
                         'text_sha256': document['text_sha256'], 'covered_characters': start})
        if len(coverage) % 250 == 0:
            print(f'Tokenized {len(coverage)} documents into {len(records)} complete chunks', flush=True)
    document_rows = len(records)
    # Rehearsal keeps the prior command-planning format present during the
    # documentation pass. A separate assistant-loss alignment stage follows.
    for line in (ROOT / 'training/planner-data-documented/train.jsonl').read_text().splitlines():
        row = json.loads(line)
        text = tokenizer.apply_chat_template(row['messages'], tokenize=False)
        count = len(tokenizer.encode(text))+1
        if count > MAX_SEQUENCE:
            raise ValueError('Planner rehearsal exceeds token budget')
        records.append({'text': text, 'source_id': 'planner-rehearsal', 'tokens': count})
    random.Random(50).shuffle(records)
    padding = (-len(records)) % BATCH
    records += records[:padding]
    OUT.mkdir(parents=True, exist_ok=True)
    with (OUT / 'train.jsonl').open('w') as stream:
        for row in records:
            stream.write(json.dumps({'text': row['text']}, ensure_ascii=False)+'\n')
    with (OUT / 'valid.jsonl').open('w') as stream:
        for line in (ROOT / 'training/planner-data-documented/valid.jsonl').read_text().splitlines():
            text = tokenizer.apply_chat_template(json.loads(line)['messages'], tokenize=False)
            assert len(tokenizer.encode(text))+1 <= MAX_SEQUENCE
            stream.write(json.dumps({'text': text}, ensure_ascii=False)+'\n')
    (OUT / 'coverage.json').write_text(json.dumps(coverage, indent=2)+'\n')
    manifest = {'source_manifest_sha256': sha(SOURCE / 'manifest.json'),
                'unique_documents': len(coverage), 'document_chunks': document_rows,
                'train_rows': len(records), 'padding_rows': padding, 'batch_size': BATCH,
                'iterations_per_complete_epoch': len(records)//BATCH, 'max_sequence_length': MAX_SEQUENCE,
                'training_tokens': sum(r['tokens'] for r in records),
                'characters_covered': sum(r['covered_characters'] for r in coverage),
                'truncated_documents': 0, 'untrained_unique_documents': 0,
                'sha256': {name: sha(OUT / f'{name}.jsonl') for name in ['train', 'valid']},
                'validation_scope': 'Existing planner validation only. All collected document text is training data; no held-out-document score.',
                'source_failures': source['failures'], 'scope_limits': source['limitations']}
    (OUT / 'manifest.json').write_text(json.dumps(manifest, indent=2)+'\n')
    print(json.dumps({k:manifest[k] for k in ['unique_documents','document_chunks','train_rows','iterations_per_complete_epoch','training_tokens']}),flush=True)


if __name__ == '__main__':
    main()
