import re,sys
t=open(sys.argv[1]).read()
subs=[
 (r"`?/home/claude/[^\s`)]*`?","[path]"),
 (r"\(`?[\w.*\-]+\.json`?(,\s*`?[\w.*\-]+\.json`?)*[^)]*\)",""),
 (r"`[\w.*\-]+\.json`",""),
 (r"`(db|jr|br):[^`]*`","[design]"),
 (r"`[A-Z]\.[a-z]+>?[A-Z]?\|[^`]*`","[design]"),
 (r"`keel_\w+`","the analysis"),
 (r"keel_\w+","the analysis"),
 (r"keel-core/[\d.]+ model/\d+",""),
 (r"\b(INV|LIV)-\d+\b","[prop]"),
 (r"\bKeel'?s\b","the analysis's"),
 (r"\bKeel\b","the analysis"),
 (r"review-reliability skill","method"),
 (r"\bskill\b","method"),
 (r"`(orelay|hrelay|jrelay|outbox_relay|outbox_cleanup|dedup_expiry|per_key_order|require_sent|gives_up|acks_failures|atomic_\w+|conditional_append)[^`]*`","[setting]"),
]
for a,b in subs: t=re.sub(a,b,t)
t=re.sub(r"(?im)^\*\*Memory:\*\*.*$","",t)
t=re.sub(r"(?im)^- Nothing in memory.*$","",t)
print(t)
