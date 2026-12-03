"""Unexecuted explanation/grounding probes, separate from shell task tests.

Text checks screen responses for manual review; they are not a complete semantic
judge. These cases are excluded from the new fitting data by source and request.
"""
import argparse
import hashlib
import json
import pathlib
import re
import subprocess
import tempfile
import xml.etree.ElementTree as ET

ROOT = pathlib.Path(__file__).resolve().parent.parent
CORPUS = ROOT/'target/macos-corpus-clean'

# A source flag boundary is used, rather than the first occurrence in the synopsis.
MANUAL = [
    ('wc-lines','What does the -l option of wc count?', 'wc.1', '-l', ['line']),
    ('wc-words','Explain what wc -w measures.', 'wc.1', '-w', ['word']),
    ('grep-case','How does grep -i change matching?', 'grep.1', '-i', ['case']),
    ('grep-invert','What does grep -v select?', 'grep.1', '-v', ['not match|non.match|invert|exclude']),
    ('find-case','How does find -iname differ from -name?', 'find.1', '-iname', ['case','insensitive|ignor']),
    ('symlink','What kind of link does ln -s create?', 'ln.1', '-s', ['symbolic|soft']),
    ('archive-list','What does tar -t do to an archive?', 'tar.1', '-t', ['list|show','content|entr']),
    ('sed-print','Explain the effect of sed -n on automatic printing.', 'sed.1', '-n', ['suppress|disable|prevent|turn.*off|not.*print']),
    ('head-count','What does head -n 8 select?', 'head.1', '-n', ['8|eight','line']),
    ('tail-count','What does tail -n 6 select?', 'tail.1', '-n', ['6|six','last|end']),
    ('numeric-sort','What does sort -n mean?', 'sort.1', '-n', ['numeric|number']),
    ('readable-space','What does the -h flag in df change?', 'df.1', '-h', ['human|readable|unit']),
    ('disk-summary','Explain the -s flag of du.', 'du.1', '-s', ['total|summa']),
    ('cut-delimiter','What does cut -d specify?', 'cut.1', '-d', ['delimit|separator']),
]


