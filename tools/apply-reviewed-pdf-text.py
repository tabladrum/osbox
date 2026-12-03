"""Apply audited PDF transcriptions only to their exact original extraction."""
import argparse
import hashlib
import json
import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent


def apply_reviews(directory, corrections):
    records = json.loads(corrections.read_text())['documents']
    for record in records:
        path = directory / (record['id'] + '.json')
        original = path.read_bytes()
        checksum = hashlib.sha256(original).hexdigest()
        if checksum == record['after_receipt_sha256']:
            print(record['id'], 'review already applied')
            continue
        if checksum != record['before_receipt_sha256']:
            raise ValueError('Extraction changed; review again: ' + str(path))
        document = json.loads(original)
        if document['raw_sha256'] != record['raw_sha256'] or document['source'] != record['source']:
            raise ValueError('Original PDF does not match the reviewed source.')
        replacements = {p['page']: p for p in record['pages']}
        if not replacements.keys() <= {p['page'] for p in document['pages']}:
            raise ValueError('Review references a missing page.')
        document['pages'] = [replacements.get(p['page'], p) for p in document['pages']]
        document['manual_review'] = record['manual_review']
        revised = (json.dumps(document, ensure_ascii=False, indent=2) + '\n').encode()
        if hashlib.sha256(revised).hexdigest() != record['after_receipt_sha256']:
            raise ValueError('Reconstructed review differs from the audited receipt.')
        temporary = path.with_suffix('.review-tmp')
        temporary.write_bytes(revised)
        temporary.replace(path)
        print(record['id'], 'review applied')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--directory', type=pathlib.Path, default=ROOT / 'target/apple-pdf-text-ocr')
    parser.add_argument('--corrections', type=pathlib.Path,
                        default=ROOT / 'validation/official-training/pdf-transcription-corrections.json')
    args = parser.parse_args()
    apply_reviews(args.directory, args.corrections)
