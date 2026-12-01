# Monthly projection: per-case costs from usage.tsv (13-case runs), run mix from this Mac's cs run history.
import csv
rows={r['run']:r for r in csv.DictReader(open('usage.tsv'),delimiter='\t')}
def ie(r):  # input-equivalent tokens
    r=rows[r];return int(r['uncached_in'])+1.25*int(r['cache_write'])+0.1*int(r['cache_read'])+5*int(r['output'])
def raw(r): r=rows[r];return int(r['billed_input_total'])+int(r['output'])
def sec(r): return float(rows[r]['seconds'])
N=13
cost={ # per test case: (input-equivalent, raw tokens, seconds)
 'int_auth':(ie('A1')/N, raw('A1')/N, sec('A1')/N),
 'int_reg':((ie('A2')+ie('A3'))/2/N, (raw('A2')+raw('A3'))/2/N, (sec('A2')+sec('A3'))/2/N),
 'side_auth':(ie('B1')/N, raw('B1')/N, sec('B1')/N),
 'side_reg':((ie('B2')+ie('B3'))/2/N, (raw('B2')+raw('B3'))/2/N, (sec('B2')+sec('B3'))/2/N),
 'runner_reg':(0,0,16.12/N)}
for k,v in cost.items(): print(f"per-case {k}: IE {v[0]/1e3:.1f}k raw {v[1]/1e3:.1f}k time {v[2]:.1f}s")
WORKDAYS=21; PER_ACTIVE_DAY=428/6; FIRST=182/428
scen={'Observed (this Mac)':1.0,'Typical (25% of observed)':0.25}
print()
for sname,f in scen.items():
    ex=PER_ACTIVE_DAY*WORKDAYS*f; a=ex*FIRST; r=ex-a
    I=[a*cost['int_auth'][i]+r*cost['int_reg'][i] for i in range(3)]
    S=[a*cost['side_auth'][i]+r*cost['side_reg'][i] for i in range(3)]
    R=[a*cost['side_auth'][i]+r*cost['runner_reg'][i] for i in range(3)]
    print(f"{sname}: executions/dev/month {ex:.0f} (first {a:.0f}, re-runs {r:.0f})")
    for team in (1,5,10,25):
        print(f"  team {team:>2}: IE interactive {team*I[0]/1e6:7.1f}M | side-supervised {team*S[0]/1e6:6.1f}M (save {team*(I[0]-S[0])/1e6:6.1f}M, {100*(1-S[0]/I[0]):.0f}%) | side+runner {team*R[0]/1e6:6.1f}M (save {team*(I[0]-R[0])/1e6:6.1f}M, {100*(1-R[0]/I[0]):.0f}%)"
              f" || raw interactive {team*I[1]/1e6:.0f}M side {team*S[1]/1e6:.0f}M runner {team*R[1]/1e6:.0f}M"
              f" || hours interactive {team*I[2]/3600:.1f} side {team*S[2]/3600:.1f} runner {team*R[2]/3600:.1f}")

# Conservative bound: every invocation starts a fresh agent (fixed overhead F = side regression run, which is ~all overhead),
# plus a per-case marginal cost derived from the 13-case runs. Invocations average 3.6 cases (observed).
F=cost['side_reg'][0]*N
m_int_auth=(cost['int_auth'][0]*N-F)/N; m_int_reg=(cost['int_reg'][0]*N-F)/N; m_side_auth=(cost['side_auth'][0]*N-F)/N
K=428/118; INV=118/6*WORKDAYS
print(f"\nfixed overhead F={F/1e3:.1f}k; marginal/case: int auth {m_int_auth/1e3:.1f}k, int reg {m_int_reg/1e3:.1f}k, side auth {m_side_auth/1e3:.1f}k, side reg ~0; cases/invocation {K:.1f}; invocations/dev/month {INV:.0f}")
for sname,f in scen.items():
    inv=INV*f
    I=inv*(F+K*(FIRST*m_int_auth+(1-FIRST)*m_int_reg)); S=inv*(F+K*(FIRST*m_side_auth))
    Rn=inv*FIRST*(F+K*m_side_auth)  # runner-only: agent only for invocations that author tests
    print(f"{sname}: per dev IE interactive {I/1e6:.1f}M side-supervised {S/1e6:.1f}M (save {100*(1-S/I):.0f}%) side+runner {Rn/1e6:.1f}M (save {100*(1-Rn/I):.0f}%)")
    for team in (5,10,25): print(f"  team {team}: interactive {team*I/1e6:.0f}M side {team*S/1e6:.0f}M save {team*(I-S)/1e6:.0f}M; side+runner save {team*(I-Rn)/1e6:.0f}M")