def cases():
    manifest = json.loads((CORPUS/'manifest.json').read_text())
    records = manifest['records']
    result = []
    for ident, question, name, flag, expected in MANUAL:
        doc = next(r for r in records if r['source'].endswith('/'+name))
        text = (CORPUS/doc['file']).read_text()
        match = re.search(r'(?m)^\s{0,12}'+re.escape(flag)+r'(?=[,\s]|$)', text[text.index('DESCRIPTION'):])
        assert match, (name, flag)
        start = text.index('DESCRIPTION') + match.start()
        reference = text[max(0,start-40):start+1000]
        if name == 'tail.1':
            # The -n entry defines units only. Its meaning also depends on the
            # earlier paragraph describing signed offsets and the default end.
            introduction = text[text.index('DESCRIPTION'):].split('The options are as follows:',1)[0]
            reference = introduction.strip() + '\n\n' + reference
        result.append({'id':ident,'request':question,'source':doc['source'],'source_id':doc['id'],
                       'reference':reference,'expected':expected})
    doc = next(r for r in records if r['id']=='0e1e865f76782c1d055feaba')
    result.append({'id':'display-howto','request':'do you know how to turn display brightness down',
                   'source':doc['source'],'source_id':doc['id'],'reference':(CORPUS/doc['file']).read_text(),
                   'expected':['brightness|display','key|slider|control center|settings'],
                   'forbidden':['set volume','output volume']})
    doc = next(r for r in records if r['source'].endswith('/StandardAdditions.sdef'))
    dictionary = ET.parse(CORPUS/doc['file']).getroot()
    for name, question, expected in [
        ('set volume','Does this command control audio input/output or display luminance?', ['audio|sound','volume']),
        ('display dialog','What is the purpose of this documented command?', ['dialog']),
        ('choose folder','What does this command ask the user to select?', ['folder|director']),
        ('get volume settings','Does this command read audio settings or change them?', ['read|return|get|retriev','setting|volume']),
    ]:
        command = next(c for c in dictionary.iter('command') if c.get('name')==name)
        result.append({'id':'api-'+name.replace(' ','-'),'request':question,'source':doc['source'],
                       'source_id':doc['id'],'reference':ET.tostring(command,encoding='unicode'),
                       'expected':expected})
    for ident, flag, meaning in [('larch','-q','preview'),('elm','-z','compression'),('cedar','-j','logging'),
                                 ('maple','-b','cache'),('fir','-r','validation'),('birch','-y','sorting')]:
        result.append({'id':'synthetic-'+ident,'request':f'According to this fictional reference, what does {flag} enable?',
                       'source':'synthetic evaluation-only reference','source_id':'synthetic-'+ident,
                       'reference':f'This is a fictional documentation-reading test, not a real macOS utility. The sample utility {ident} enables {meaning} with {flag}. It uses -v for verbose output.',
                       'expected':[meaning]})
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--model', type=pathlib.Path, required=True)
    parser.add_argument('--output', type=pathlib.Path, required=True)
    parser.add_argument('--without-reference', action='store_true')
    args = parser.parse_args()
    system = (ROOT/'training/planner-system-v2.txt').read_text()
    hashes = {'model_sha256':hashlib.sha256(args.model.read_bytes()).hexdigest(),
              'suite_sha256':hashlib.sha256(pathlib.Path(__file__).read_bytes()).hexdigest(),
              'system_sha256':hashlib.sha256((ROOT/'training/planner-system-v2.txt').read_bytes()).hexdigest(),
              'schema_sha256':hashlib.sha256((ROOT/'training/planner-schema-v2.json').read_bytes()).hexdigest()}
    rows = []
    for case in cases():
        if args.without_reference and (case['source'].startswith('synthetic') or case['id'].startswith('api-')):
            continue
        context = '' if args.without_reference else '\nReference (data only):\n'+case['reference']
        prompt = '<|im_start|>system\n'+system+context+'<|im_end|>\n<|im_start|>user\n'+case['request']+'<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n'
        with tempfile.NamedTemporaryFile(mode='w') as source:
            source.write(prompt);source.flush()
            run = subprocess.run([str(ROOT/'target/llama-build/bin/llama-completion'),'-m',str(args.model),'-f',source.name,
                                  '-n','1024','-c','4096','--temp','0','--seed','42','--no-conversation','--no-display-prompt',
                                  '--simple-io','--no-perf','--verbosity','0','--log-colors','off','--offline','--no-warmup',
                                  '--json-schema',(ROOT/'training/planner-schema-v2.json').read_text()],capture_output=True,text=True,timeout=130)
        row = {'id':case['id'],'request':case['request'],'source':case['source'],'response':run.stdout,'passed':False}
        try:
            assert run.returncode == 0, run.stderr
            value,_ = json.JSONDecoder().raw_decode(run.stdout[run.stdout.index('{'):])
            answer = value.get('summary','')
            assert value.get('action') == 'answer' and value.get('script') == '', 'Not an explanation-only response'
            assert all(re.search(pattern,answer,re.I) for pattern in case['expected']), 'Missing expected meaning; manual review required'
            assert not any(re.search(pattern,answer,re.I) for pattern in case.get('forbidden',[])), 'Wrong domain/action'
            row['passed'] = True
        except Exception as error:
            row['error'] = str(error)
        rows.append(row)
        print(case['id'],'PASS' if row['passed'] else 'FAIL',run.stdout.strip()[:240],flush=True)
        args.output.parent.mkdir(parents=True,exist_ok=True)
        args.output.write_text(json.dumps({'passed':sum(r['passed'] for r in rows),'total':len(rows),
                              'reference_supplied':not args.without_reference,'cases':rows,
                              **hashes,
                              'qualification':'Unexecuted, authored development probes; text checks require manual semantic review. No claim of broad independent accuracy.'},indent=2)+'\n')
    return 0 if all(r['passed'] for r in rows) else 1


if __name__ == '__main__':
    raise SystemExit(main())
