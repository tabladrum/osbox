"""Teach name, extension, matching mode and search scope as distinct values."""
import copy
import hashlib
import json
import pathlib
import random
import shlex
import subprocess
import tempfile

from transformers import AutoTokenizer

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT/'target/training-broad-search'


def main():
    rng = random.Random(55)
    tokenizer = AutoTokenizer.from_pretrained(ROOT/'target/qwen3-base', local_files_only=True)
    prior = ROOT/'target/training-broad-arguments'
    previous = [json.loads(s) for s in (prior/'train.jsonl').read_text().splitlines()]
    valid = [json.loads(s) for s in (prior/'valid.jsonl').read_text().splitlines()]
    unique = list({r['messages'][1]['content']: r for r in previous}.values())
    rng.shuffle(unique)
    train = unique[:2000]
    rehearsal_count = len(train)
    system = (ROOT/'training/planner-system.txt').read_text()
    examples = []
    histories = ['', 'User request: List PDF files recursively in my Downloads directory\nProposed summary: List PDF files in Downloads',
                 'Executed script: pwd\nObserved result: Exit status: 0\n/Users/morgan/Documents\n',
                 'User request: Find files in Desktop modified within the last 7 days\nProposed summary: Find recently modified files']
    def add(request, script, summary):
        context = system+'\nCurrent directory: /Users/morgan/Documents. PATH: /usr/bin:/bin:/usr/sbin:/sbin.\nPrior interaction (context only):\n'+rng.choice(histories)
        subprocess.run(['/bin/zsh','-f','-n','-c',script],check=True,capture_output=True)
        examples.append({'messages':[{'role':'system','content':context},{'role':'user','content':request},
                                      {'role':'assistant','content':json.dumps({'action':'run','script':script,'summary':summary})}]})
    names = ['Mira','Devika','Haruto','Elena','Arjun','Sofia','Noah','Priya','budget notes','summer trip',
             'client ledger','design draft','A7201','Project-482','Renée',"O'Neill",'Quarterly Review','Résumé','project_2026','report 41']
    scopes = [('Documents','"$HOME/Documents"'),('Downloads','"$HOME/Downloads"'),('Desktop','"$HOME/Desktop"'),
              ('my home folder','"$HOME"'),('the current directory','.')]
    checks = 0
    with tempfile.TemporaryDirectory(prefix='osbox-search-recipes-') as folder:
        root = pathlib.Path(folder)
        for name in names:
            filename = name+'.txt'
            query = f'kMDItemFSName == "*{name}*"c && kMDItemContentTypeTree != "public.folder"'
            summary = f'Search Spotlight-indexed file names on this Mac for {name}. Unindexed or excluded locations are not covered.'
            for request in [f'Find files on macbook with name {name}', f'Find files on my Mac with name {name}',
                            f'Search this Mac for files with {name} in the filename', f'Find files named {name} on my computer',
                            f'Find files with {name} in the filename', f'Find files named {name}']:
                add(request, 'mdfind '+shlex.quote(query), summary)
            exact_query = f'kMDItemFSName == "{filename}" && kMDItemContentTypeTree != "public.folder"'
            for request in [f'Find files exactly named {filename} on my Mac',f'Search this Mac for the exact filename {filename}']:
                add(request,'mdfind '+shlex.quote(exact_query),f'Search Spotlight-indexed files for the exact filename {filename}; excluded or unindexed locations are not covered.')
            # Each recipe distinguishes basename from contents, folder names,
            # extension-only matches, nested paths and exact/substring matching.
            data = {'nested/'+filename:'match\n', 'prefix-'+name+'-notes.md':'match\n', name+' report.PDF':'match\n',
                    'unrelated.pdf':name+'\n', 'nearby.txt':name+'\n', 'file.'+name:'match\n'}
            (root/'nested').mkdir()
            (root/(name+' directory')).mkdir()
            for path,text in data.items(): (root/path).write_text(text)
            patterns = [(['-iname','*'+name+'*'], {p for p in data if name.casefold() in pathlib.Path(p).name.casefold()}),
                        (['-name',filename], {'nested/'+filename}),
                        (['-iname','*'+name+'*','-iname','*.pdf'], {name+' report.PDF'})]
            for arguments, expected in patterns:
                result = subprocess.run(['/usr/bin/find',str(root),'-type','f',*arguments,'-print0'],check=True,capture_output=True)
                actual = {str(pathlib.Path(p).relative_to(root)) for p in result.stdout.decode().split('\0') if p}
                assert actual == expected, (name,arguments,actual,expected)
                checks += 1
            for scope, path in scopes:
                contains = f'find {path} -type f -iname '+shlex.quote('*'+name+'*')
                for request in [f'Find files named {name} in {scope}', f'Find files with {name} in the filename in {scope}']:
                    add(request,contains,f'Search regular filenames containing {name} recursively in {scope}, regardless of file type.')
                add(f'Find files exactly named {filename} in {scope}',f'find {path} -type f -name '+shlex.quote(filename),
                    f'Search recursively in {scope} for the exact filename {filename}.')
                add(f'Find PDF files with {name} in the filename in {scope}',contains+" -iname '*.pdf'",
                    f'Search recursively in {scope} for PDF filenames containing {name}.')
            for path in data: (root/path).unlink()
            (root/'nested').rmdir(); (root/(name+' directory')).rmdir()
    rng.shuffle(examples)
    # The reported person's name and all regression requests are absent here.
    assert all('tapabrata' not in r['messages'][1]['content'].casefold() for r in examples)
    valid += examples[::10]
    additions = [r for i,r in enumerate(examples) if i % 10]
    train += [copy.deepcopy(r) for r in additions for _ in range(3)]
    rng.shuffle(train)
    padding = (-len(train))%4; train += train[:padding]
    for row in train+valid:
        assert len(tokenizer.apply_chat_template(row['messages'],tokenize=True,return_dict=False)) <= 1024
    OUT.mkdir(parents=True,exist_ok=True)
    for name,rows in [('train',train),('valid',valid)]:
        (OUT/f'{name}.jsonl').write_text(''.join(json.dumps(r,ensure_ascii=False)+'\n' for r in rows))
    manifest = {'train':len(train),'validation':len(valid),'new_unique_examples':len(examples),
                'rehearsal_unique_requests':rehearsal_count,'correction_weight':3,'authored_find_execution_checks':checks,
                'padding_rows':padding,'iterations_per_complete_epoch':len(train)//4,
                'sha256':{name:hashlib.sha256((OUT/f'{name}.jsonl').read_bytes()).hexdigest() for name in ['train','valid']},
                'sources':['/usr/share/man/man1/find.1','/usr/share/man/man1/mdfind.1',
                           'https://developer.apple.com/library/archive/documentation/Carbon/Conceptual/SpotlightQuery/Concepts/QueryFormat.html'],
                'limitations':'Development corrections; similar templates share partitions. Mac-wide search uses Spotlight indexed filenames, not an exhaustive filesystem scan. Native mdfind uses suffix c rather than archived predicate-style [c].'}
    (OUT/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
    print(json.dumps(manifest),flush=True)


if __name__ == '__main__':
    main()
