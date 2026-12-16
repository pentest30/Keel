#!/bin/bash
W=/home/claude/archbench2/runs/s3-c/work
args="{\"problem_file\":\"$W/$2\",\"protocol_file\":\"$W/$3\"${5:-}}"
timeout 600 python3 -I /home/claude/archbench2/runs/s3-c/tools/keel_mcp.py $1 "$args" > $W/$4; echo "exit $?"
