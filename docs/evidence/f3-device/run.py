import datetime,hashlib,json,pathlib,subprocess,sys,time
root=pathlib.Path.cwd(); out=pathlib.Path(__file__).parent
label,*argv=sys.argv[1:]
def git(*args): return subprocess.check_output(['git',*args],text=True).strip()
result={'command':argv,'source_commit':git('rev-parse','HEAD'),'source_clean_before':not git('status','--porcelain'),'started_utc':datetime.datetime.now(datetime.timezone.utc).isoformat(),'archive_sha256':hashlib.sha256(subprocess.check_output(['git','archive','HEAD'])).hexdigest()}
print(json.dumps(result),flush=True)
start=time.monotonic()
with (out/(label+'.txt')).open('w') as log:
    code=subprocess.run(argv,stdout=log,stderr=subprocess.STDOUT).returncode
result.update(exit_code=code,elapsed_seconds=time.monotonic()-start,source_clean_after=not git('status','--porcelain'),log_sha256=hashlib.sha256((out/(label+'.txt')).read_bytes()).hexdigest())
(out/(label+'.json')).write_text(json.dumps(result,indent=2)+'\n')
print(json.dumps(result),flush=True)
sys.exit(code)
