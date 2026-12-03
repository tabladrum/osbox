"""Recover PDF reading order with layout analysis; preserve page-level caveats."""
import argparse
import concurrent.futures
import hashlib
import importlib.metadata
import json
import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def extract(task):
    corpus, output, record, extractor_hash = task
    import pymupdf
    destination = output / (record['id'] + '.json')
    version = importlib.metadata.version('pymupdf')
    if destination.exists():
        cached = json.loads(destination.read_text())
        if cached.get('raw_sha256') == record['raw_sha256'] and cached.get('extractor_sha256') == extractor_hash and cached.get('pymupdf_version') == version:
            return {'id': record['id'], 'cached': True, 'pages': len(cached.get('pages', []))}
        raise ValueError('Preserve existing extraction: raw input, extractor or dependency changed')
    raw = corpus / record['raw_file']
    if digest(raw) != record['raw_sha256']:
        raise ValueError('PDF raw hash mismatch')
    with pymupdf.open(raw, filetype='pdf') as document:
        values = document.to_markdown(page_chunks=True, show_progress=False)
        pages = []
        for index, value in enumerate(values):
            text = value['text']
            pages.append({'page': index + 1, 'text': text,
                          'characters': len(text.strip()), 'replacement_characters': text.count('\ufffd'),
                          'raster_images': len(document[index].get_images()),
                          'page_boxes': value.get('page_boxes', []),
                          'low_text': len(text.strip()) < 40})
        result = {'id': record['id'], 'source': record['source'], 'raw_sha256': record['raw_sha256'],
                  'extractor_sha256': extractor_hash, 'pymupdf_version': version,
                  'metadata': document.metadata, 'pages': pages,
                  'limitations': ['Layout-assisted text extraction; not a vision understanding model.',
                                  'Diagrams, drawings and reading order may require consulting the original PDF.',
                                  'Replacement characters and low-text pages are explicitly counted, not silently repaired.']}
        destination.write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n')
        return {'id': record['id'], 'pages': len(pages), 'low_text_pages': sum(p['low_text'] for p in pages),
                'replacement_characters': sum(p['replacement_characters'] for p in pages)}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--corpus', type=pathlib.Path, default=ROOT / 'target/apple-official-corpus')
    parser.add_argument('--output', type=pathlib.Path, default=ROOT / 'target/apple-pdf-text')
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    records = [json.loads(line) for line in (args.corpus / 'records.jsonl').read_text().splitlines()]
    tasks = [(args.corpus, args.output, row, digest(pathlib.Path(__file__))) for row in records if row.get('format') == 'pdf']
    # PDF libraries should not share documents across threads.
    with concurrent.futures.ProcessPoolExecutor(max_workers=2) as pool:
        for result in pool.map(extract, tasks):
            print(json.dumps(result), flush=True)
