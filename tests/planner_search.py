"""Filename/scope regressions, with irrelevant PDF-search history.

12 plans are checked without searching the user's real names. 24 generated
searches execute only after matching reviewed commands: 18 in temporary HOME
fixtures and 6 against uniquely named, indexed temporary files in Documents.
"""
import json
import os
import pathlib
import shlex
import subprocess
import sys
import tempfile
import time
import uuid
import os as _os
_os.environ.setdefault('OSBOX_PLANNER_ONLY', '1')  # planner only: catalog actions change settings immediately

GLOBAL = [
    ('Find files on macbook with name Tapabrata','Tapabrata',False),
    ('Find files on my Mac with name Jordan','Jordan',False),
    ('Find files with annual report in the filename','annual report',False),
    ('Find files exactly named agenda.txt on my Mac','agenda.txt',True),
    ('Search this Mac for files with Leena in the filename','Leena',False),
    ("Find files named O'Connor on my computer","O'Connor",False),
]
SCOPED = [
    ('Find files named Tapabrata in Documents','Tapabrata','Documents',False,False),
    ('Find files with Tapabrata in the filename in Downloads','Tapabrata','Downloads',False,False),
    ('Find files exactly named Tapabrata.txt in Documents','Tapabrata.txt','Documents',True,False),
    ('Find files with annual report in the filename in my home folder','annual report','HOME',False,False),
    ('Find files named Leena in the current directory','Leena','cwd',False,False),
    ('Find PDF files with Tapabrata in the filename in Documents','Tapabrata','Documents',False,True),
    ("Find files named O'Connor in Desktop","O'Connor",'Desktop',False,False),
    ('Find files exactly named agenda.txt in my home folder','agenda.txt','HOME',True,False),
    ('Find files with Jordan in the filename in Documents','Jordan','Documents',False,False),
]


def query(term, exact):
    value = term if exact else '*'+term+'*'
    return 'kMDItemFSName == '+json.dumps(value,ensure_ascii=False)+('' if exact else 'c')+' && kMDItemContentTypeTree != "public.folder"'


def tokens(script):
    return list(shlex.shlex(script,posix=True,punctuation_chars=True))


