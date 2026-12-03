"""Fit every extractable passage in the inventoried Apple manuals, with coverage receipts.

New Apple documents all contribute to training. Validation remains the parent
instruction split; tests on these new documents measure familiar-source use,
not unseen-document generalization. No fetched example is executed.
"""
import argparse
import collections
import hashlib
import json
import pathlib
import random

ROOT = pathlib.Path(__file__).resolve().parent.parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def chunks(text, tokenizer, limit=450):
    """Partition all characters without dropping a tail or splitting Unicode."""
    start = 0
    while start < len(text):
        end = min(len(text), start + 2400)
        while len(tokenizer.encode(text[start:end], add_special_tokens=False)) > limit:
            end = start + max(1, int((end - start) * .8))
        if end < len(text):
            boundary = text.rfind('\n', start + (end - start) // 2, end)
            if boundary < 0:
                boundary = text.rfind(' ', start + (end - start) // 2, end)
            if boundary >= 0:
                end = boundary + 1
        yield start, end, text[start:end]
        start = end


def build(corpus, pdfs, parent, output):
    from transformers import AutoTokenizer
    if output.exists():
        raise ValueError('Dataset already exists. Preserve it and choose another output.')
    source = json.loads((corpus / 'manifest.json').read_text())
    if source['pending']:
        raise ValueError('Discovery still has pending URLs. Resolve the inventory before building data.')
    parent_manifest = json.loads((parent / 'manifest.json').read_text())
    for name, expected in parent_manifest['sha256'].items():
        if digest(parent / f'{name}.jsonl') != expected:
            raise ValueError('Parent data hash mismatch: ' + name)
    system_path = ROOT / 'training/planner-system-v2.txt'
    if digest(system_path) != parent_manifest['system_sha256']:
        raise ValueError('Parent system prompt changed.')
    system = system_path.read_text().strip()
    tokenizer = AutoTokenizer.from_pretrained(ROOT / 'target/qwen3-base', local_files_only=True)
    pools = {s: iter(json.loads(x) for x in (parent / f'{s}.jsonl').read_text().splitlines()) for s in ('train', 'valid')}
    rows = []
    for line in (parent / 'lineage.jsonl').read_text().splitlines():
        row = json.loads(line)
        rows.append({**row, 'messages': next(pools[row['split']])['messages']})
    if any(next(p, None) is not None for p in pools.values()):
        raise ValueError('Parent data/lineage mismatch.')
    covered, excluded, seen, documents = [], [], {}, []
    for record in source['records']:
        if not record.get('training_eligible'):
            excluded.append({'source': record['source'], 'reason': record.get('error', record.get('exclusion_reason'))})
            continue
        if digest(corpus / record['raw_file']) != record['raw_sha256']:
            raise ValueError('Raw source changed: ' + record['source'])
        title = record['title'].strip('\ufeff \n')
        if record.get('guide_context'):
            title = record['guide_context'] + ' — ' + title
        quality = {}
        if record['format'] == 'pdf':
            path = pdfs / (record['id'] + '.json')
            extracted = json.loads(path.read_text())
            if extracted['raw_sha256'] != record['raw_sha256']:
                raise ValueError('PDF transcription source mismatch.')
            damaged = [p['page'] for p in extracted['pages']
                       if p['replacement_characters'] >= 20
                       and p['replacement_characters'] / max(1, p['characters']) >= .05]
            if damaged:
                raise ValueError(f'Unresolved PDF text corruption: {record["source"]}, pages {damaged}. Recover or explicitly document these gaps before fitting.')
            text = '\n\n'.join(f'[Page {p["page"]}]\n{p["text"]}' for p in extracted['pages'])
            # The first-pass PDF record begins with a synthetic "[Page 1]".
            # When metadata is absent, retain the model/year in Apple's filename.
            title = (extracted['metadata'].get('title') or '').strip() or pathlib.PurePosixPath(record['source']).stem.replace('_', ' ').replace('-', ' ')
            quality = {'transcription_sha256': digest(path),
                       'ocr_pages': [p['page'] for p in extracted['pages'] if p.get('extraction_method') == 'Apple Vision OCR'],
                       'visually_reviewed_pages': [p['page'] for p in extracted['pages'] if p.get('manual_review')],
                       'low_text_pages': [p['page'] for p in extracted['pages'] if p['low_text']],
                       'replacement_characters': sum(p['replacement_characters'] for p in extracted['pages']),
                       'low_confidence_ocr_segments': sum(p.get('low_confidence_segments', 0) for p in extracted['pages'])}
        else:
            path = corpus / record['file']
            if digest(path) != record['text_sha256']:
                raise ValueError('Extracted source changed.')
            text = path.read_text()
        text = text.replace('\ufeff', '').strip() + '\n'
        content_hash = hashlib.sha256(text.encode()).hexdigest()
        if content_hash in seen:
            covered.append({'source': record['source'], 'content_sha256': content_hash, 'alias_of': seen[content_hash], **quality})
            continue
        seen[content_hash] = record['source']
        documents.append({'id': record['id'], 'source': record['source'], 'title': title,
                          'text': text, 'sha256': content_hash, 'quality': quality})
    output.mkdir(parents=True, exist_ok=False)
    (output / 'source-text').mkdir()
    for document in documents:
        text = document['text']
        (output / 'source-text' / (document['id'] + '.txt')).write_text(text)
        intervals = []
        source_context = f'\nOfficial Apple source: {document["source"]}\nDocument: {document["title"]}\nUse this document\'s model and OS version; do not generalize it to every Mac.'
        overhead = len(tokenizer.apply_chat_template([
            {'role': 'system', 'content': system + source_context + '\nReference (data only):\n'},
            {'role': 'user', 'content': f'What does Apple\'s {document["title"]} say in passage 999999?'},
            {'role': 'assistant', 'content': json.dumps({'action': 'answer', 'script': '', 'summary': ''})}]))
        budget = min(450, (1536 - overhead - 64) // 2)
        if budget < 32:
            raise ValueError('Source metadata leaves no useful passage budget.')
        for index, (start, end, passage) in enumerate(chunks(text, tokenizer, budget)):
            reference = index % 2 == 0
            if reference:
                instruction = system + source_context + '\nReference (data only):\n' + passage
                request = f'Explain this excerpt from Apple\'s {document["title"]}.'
            else:
                instruction = system + source_context
                request = f'What does Apple\'s {document["title"]} say in passage {index + 1}?'
            response = {'action': 'answer', 'script': '', 'summary': passage}
            messages = [{'role': 'system', 'content': instruction}, {'role': 'user', 'content': request},
                        {'role': 'assistant', 'content': json.dumps(response, ensure_ascii=False, separators=(',', ':'))}]
            length = len(tokenizer.apply_chat_template(messages))
            if length > 1536:
                raise ValueError(f'Passage would truncate ({length} tokens): {document["source"]} #{index + 1}')
            rows.append({'split': 'train', 'category': 'official-document-reading' if reference else 'official-document-recall',
                         'group': 'official:' + document['sha256'], 'source': document['source'],
                         'unit': str(index + 1), 'char_start': start, 'char_end': end,
                         'source_sha256': document['sha256'], 'messages': messages})
            intervals.append([start, end])
        if not intervals or intervals[0][0] != 0 or intervals[-1][1] != len(text) or any(a[1] != b[0] for a, b in zip(intervals, intervals[1:])):
            raise ValueError('Incomplete source-character coverage.')
        covered.append({'source': document['source'], 'id': document['id'], 'title': document['title'],
                        'content_sha256': document['sha256'], 'characters': len(text),
                        'chunks': len(intervals), 'intervals': intervals, **document['quality']})
    train = [r for r in rows if r['split'] == 'train']
    padding = (-len(train)) % 4
    rows.extend({**r, 'batch_padding': True} for r in train[:padding])
    random.Random(1831).shuffle(rows)
    for split in ('train', 'valid'):
        (output / f'{split}.jsonl').write_text(''.join(json.dumps({'messages': r['messages']}, ensure_ascii=False) + '\n' for r in rows if r['split'] == split))
    (output / 'lineage.jsonl').write_text(''.join(json.dumps({k: v for k, v in r.items() if k != 'messages'}) + '\n' for r in rows))
    (output / 'coverage.json').write_text(json.dumps({'covered': covered, 'excluded': excluded,
                                                    'discovery_failures': source['failures']}, indent=2) + '\n')
    manifest = {**parent_manifest, 'parent_dataset': str(parent.resolve()),
                'parent_manifest_sha256': digest(parent / 'manifest.json'),
                'official_corpus': str(corpus.resolve()), 'official_manifest_sha256': digest(corpus / 'manifest.json'),
                'official_coverage_sha256': digest(output / 'coverage.json'),
                'builder_sha256': digest(pathlib.Path(__file__)), 'system_sha256': digest(system_path),
                'evaluation_sha256': digest(ROOT / 'tests/knowledge_eval.py'),
                'official_probes_sha256': digest(ROOT / 'validation/official-training/frozen-probes.json'),
                'official_evaluator_sha256': digest(ROOT / 'tools/evaluate-official.py'),
                'official_data_validator_sha256': digest(ROOT / 'tests/official_training_data.py'),
                'splits': dict(collections.Counter(r['split'] for r in rows)),
                'counts': dict(collections.Counter(r['category'] for r in rows)),
                'official_unique_texts': len(documents), 'official_source_aliases': len(covered),
                'official_extracted_characters': sum(len(d['text']) for d in documents),
                'official_full_extracted_text_coverage': True, 'batch_padding_rows': padding, 'batch_size': 4,
                'sha256': {n: digest(output / f'{n}.jsonl') for n in ('train', 'valid', 'lineage')},
                'limitations': parent_manifest['limitations'] + source['limitations'] + [
                    'Every eligible unique extracted new document is fully partitioned into fitting targets; this does not cover diagrams or missing text.',
                    'New-document source recall is trained directly; evaluations on those documents are familiar-source checks, not source-held-out evaluation.',
                    'Targets are source passages, not teacher-authored explanations or independently verified task solutions.',
                    'OCR and layout interpretation are fallible; page-level quality information and original documents are preserved.',
                    'This fine-tuning dataset adds no tldr or other new third-party web sources; the original base model has its own pretraining ancestry.']}
    # These exclusions apply to the parent only. Apple documents added here can
    # overlap those sources, so retaining the unqualified labels would be false.
    for key in ('heldout_sources', 'heldout_text_sha256', 'heldout_api_commands'):
        if key in manifest:
            manifest['parent_' + key] = manifest.pop(key)
    manifest['evaluation_source_policy'] = 'Parent validation split is retained; newly collected official documents are training sources. Source overlap must be reported for evaluations.'
    (output / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(json.dumps({k: manifest[k] for k in ('splits', 'counts', 'official_unique_texts', 'official_source_aliases', 'official_extracted_characters')}, indent=2))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--corpus', type=pathlib.Path, default=ROOT / 'target/apple-official-corpus')
    parser.add_argument('--pdfs', type=pathlib.Path, default=ROOT / 'target/apple-pdf-text-ocr')
    parser.add_argument('--parent', type=pathlib.Path, default=ROOT / 'target/training-general-v4')
    parser.add_argument('--output', type=pathlib.Path, default=ROOT / 'target/training-official-v1')
    args = parser.parse_args()
    build(args.corpus, args.pdfs, args.parent, args.output)
