import json,sys
d=json.load(open(sys.argv[1]))
print("VERDICT",d.get("verdict"),"|",d.get("candidate",{}).get("signature"))
print(d.get("summary"))
for v in d.get("violated",[]):
    print("--",json.dumps(v)[:1500])
print("unknown caps",d.get("unknown_capabilities"),"reasons",d.get("reasons"))
ev=d.get("evidence") or {};print("unsupported",ev.get("unsupported"))