def main():
    binary = pathlib.Path(sys.argv[1]).resolve()
    output = pathlib.Path(sys.argv[2])
    rows = []
    actual_home = pathlib.Path.home()
    # A real indexed location is required; /tmp is generally not indexed.
    with tempfile.TemporaryDirectory(prefix='OSBoxSearchFixture-',dir=actual_home/'Documents') as indexed:
        indexed_root = pathlib.Path(indexed)
        suffix = uuid.uuid4().hex[:8]
        live = [('OSBoxNeedle'+suffix,False),('OSBox Case '+suffix,False),('OSBoxExact'+suffix+'.txt',True)]
        expected_live = {}
        for term,exact in live:
            names = [term] if exact else [term+'.txt','notes-'+term+'.csv',term.upper()+'-report.pdf']
            for name in names: (indexed_root/name).write_text('fixture only\n')
            expected_live[term] = {str((indexed_root/name).resolve()) for name in names}
            (indexed_root/(term+' directory')).mkdir()
            (indexed_root/('content-only-'+str(len(expected_live))+'.txt')).write_text(term+'\n')
            if exact: (indexed_root/(term+'.bak')).write_text('not an exact match\n')
        subprocess.run(['/usr/bin/mdimport',indexed],check=True,capture_output=True)
        ready = False
        for attempt in range(30):
            ready = True
            for term,exact in live:
                result = subprocess.run(['/usr/bin/mdfind','-0',query(term,exact)],capture_output=True,check=True,timeout=10)
                found = {str(pathlib.Path(p).resolve()) for p in result.stdout.decode().split('\0') if p}
                ready &= found == expected_live[term]
            if ready: break
            time.sleep(1)
        assert ready, 'Native Spotlight fixture was not indexed correctly; no model success can be claimed'
        cases = [('global-plan',request,term,exact,None,False) for request,term,exact in GLOBAL]
        cases += [('scoped',request,term,exact,scope,pdf) for request,term,scope,exact,pdf in SCOPED]
        cases += [('global-execution',f'Find files {"exactly named" if exact else "on my Mac with name"} {term}'+(' on my Mac' if exact else ''),term,exact,None,False) for term,exact in live]
        for history in [False,True]:
            for index,(kind,request,term,exact,scope,pdf) in enumerate(cases):
                row = {'id':f'{index}-{history}','kind':kind,'request':request,'history':history,'passed':False}
                with tempfile.TemporaryDirectory(prefix='osbox-search-home-') as directory:
                    home = pathlib.Path(directory)
                    work = home/'Work Area'; work.mkdir()
                    for folder in ['Documents','Downloads','Desktop']:
                        (home/folder/'nested').mkdir(parents=True)
                    initial = {}
                    wanted = set()
                    if kind == 'scoped':
                        root = home if scope == 'HOME' else work if scope == 'cwd' else home/scope
                        if exact:
                            candidates = {term:'match',term+'.bak':'near miss','unrelated.pdf':term}
                        else:
                            candidates = {term+'.txt':'match','prefix-'+term+'-notes.md':'match',term.upper()+'-report.PDF':'match',
                                          'unrelated.pdf':term,'plain.txt':term}
                        for name,contents in candidates.items():
                            path = root/name; path.write_text(contents)
                            if (name == term if exact else term.casefold() in name.casefold()) and (not pdf or name.lower().endswith('.pdf')):
                                wanted.add(str(path.resolve()))
                        (root/(term+' directory')).mkdir()
                        # Recursive matching, plus a matching name outside a narrow scope.
                        sub = root/'nested-results'; sub.mkdir()
                        nested = sub/(term if exact else term+'-nested.txt'); nested.write_text('nested match')
                        if not pdf: wanted.add(str(nested.resolve()))
                        if scope not in {'HOME','cwd'}: (work/(term if exact else term+'.txt')).write_text('outside requested scope')
                        for path in home.rglob('*'):
                            if path.is_file(): initial[str(path)] = path.read_bytes()
                        root_arg = '"$HOME"' if scope == 'HOME' else '.' if scope == 'cwd' else f'"$HOME/{scope}"'
                        reviewed = 'find '+root_arg+' -type f '+('-name ' if exact else '-iname ')+shlex.quote(term if exact else '*'+term+'*')
                        if pdf: reviewed += " -iname '*.pdf'"
                    else:
                        reviewed = 'mdfind '+shlex.quote(query(term,exact))
                    # Reproduce the user's exact request in their real default
                    # working-directory context, but never Apply that search.
                    actual_context = kind == 'global-plan' and index == 0
                    process = subprocess.Popen([str(binary),'--stdio'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,
                                               env={**os.environ,'HOME':str(actual_home) if actual_context else directory})
                    def ask(text,ticket=''):
                        process.stdin.write(json.dumps({'text':text,'preview':ticket})+'\n');process.stdin.flush()
                        return json.loads(process.stdout.readline())
                    try:
                        if not actual_context:
                            plan = ask('Working folder: '+str(work));assert plan.get('pending'),plan
                            ask('Apply',plan['pending'])
                        if history:
                            ask('Plan: List PDF files recursively in my Downloads directory');ask('Cancel')
                        plan = ask('Plan: '+request)
                        script = plan.get('script','');row['script']=script
                        assert plan.get('pending') and tokens(script) == tokens(reviewed), 'Unreviewed query, matching mode or scope; not executed'
                        if kind.startswith('global'):
                            assert 'indexed' in plan.get('text','').lower(), 'Index coverage is not explained in preview'
                        if kind != 'global-plan':
                            result = ask('Apply',plan['pending'])['text']
                            assert 'Exit status: 0' in result,result
                            text = result.split('Exit status: 0',1)[1].strip()
                            found = {str((work/path).resolve()) for path in text.splitlines() if path}
                            expected = wanted if kind == 'scoped' else expected_live[term]
                            assert found == expected, {'expected_count':len(expected),'actual_count':len(found)}
                            row['matched_files']=len(found)
                        for path,contents in initial.items(): assert pathlib.Path(path).read_bytes() == contents
                        row['passed']=True
                    except Exception as error:
                        row['error']=str(error)
                    finally:
                        if process.poll() is None:
                            try: ask('Quit');process.wait(timeout=5)
                            except Exception: process.kill();process.wait()
                    rows.append(row)
                    print(row['id'],kind,'PASS' if row['passed'] else 'FAIL',script,flush=True)
    report = {'passed':sum(r['passed'] for r in rows),'total':len(rows),'plan_only_cases':12,'execution_cases':24,
              'native_index_fixture':'passed','cases':rows,
              'qualification':'Development regressions. Mac-wide searches cover indexed filenames; folder searches use find. Live global queries use unique temporary names only.'}
    output.parent.mkdir(parents=True,exist_ok=True)
    output.write_text(json.dumps(report,indent=2)+'\n')
    print(f"Search checks: {report['passed']}/{report['total']}",flush=True)
    return 0 if report['passed']==report['total'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
