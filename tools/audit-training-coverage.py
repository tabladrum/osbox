"""Audit existing training artifacts and provenance without changing them."""
import hashlib
import json
import pathlib
import re
import xml.etree.ElementTree as ET

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / 'validation/training-root-cause'


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    provenance = json.loads((ROOT/'target/planner-trained-provenance.json').read_text())
    manifest = json.loads((ROOT/'target/macos-corpus/manifest.json').read_text())
    coverage = json.loads((ROOT/'target/training-broad-docs/coverage.json').read_text())
    docs = [json.loads(s)['text'] for s in (ROOT/'target/training-broad-docs/train.jsonl').read_text().splitlines()]
    guide = next(r for r in manifest['records'] if r['id']=='0e1e865f76782c1d055feaba')
    path = ROOT/'target/macos-corpus'/guide['file']
    text = path.read_text()
    start = text.index('Adjust brightness and volume on your Mac\n')
    end = text.index('Want to learn more?', start)
    guide_rows = [{'line':i, 'characters':len(t),
                   'contains_decrease_instruction':'Press the decrease brightness key to dim the display.' in t}
                  for i,t in enumerate(docs,1) if 'Source: '+guide['source']+'\n' in t]
    stages = []
    names = [('docs','docs'),('align','actions'),('contrast','contrast'),('context','context'),
             ('arguments','arguments'),('search','search'),('literals','literals')]
    for stage, directory in names:
        recorded = next(r for r in provenance['training']['stages'] if r.get('stage')=='broad-'+stage)
        dataset = ROOT/f'target/training-broad-{directory}'
        counts = {}
        for split in ['train','valid']:
            source = dataset/(split+'.jsonl')
            rows = [json.loads(s) for s in source.read_text().splitlines()]
            info = {'rows':len(rows), 'sha256':digest(source),
                    'matches_export_provenance':digest(source)==recorded['corpus']['sha256'][split]}
            if stage=='docs':
                info['rows_mentioning_brightness'] = sum('brightness' in r['text'].lower() for r in rows)
                info['rows_with_exact_decrease_instruction'] = sum('Press the decrease brightness key to dim the display.' in r['text'] for r in rows)
            else:
                users = [r['messages'][-2]['content'] for r in rows]
                answers = [r['messages'][-1]['content'] for r in rows]
                info.update(brightness_user_rows=sum('brightness' in t.lower() for t in users),
                            brightness_answer_rows=sum('brightness' in t.lower() for t in answers),
                            display_bright_dim_user_rows=sum(bool(re.search(r'\b(display|screen|monitor)\b',t,re.I) and re.search(r'\b(bright\w*|dim\w*)\b',t,re.I)) for t in users),
                            volume_set_answer_rows=sum('set volume output' in t.lower() for t in answers))
            counts[split] = info
        status = json.loads((ROOT/f'target/broad-training-run/{stage}-status.json').read_text())
        stages.append({'stage':stage,'selected_iterations':recorded['iterations'],
                       'completed_run_iterations':recorded.get('completed_run_iterations'),
                       'mask_prompt':status['config']['mask_prompt'],'corpus':counts})
    sdef = pathlib.Path('/System/Library/ScriptingAdditions/StandardAdditions.osax/Contents/Resources/StandardAdditions.sdef')
    dictionary = ET.parse(sdef).getroot()
    volume = next(c for c in dictionary.iter('command') if c.get('name')=='set volume')
    report = {
        'scope':'Artifact/data audit. Existing checkpoints only; no model training, settings changes or generated command execution.',
        'released_model_sha256':provenance['sha256'],
        'source_manifest_matches_provenance':digest(ROOT/'target/macos-corpus/manifest.json')==stages_source_hash(provenance),
        'brightness_guide':{
            'source':guide['source'],'local_path':str(path.relative_to(ROOT)),
            'sha256':digest(path),'matches_source_manifest':digest(path)==guide['text_sha256'],
            'coverage_record':next(r for r in coverage if r['source_id']==guide['id']),
            'total_characters':len(text),'characters_before_main_article':start,
            'main_instruction_span_characters':end-start,
            'fraction_before_main_article':start/len(text),'training_rows':guide_rows,
            'interpretation':'Correct decrease instructions exist in one raw-text training row. The pre-article span is site/header/navigation content, not the article instructions.'},
        'stage_data':stages,
        'standard_additions':{
            'path':str(sdef),'sha256':digest(sdef),
            'present_in_collected_manifest':any(r['source']==str(sdef) for r in manifest['records']),
            'set_volume_description':volume.get('description'),
            'parameters':[p.get('name') for p in volume.findall('parameter')],
            'brightness_named_terms':[e.get('name') for e in dictionary.iter() if 'brightness' in e.get('name','').lower()],
            'collector_roots':['/System/Applications','/System/Library/CoreServices','/System/Library/Frameworks/AppleScriptKit.framework','/Applications/Safari.app']},
        'limitations':[
            'Dataset inclusion and hashes verify supplied training artifacts; they do not prove retained knowledge.',
            'Zero keyword-matching task rows is a measured coverage gap, not a claim that every related linguistic concept was absent.',
            'Counts do not equal exact per-row optimizer exposures, especially for the selected partial final epoch.',
            'Checkpoint probes use one request under three prompt conditions, not an independent broad accuracy benchmark.',
            'These observations do not establish a unique causal share for boilerplate, missing API dictionaries, fine-tuning schedule, model capacity or quantization.']}
    (OUT/'coverage-audit.json').write_text(json.dumps(report,indent=2)+'\n')
    assert report['source_manifest_matches_provenance']
    assert all(split['matches_export_provenance'] for stage in stages for split in stage['corpus'].values())
    print(json.dumps({'guide_hash_matches':report['brightness_guide']['matches_source_manifest'],
                      'guide_training_rows':guide_rows,'all_dataset_hashes_match':True,
                      'standard_additions_collected':report['standard_additions']['present_in_collected_manifest']},indent=2))


def stages_source_hash(provenance):
    return next(r['corpus']['source_manifest_sha256'] for r in provenance['training']['stages'] if r.get('stage')=='broad-docs')


if __name__ == '__main__':
    main()
