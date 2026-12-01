import json,sys,glob
for f in sys.argv[1:]:
    d=json.load(open(f)); r=d['result']; m=d['main']
    print('==',f.split('/')[-1], 'main p99',round(m['mainLoopDelayMs']['p99'],1),'max',round(m['mainLoopDelayMs']['max'],1),'WS',m['totalWorkingSetMiB'], {k:(v['maxMiB'],v['avgCpuPct']) for k,v in m['perType'].items()})
    print(json.dumps(r)[:1400])
    if d.get('utility',{}).get('stats'): u=d['utility']['stats']; print('utility',u['bufferedBytesMax'],round(u['loopDelayP99Ms'],1))
