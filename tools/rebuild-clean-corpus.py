"""Re-extract the immutable cached snapshot and add missing native dictionaries.

Writes a separate developer corpus. Never runs documentation examples or changes
the released model, previous corpus, or application bundle.
"""
import collections
import hashlib
import importlib.util
import json
import pathlib
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
SOURCE = ROOT/'target/macos-corpus'
DEST = ROOT/'target/macos-corpus-clean'
spec = importlib.util.spec_from_file_location('collector', ROOT/'tools/collect-macos-corpus.py')
collector = importlib.util.module_from_spec(spec)
spec.loader.exec_module(collector)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def main():
    original = json.loads((SOURCE/'manifest.json').read_text())
    (DEST/'documents').mkdir(parents=True, exist_ok=True)
    collector.OUT = DEST
    collector.DOCS = DEST/'documents'
    records, failures, changes = [], [], []
    for old in original['records']:
        try:
            old_text = (SOURCE/old['file']).read_bytes()
            assert sha(old_text) == old['text_sha256'], 'Previous source hash changed'
            if old['category'] == 'apple-guide':
                raw = (SOURCE/'web-raw'/(sha(old['source'].encode())+'.html')).read_bytes()
                assert sha(raw) == old['raw_sha256'], 'Raw cached page hash changed'
                parser = collector.DocumentHTML()
                parser.feed(raw.decode('utf8', 'replace'))
                text = parser.text()
                if len(text) < 100:
                    raise ValueError('No substantive article content after extraction')
                eligible = parser.selected_scope != 'fallback'
                record = collector.save_document(old['source'], old['category'], text, raw,
                    {'extraction_scope':parser.selected_scope, 'training_eligible':eligible,
                     'previous_text_sha256':old['text_sha256'], 'previous_characters':len(old_text.decode())})
                if not eligible:
                    record['exclusion_reason'] = 'No explicit article/content boundary; requires review'
                changes.append({'source':old['source'],'before':len(old_text.decode()),
                                'after':len(text)+1,'scope':parser.selected_scope,'eligible':eligible})
            else:
                (DEST/old['file']).write_bytes(old_text)
                record = {k:v for k,v in old.items() if k != 'duplicate_of'}
                record['training_eligible'] = True
            records.append(record)
        except Exception as error:
            failures.append({'source':old['source'],'error':str(error)})
    known = {r['source'] for r in records}
    new_dictionaries = []
    for directory in ['/System/Library/ScriptingAdditions','/System/Library/ScriptingDefinitions',
                      '/System/Library/Frameworks','/System/Library/PrivateFrameworks']:
        for path in sorted(pathlib.Path(directory).rglob('*.sdef')):
            if str(path) in known:
                continue
            try:
                raw = path.read_bytes()
                record = collector.save_document(str(path),'native-scripting-dictionary',raw.decode('utf8'),raw,
                                                 {'training_eligible':True,'newly_collected':True})
                records.append(record);known.add(str(path));new_dictionaries.append(str(path))
            except Exception as error:
                failures.append({'source':str(path),'error':str(error)})
    seen = {}
    for record in records:
        digest = record['text_sha256']
        if digest in seen:
            record['duplicate_of'] = seen[digest]
        else:
            seen[digest] = record['id']
    unique = [r for r in records if 'duplicate_of' not in r]
    eligible = [r for r in unique if r['training_eligible']]
    manifest = {'platform':original['platform'],'created_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),
                'parent_manifest_sha256':sha((SOURCE/'manifest.json').read_bytes()),
                'extractor_sha256':sha((ROOT/'tools/collect-macos-corpus.py').read_bytes()),
                'records':records,'failures':failures,'unique_documents':len(unique),
                'training_eligible_unique_documents':len(eligible),'new_dictionaries':new_dictionaries,
                'extraction_scope_counts':dict(collections.Counter(r['extraction_scope'] for r in records if 'extraction_scope' in r)),
                'web_characters_before':sum(c['before'] for c in changes),
                'web_characters_after':sum(c['after'] for c in changes),
                'limitations':['Reuses the collected web snapshot; does not claim current or exhaustive Apple coverage.',
                               'Fallback extraction is excluded from training pending review; excluded pages and failures are explicit.',
                               'Raw documents remain developer-only and are not packaged into the app.',
                               'Cleaner source text does not itself demonstrate learned capability.']}
    (DEST/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
    evidence = ROOT/'validation/general-rebuild'; evidence.mkdir(parents=True,exist_ok=True)
    (evidence/'extraction-audit.json').write_text(json.dumps({'summary':{k:v for k,v in manifest.items() if k!='records'},'pages':changes},indent=2)+'\n')
    print(json.dumps({k:v for k,v in manifest.items() if k not in {'records','limitations'}},indent=2),flush=True)
    if failures:
        raise SystemExit('Extraction failures require review; no training started')


if __name__ == '__main__':
    main()
