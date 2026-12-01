"""Median over repetitions of results/electron-<variant>-<scenario>-rN.json; prints markdown rows."""
import json, glob, statistics as st, re, collections
files = collections.defaultdict(list)
for f in glob.glob('results/electron-*-r[0-9].json'):
    m = re.match(r'results/electron-(A|B|Blead)-(S\d)(-300MB)?-r\d\.json', f)
    files[(m[1], m[2] + (m[3] or ''))].append(json.load(open(f)))
med = lambda xs: round(st.median(xs), 1)
def g(d, *path):
    for p in path:
        d = d[p] if isinstance(d, (dict, list)) and (not isinstance(d, dict) or p in d) else None
        if d is None: return None
    return d
def m(runs, *path):
    v = [g(r, *path) for r in runs]; v = [x for x in v if isinstance(x, (int, float))]
    return med(v) if v else 'n/a'
for (v, sc), runs in sorted(files.items(), key=lambda k: (k[0][1], k[0][0])):
    print(f'### {v} {sc} (n={len(runs)})')
    print('main loop p99/max ms:', m(runs,'main','mainLoopDelayMs','p99'), m(runs,'main','mainLoopDelayMs','max'),
          '| total WS max MiB:', m(runs,'main','totalWorkingSetMiB','max'), 'end', m(runs,'main','totalWorkingSetMiB','end'),
          '| idle WS:', m(runs,'idleBaseline','totalWorkingSetMiB','end'))
    for ty in ('Browser','Tab','Utility','GPU'):
        print(f'  {ty}: idle {m(runs,"idleBaseline","perType",ty,"endMiB")} max {m(runs,"main","perType",ty,"maxMiB")} MiB, cpu {m(runs,"main","perType",ty,"avgCpuPct")} % (idle {m(runs,"idleBaseline","perType",ty,"avgCpuPct")})')
    if runs[0].get('utility',{}).get('stats'):
        print('  utility loop p99', m(runs,'utility','stats','loopDelayP99Ms'), 'buffered max B', m(runs,'utility','stats','bufferedBytesMax'))
    R = [r['result'] for r in runs]
    if sc.startswith('S1'):
        for i in range(2):
            print('  items', R[0]['runs'][i]['items'], 'bytes', R[0]['runs'][i]['snapshotBytes'], 'first window ms', med([r['runs'][i]['firstWindowPaintMs'] for r in R]),
                  'longtask max', med([r['runs'][i]['longTasks']['maxMs'] for r in R]), '>100:', max(r['runs'][i]['longTasks']['over100'] for r in R), 'fps', med([r['runs'][i]['fps'] for r in R]))
    elif sc.startswith('S2'):
        print('  recv p50/p95', m(R,'hostToRecvMs','p50'), m(R,'hostToRecvMs','p95'), '| paint p50/p95/max', m(R,'hostToPaintMs','p50'), m(R,'hostToPaintMs','p95'), m(R,'hostToPaintMs','max'),
              '| fps', m(R,'fps'), 'frames>33ms', m(R,'framesOver33ms'), 'longtask max', m(R,'longTasks','maxMs'), '| input p95/max', m(R,'inputLatencyMs','p95'), m(R,'inputLatencyMs','max'))
    elif sc.startswith('S3'):
        for i in range(4):
            print('  ', R[0]['runs'][i]['label'], 'median ms', med([r['runs'][i]['medianMs'] for r in R]), 'longtask max', med([r['runs'][i]['longTasks']['maxMs'] for r in R]), 'input max', med([r['runs'][i]['inputLatencyMs']['max'] for r in R]), 'fps', med([r['runs'][i]['fps'] for r in R]))
        print('   ref JSON.parse 20MB ms', m(R,'referenceMainThreadJsonParse20MBMs'))
    elif sc.startswith('S4'):
        print('  duration ms', m(R,'durationMs'), 'input p50/p95/max', m(R,'inputLatencyMs','p50'), m(R,'inputLatencyMs','p95'), m(R,'inputLatencyMs','max'), 'longtask max', m(R,'longTasks','maxMs'), 'fps', m(R,'fps'))
    elif sc.startswith('S5'):
        print('  ok', [r['ok'] for r in R], 'received', [r['received'] for r in R], 'dup', [r['duplicates'] for r in R], 'gaps', [r['gaps'] for r in R], 'reconnects', [r['reconnects'] for r in R])
    elif sc.startswith('S0'):
        for i, row in enumerate(R[0]['runs']):
            vals = [r['runs'][i].get('MBps') for r in R]
            vals = [x for x in vals if x is not None]
            print('  ', row['path'], row['size'], 'transfer' if row.get('transfer') else '', ('MB/s ' + str(med(vals)) + ' msg/s ' + str(med([r['runs'][i]['msgPerSec'] for r in R]))) if vals else 'unsupported: ' + str(row.get('unsupported')))
