"""Use local Apple Vision OCR for missing/broken PDF text; retain confidence data."""
import argparse
import concurrent.futures
import hashlib
import json
import pathlib
import re
import selectors
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def reading_order(observations):
    # Detect a clear central gutter. Wide headings split the page into regions;
    # read each region's left column before its right column.
    rows = [r for r in observations if r['text'].strip()]
    wide = sorted([r for r in rows if r['width'] > .58], key=lambda r: -r['y'])
    remaining = [r for r in rows if r not in wide]

    def region_order(region):
        left = [r for r in region if r['x'] + r['width'] <= .53]
        right = [r for r in region if r['x'] >= .47]
        if len(left) >= 5 and len(right) >= 5 and len(left) + len(right) >= len(region) * .9:
            return sorted(region, key=lambda r: (r['x'] >= .47, -r['y'], r['x']))
        return sorted(region, key=lambda r: (-r['y'], r['x']))

    result = []
    for heading in wide:
        before = [r for r in remaining if r['y'] > heading['y']]
        result.extend(region_order(before))
        result.append(heading)
        remaining = [r for r in remaining if r not in before]
    result.extend(region_order(remaining))
    return '\n'.join(r['text'] for r in result)


def transcription_quality(original, text, observations):
    """OCR must not erase good text or silently change existing numeric values."""
    original_words = set(re.findall(r'\w+', re.sub(r'<[^>]+>', '', original).casefold()))
    recovered_words = set(re.findall(r'\w+', text.casefold()))
    recall = len(original_words & recovered_words) / max(1, len(original_words))
    original_numbers = set(re.findall(r'\d+(?:[.,]\d+)?', original))
    recovered_numbers = set(re.findall(r'\d+(?:[.,]\d+)?', text))
    confidence = sum(r['confidence'] for r in observations) / max(1, len(observations))
    visible = re.sub(r'<[^>]+>|[*#`]', '', original)
    damaged_ratio = visible.count('\ufffd') / max(1, len(re.sub(r'\s', '', visible)))
    if damaged_ratio >= .25:
        # A missing PDF character map cannot supply meaningful word recall.
        # Preserve any surviving numbers and demand strong OCR confidence and
        # substantial recovered text instead. Keep the damaged layer for audit.
        accepted = (confidence >= .95 and len(text.strip()) >= max(20, len(visible.strip()) * .5)
                    and original_numbers <= recovered_numbers)
    elif len(original.strip()) >= 100:
        accepted = len(text) >= len(original) * .65 and recall >= .85 and original_numbers <= recovered_numbers
    else:
        accepted = len(text.strip()) > len(original.strip()) and confidence >= .9
    return {'accepted': accepted, 'word_recall': recall, 'mean_confidence': confidence,
            'damaged_text_ratio': damaged_ratio,
            'preserves_existing_numbers': original_numbers <= recovered_numbers}


def repair(task):
    record, corpus, layout, output, code_hash, ocr_hash = task
    import pymupdf
    source = layout / (record['id'] + '.json')
    destination = output / source.name
    source_hash = sha(source)
    if destination.exists():
        cached = json.loads(destination.read_text())
        if cached.get('layout_sha256') == source_hash and cached.get('repair_code_sha256') == code_hash and cached.get('ocr_binary_sha256') == ocr_hash:
            return {'id': record['id'], 'cached': True}
        raise ValueError('Existing OCR evidence differs; use a new output directory.')
    result = json.loads(source.read_text())
    if result['raw_sha256'] != record['raw_sha256'] or sha(corpus / record['raw_file']) != record['raw_sha256']:
        raise ValueError('Raw source changed.')
    process = subprocess.Popen([str(ROOT / 'target/ocr-apple-manual'), '--english'], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    try:
        with tempfile.TemporaryDirectory(prefix='osbox-manual-ocr-') as temporary, pymupdf.open(corpus / record['raw_file'], filetype='pdf') as document:
            for page in result['pages']:
                if not page['replacement_characters'] and not page['low_text']:
                    page['extraction_method'] = 'PDF layout text'
                    continue
                path = pathlib.Path(temporary) / 'page.png'
                document[page['page'] - 1].get_pixmap(matrix=pymupdf.Matrix(4, 4)).save(path)
                process.stdin.write(json.dumps({'path': str(path)}) + '\n')
                process.stdin.flush()
                with selectors.DefaultSelector() as selector:
                    selector.register(process.stdout, selectors.EVENT_READ)
                    if not selector.select(timeout=30):
                        process.kill()
                        raise TimeoutError('OCR timed out; original PDF text remains preserved.')
                response = json.loads(process.stdout.readline())
                if 'error' in response:
                    raise ValueError(response['error'])
                observations = response['observations']
                text = reading_order(observations)
                quality = transcription_quality(page['text'], text, observations)
                page['ocr_quality'] = quality
                if not quality['accepted']:
                    page.update(extraction_method='PDF layout text; OCR rejected', rejected_ocr_text=text)
                    continue
                page.update(original_layout_text=page['text'], text=text,
                            characters=len(text.strip()), low_text=len(text.strip()) < 40,
                            replacement_characters=text.count('\ufffd'), extraction_method='Apple Vision OCR',
                            ocr_observations=observations,
                            low_confidence_segments=sum(r['confidence'] < .8 for r in observations))
    finally:
        process.stdin.close()
        process.wait(timeout=10)
    result.update(layout_sha256=source_hash, repair_code_sha256=code_hash, ocr_binary_sha256=ocr_hash)
    result['limitations'].append('English OCR is machine transcription and may contain errors. Rejected OCR never replaces original text. Linked PDFs can be multilingual. Diagrams are not interpreted.')
    destination.write_text(json.dumps(result, indent=2, ensure_ascii=False) + '\n')
    return {'id': record['id'], 'ocr_pages': sum(p['extraction_method'] == 'Apple Vision OCR' for p in result['pages']),
            'remaining_low_text_pages': sum(p['low_text'] for p in result['pages'])}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--corpus', type=pathlib.Path, default=ROOT / 'target/apple-official-corpus')
    parser.add_argument('--layout', type=pathlib.Path, default=ROOT / 'target/apple-pdf-text')
    parser.add_argument('--output', type=pathlib.Path, default=ROOT / 'target/apple-pdf-text-ocr')
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    records = [json.loads(line) for line in (args.corpus / 'records.jsonl').read_text().splitlines()]
    tasks = [(r, args.corpus, args.layout, args.output, sha(pathlib.Path(__file__)), sha(ROOT / 'target/ocr-apple-manual'))
             for r in records if r.get('format') == 'pdf' and (args.layout / (r['id'] + '.json')).exists()]
    with concurrent.futures.ProcessPoolExecutor(max_workers=2) as pool:
        for result in pool.map(repair, tasks):
            print(json.dumps(result), flush=True)
