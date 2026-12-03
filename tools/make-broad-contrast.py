"""Contrastive planning corrections; exact benchmark requests stay excluded."""
import hashlib
import importlib.util
import json
import pathlib
import random
import shlex
import subprocess

from transformers import AutoTokenizer

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / 'target/training-broad-contrast'


def main():
    tokenizer = AutoTokenizer.from_pretrained(ROOT/'target/qwen3-base',local_files_only=True)
    system = (ROOT/'training/planner-system.txt').read_text().strip()
    prior = ROOT/'target/training-broad-actions'
    train = [json.loads(s) for s in (prior/'train.jsonl').read_text().splitlines()]
    valid = [json.loads(s) for s in (prior/'valid.jsonl').read_text().splitlines()]
    examples = []
    def add(request,script):
        subprocess.run(['/bin/zsh','-f','-n','-c',script],check=True,capture_output=True)
        row={'messages':[{'role':'system','content':system},{'role':'user','content':request},
                         {'role':'assistant','content':json.dumps({'action':'run','script':script,'summary':request})}]}
        assert len(tokenizer.apply_chat_template(row['messages'],tokenize=True,return_dict=False))<=1024
        examples.append(row)
    sources = [f'{a} {b}.txt' for a in ['amber','silver','winter','summer'] for b in ['ledger','notes','list','journal','records']]
    destinations = ['archived notes.txt','saved log.txt','new ledger.txt','copied record.txt',
                    'older file.txt','updated draft.txt','revised text.txt','final revision.txt']
    for source in sources:
        q=shlex.quote(source)
        for target in destinations:
            for request in [f'Copy {source} to a file named {target}', f'Make a copy of {source} called {target}']:
                add(request,f'cp {q} {shlex.quote(target)}')
        for request in [f'Sort {source} in reverse order', f'Print the lines of {source} in descending order',
                        f'Show a reverse-sorted version of {source}', f'List {source} sorted from last to first']:
            add(request,f'sort -r {q}')
        for request in [f'Print the distinct lines of {source} in sorted order', f'Show sorted unique lines from {source}',
                        f'Sort and deduplicate {source}, printing the result', f'Display unique lines of {source} alphabetically']:
            add(request,f'sort -u {q}')
        add(f'Sort {source} normally and print the result',f'sort {q}')
        add(f'Sort the lines in {source}, remove duplicates, and save them to unique lines.txt',f"sort -u {q} > 'unique lines.txt'")
    word_lists = [('four','five','six'),('one','seven','nine'),('two','eight','ten'),('three','eleven','twelve'),
                  ('alpha','delta','omega'),('pear','plum','grape'),('large','tiny','medium'),('paper','pen','ink'),
                  ('lake','river','ocean'),('gold','silver','copper'),('east','north','west'),('cat','fox','dog'),
                  ('first','fourth','second'),('orange','pink','white'),('morning','noon','night'),('tea','water','juice')]
    for values in word_lists:
        words=', '.join(values[:-1])+', and '+values[-1]
        script='for word in '+' '.join(shlex.quote(w) for w in values)+'; do echo "$word"; done'
        # Verify values and ordering, including number words, stay literal.
        result=subprocess.run(['/bin/zsh','-f','-c',script],text=True,capture_output=True,check=True)
        assert result.stdout==''.join(w+'\n' for w in values)
        for request in [f'Print {words} on separate lines using a shell for loop',
                        f'Use a shell for loop to print the words {words}',
                        f'Loop through the words {words}, displaying one word per line',
                        f'Output the literal words {words} with a for loop',
                        f'Print {words} each on its own line with a for loop',
                        f'Write a for loop that outputs {words} in that order']:
            add(request,script)
    spec=importlib.util.spec_from_file_location('benchmark',ROOT/'tests/broad_tasks.py')
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    excluded={case[1].casefold() for case in module.CASES}
    seen={r['messages'][1]['content'].casefold() for r in train+valid}
    new=[]
    for row in examples:
        request=row['messages'][1]['content'].casefold()
        if request not in excluded and request not in seen:
            new.append(row);seen.add(request)
    random.Random(52).shuffle(new)
    held=new[::10]; additions=[r for i,r in enumerate(new) if i%10]
    train+=additions*3
    valid+=held
    random.Random(52).shuffle(train)
    padding=(-len(train))%4
    train+=train[:padding]
    OUT.mkdir(parents=True,exist_ok=True)
    for name,rows in [('train',train),('valid',valid)]:
        (OUT/f'{name}.jsonl').write_text(''.join(json.dumps(r,ensure_ascii=False)+'\n' for r in rows))
    manifest={'train':len(train),'validation':len(valid),'new_unique_examples':len(new),'correction_weight':3,
              'literal_loop_execution_checks':len(word_lists),'padding_rows':padding,'iterations_per_complete_epoch':len(train)//4,
              'sha256':{name:hashlib.sha256((OUT/f'{name}.jsonl').read_bytes()).hexdigest() for name in ['train','valid']},
              'limitations':'Corrections target observed failure families. Exact benchmark prompts excluded; this remains development regression work, not independent evaluation.'}
    (OUT/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
    print(json.dumps(manifest),flush=True)


if __name__=='__main__':
    main()
