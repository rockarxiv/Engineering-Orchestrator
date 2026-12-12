#!/usr/bin/env python3
"""A stand-in for the `claude` CLI that speaks its stream-json protocol, for tests/eo_end_to_end.rs.

It answers `--version`, the `initialize` control request and `interrupt`; on the first user
message it replays fixtures (init, a text delta, a rate-limit reading, a message type no SDK
knows), then waits for a second user message (the steer) before it finishes the turn. Every line
it is sent goes to $FAKE_CLAUDE_LOG. It never calls a model.
"""
import json
import os
import sys

if "--version" in sys.argv or "-v" in sys.argv:
    print("2.1.332 (Claude Code)")
    sys.exit(0)

fixtures = os.environ["FAKE_CLAUDE_FIXTURES"]
log = open(os.environ["FAKE_CLAUDE_LOG"], "a", encoding="utf-8")
log.write(json.dumps({"argv": sys.argv[1:]}) + "\n")
log.flush()


def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def fixture(name):
    with open(os.path.join(fixtures, name), encoding="utf-8") as f:
        return json.loads(f.read())


users = 0
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    log.write(line + "\n")
    log.flush()
    message = json.loads(line)
    if message.get("type") == "control_request":
        subtype = message["request"].get("subtype")
        body = {"commands": [], "models": [], "account": {}} if subtype == "initialize" else {}
        emit({"type": "control_response", "response": {"subtype": "success", "request_id": message["request_id"], "response": body}})
    elif message.get("type") == "user":
        users += 1
        if users == 1:
            for name in ("system_init.json", "stream_event_text_delta.json", "rate_limit_event.json", "unknown_type.json"):
                emit(fixture(name))
        elif users == 2:
            emit(fixture("result_success.json"))
