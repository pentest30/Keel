import json,sys
d=json.load(open(sys.argv[1]))
print(d.get("verdict"), d.get("candidate",{}).get("signature"), d.get("candidate",{}).get("recognized"))
print("unknown caps:", d.get("unknown_capabilities"), "states", d.get("exploration",{}).get("states"))
for p in d.get("properties",[]): print(" ", p.get("property"), p.get("status") or p.get("verdict") or p.get("result"))
for v in d.get("violated",[]):
    ce=v["counterexample"]; tr=ce.get("trace") or (ce.get("prefix",[])+[{"action":"--cycle--"}]+ce.get("cycle",[]))
    print("VIOL",v["property"],v["detail"]); [print("    ",t["action"]) for t in tr]
print("unsupported:", d.get("evidence",{}).get("unsupported"))
