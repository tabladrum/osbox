"""Use structured arguments for single commands; preserve arbitrary names."""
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
OUT = ROOT/'target/training-broad-literals'


def main():
    rng = random.Random(56)
    tokenizer = AutoTokenizer.from_pretrained(ROOT/'target/qwen3-base',local_files_only=True)
    prior = ROOT/'target/training-broad-search'
    groups = {key:[json.loads(s) for s in (prior/f'{key}.jsonl').read_text().splitlines()] for key in ['train','valid']}
    system = (ROOT/'training/planner-system.txt').read_text()
    directories = ['/Users/morgan','/Users/riley/Documents/Client Work','/private/tmp/work space',
                   '/Volumes/Archive/Projects','/Users/avery/Downloads','/private/var/folders/xy/example/T/fixture-a91/Work Area']
    histories = ['', 'User request: List PDF files recursively in my Downloads directory\nProposed summary: List PDF files in Downloads',
                 'Executed script: pwd\nObserved result: Exit status: 0\n/Users/morgan/Documents\n']
    def context(row):
        row['messages'][0]['content'] = system+'\nCurrent directory: '+rng.choice(directories)+'. PATH: /usr/bin:/bin:/usr/sbin:/sbin.\nPrior interaction (context only):\n'+rng.choice(histories)
        return row
    converted = 0
    for rows in groups.values():
        for row in rows:
            context(row)
            answer = json.loads(row['messages'][-1]['content'])
            script = answer.get('script','')
            try: parts = shlex.split(script)
            except ValueError: parts = []
            if parts and parts[0] in {'find','mdfind','cp','mv','ln','mkdir','touch','cut'} and not any(p in {'|','||','&&',';','&','>','>>','<','<<'} for p in parts):
                args=[]
                for part in parts:
                    args.append({'home':part[5:]} if part == '$HOME' or part.startswith('$HOME/') else part)
                answer={'action':'exec','argv':args,'summary':answer['summary']}
                row['messages'][-1]['content']=json.dumps(answer)
                converted+=1
    names=[a+"'"+b for a in ['O','D','L','Mc'] for b in ['Brennan','Reilly','Angelo','Estrada']]
    names += [a+"'s "+b for a in ['captain','visitor','student','author'] for b in ['notes','log','work','record']]
    names += [prefix+''.join(rng.choice('0123456789abcdef') for _ in range(8))
              for prefix in ['OSBoxNeedle','OSBox Case ','Record','ClientBatch','Project Key ','Draft-'] for _ in range(8)]
    examples=[]
    def add(request,args,summary):
        examples.append(context({'messages':[{'role':'system','content':''},{'role':'user','content':request},
                                            {'role':'assistant','content':json.dumps({'action':'exec','argv':args,'summary':summary})}]}))
    checks=0
    with tempfile.TemporaryDirectory(prefix='osbox-literal-recipes-') as directory:
        root=pathlib.Path(directory);(root/'source.txt').write_text('unchanged source\n')
        for name in names:
            q='kMDItemFSName == '+json.dumps('*'+name+'*')+'c && kMDItemContentTypeTree != "public.folder"'
            summary=f'Search Spotlight-indexed file names on this Mac for {name}. Unindexed or excluded locations are not covered.'
            add(f'Find files on macbook with name {name}',['mdfind',q],summary)
            add(f'Find files named {name} in Desktop',['find',{'home':'/Desktop'},'-type','f','-iname','*'+name+'*'],
                f'Search regular filenames containing {name} recursively in Desktop, regardless of file type.')
            destination=name+' copy.txt'
            subprocess.run(['/bin/cp','source.txt',destination],cwd=root,check=True)
            assert (root/destination).read_text()==(root/'source.txt').read_text()=='unchanged source\n'
            (root/destination).unlink();checks+=1
            add(f'Copy the file "source.txt" to "{destination}" in the current directory',['cp','source.txt',destination],f'Copy source.txt to {destination}.')
            filename=name+'.txt'
            q='kMDItemFSName == '+json.dumps(filename)+' && kMDItemContentTypeTree != "public.folder"'
            add(f'Find files exactly named {filename} on my Mac',['mdfind',q],f'Search Spotlight-indexed files for the exact filename {filename}; excluded or unindexed locations are not covered.')
    rng.shuffle(examples)
    groups['valid']+=examples[::10]
    additions=[r for i,r in enumerate(examples) if i%10]
    groups['train'] += [context(copy.deepcopy(r)) for r in additions for _ in range(3)]
    rng.shuffle(groups['train'])
    padding=(-len(groups['train']))%4;groups['train']+=groups['train'][:padding]
    for rows in groups.values():
        for row in rows:
            assert len(tokenizer.apply_chat_template(row['messages'],tokenize=True,return_dict=False))<=1024
    OUT.mkdir(parents=True,exist_ok=True)
    for key,rows in groups.items():
        (OUT/f'{key}.jsonl').write_text(''.join(json.dumps(r,ensure_ascii=False)+'\n' for r in rows))
    manifest={'train':len(groups['train']),'validation':len(groups['valid']),'converted_single_command_rows':converted,
              'new_unique_examples':len(examples),'distinct_new_names':len(names),'authored_literal_copy_checks':checks,
              'padding_rows':padding,'iterations_per_complete_epoch':len(groups['train'])//4,
              'sha256':{key:hashlib.sha256((OUT/f'{key}.jsonl').read_bytes()).hexdigest() for key in groups},
              'system_sha256':hashlib.sha256((ROOT/'training/planner-system.txt').read_bytes()).hexdigest(),
              'planner_protocol':'exec argv literal strings and explicit home objects; run script remains supported',
              'limitations':'Development corrections with inspected name/quoting failure families. Exact regression prompts excluded from new examples; names with fresh identifiers test value preservation.'}
    (OUT/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
    print(json.dumps(manifest),flush=True)


if __name__=='__main__':
    main()
